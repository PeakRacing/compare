use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use ccmp_core::{Algorithm, ChangeKind, Chunk, Diff, DiffOptions, DiffSide, SyncPoint};
use rayon::prelude::*;
use serde::Serialize;

use crate::{
    AppState, BinaryComparison, DocView, PairSide, map_pair_line, pair_runtime::interpolate_line,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChunkView {
    pub kind: &'static str,
    pub base_start: u32,
    pub base_end: u32,
    pub target_start: u32,
    pub target_end: u32,
}

#[derive(Debug, Serialize)]
pub struct DiffResult {
    pub chunks: Vec<ChunkView>,
    pub added: u32,
    pub removed: u32,
    pub elapsed_ms: u64,
    #[serde(skip)]
    ignored_gaps: Vec<IgnoredGap>,
}

#[derive(Debug)]
struct IgnoredGap {
    before_change: usize,
    span: ChunkView,
}

impl DiffResult {
    /// Ordered physical spans for a native view. A layout-only span has no
    /// change index, so it cannot be navigated or copied as a difference.
    pub fn alignment_spans(&self) -> impl Iterator<Item = (Option<usize>, &ChunkView)> {
        let mut visible = 0;
        let mut ignored = 0;
        std::iter::from_fn(move || {
            if let Some(gap) = self.ignored_gaps.get(ignored)
                && gap.before_change == visible
            {
                ignored += 1;
                Some((None, &gap.span))
            } else {
                let index = visible;
                let chunk = self.chunks.get(index)?;
                visible += 1;
                Some((Some(index), chunk))
            }
        })
    }

    /// Physical line mapping for scrolling and placing sync points. Suppressed
    /// blank lines still shift their neighbors. Both lists are searched by end
    /// line, so scroll cost does not scale with the number of ignored rows.
    pub fn map_display_line(&self, from: PairSide, line: f64) -> f64 {
        if self.ignored_gaps.is_empty() {
            return map_pair_line(&self.chunks, from, line);
        }
        let before = |span: &ChunkView| f64::from(span.lines(from).end) <= line;
        let changed = self.chunks.partition_point(before);
        let ignored = self.ignored_gaps.partition_point(|gap| before(&gap.span));
        let next = self
            .chunks
            .get(changed)
            .filter(|span| f64::from(span.lines(from).start) <= line)
            .or_else(|| {
                let gap = self.ignored_gaps.get(ignored)?;
                (f64::from(gap.span.lines(from).start) <= line).then_some(&gap.span)
            });
        if let Some(span) = next {
            return interpolate_line(line, span.lines(from), span.lines(from.other()));
        }
        // Compare the ordering in the merged stream even if two spans have
        // the same line on this side (adjacent zero-width insertions).
        let last_gap = ignored
            .checked_sub(1)
            .and_then(|i| self.ignored_gaps.get(i))
            .filter(|gap| gap.before_change >= changed);
        let last = last_gap
            .map(|gap| &gap.span)
            .or_else(|| changed.checked_sub(1).and_then(|i| self.chunks.get(i)));
        last.map_or(line, |span| {
            f64::from(span.lines(from.other()).end) + line - f64::from(span.lines(from).end)
        })
    }
}

#[derive(Debug, Serialize)]
pub struct PairView {
    pub left: DocView,
    pub right: DocView,
    pub chunks: Vec<ChunkView>,
    pub added: u32,
    pub removed: u32,
    pub elapsed_ms: u64,
}

#[derive(Clone, Copy, Default)]
pub struct LoadTextOptions<'a> {
    pub encodings: &'a [Option<String>],
    pub access: &'a [InputAccess],
    pub force_text: bool,
    pub protected: bool,
}

#[derive(Clone, Copy, Default)]
pub struct AutoFileOptions<'a> {
    pub encodings: &'a [Option<String>],
    pub access: &'a [InputAccess],
    pub protected: bool,
}

/// Permissions and ownership of one backing file when reopening a comparison.
#[derive(Clone, Default)]
pub struct InputAccess {
    pub readonly: bool,
    pub protected: bool,
    pub lease: Option<Arc<dyn Send + Sync>>,
}

impl InputAccess {
    pub fn from_document(doc: &crate::Document) -> Self {
        Self {
            readonly: doc.readonly,
            protected: doc.protected,
            lease: doc.archive_lease.clone(),
        }
    }

    pub fn is_protected(&self) -> bool {
        self.protected || self.lease.is_some()
    }
}

/// An automatic file pair keeps its first read when binary detection selects hex.
#[allow(
    clippy::large_enum_variant,
    reason = "The open operation transfers its fixed pair directly to the caller."
)]
pub enum DetectedFilePair {
    Text([DocView; 2]),
    Binary(BinaryComparison),
}

#[derive(Clone, Copy, Default)]
pub struct PairOptions<'a> {
    pub ignore_blank_lines: bool,
    pub text_filters: &'a [String],
    pub sync_points: &'a [SyncPoint],
    pub compare_eol: bool,
}

pub const fn kind_name(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Equal => "equal",
        ChangeKind::Insert => "insert",
        ChangeKind::Delete => "delete",
        ChangeKind::Replace => "replace",
        ChangeKind::Conflict => "conflict",
    }
}

fn load_input(path: &Path, encoding: Option<&str>, force_text: bool) -> Result<TextInput, String> {
    let resolved = path
        .canonicalize()
        .map_err(|err| format!("cannot open {}: {err}", path.display()))?;
    let (loaded, stamp) =
        ccmp_io::load_file_as(&resolved, encoding).map_err(|err| err.to_string())?;
    if loaded.is_binary && !force_text {
        return Err(format!("binary-input: {}", path.display()));
    }
    Ok((loaded, resolved, stamp))
}

type TextInput = (ccmp_io::LoadedText, PathBuf, ccmp_io::FileFingerprint);

fn encoding_at(encodings: &[Option<String>], side: usize) -> Option<&str> {
    encodings
        .get(side)
        .and_then(|label| label.as_deref())
        .filter(|label| !label.eq_ignore_ascii_case("auto"))
}

/// Load every input before publishing any document handles.
pub fn register_files<const N: usize>(
    state: &AppState,
    paths: [&Path; N],
    options: LoadTextOptions<'_>,
    lease: Option<Arc<dyn Send + Sync>>,
) -> Result<[DocView; N], String> {
    let loaded = paths
        .par_iter()
        .enumerate()
        .map(|(side, path)| {
            load_input(
                path,
                encoding_at(options.encodings, side),
                options.force_text,
            )
        })
        .collect::<Vec<_>>()
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    register_loaded(state, paths, loaded, options, lease)
}

/// Load two paths exactly once. Explicit encodings still take precedence on their side.
pub fn detect_file_pair(
    state: &AppState,
    paths: [&Path; 2],
    options: AutoFileOptions<'_>,
    lease: Option<Arc<dyn Send + Sync>>,
) -> Result<DetectedFilePair, String> {
    if !options.access.is_empty() && options.access.len() != paths.len() {
        return Err("comparison permissions do not match the number of inputs".into());
    }
    let started = Instant::now();
    let read = |path: &Path| {
        let resolved = path
            .canonicalize()
            .map_err(|err| format!("cannot open {}: {err}", path.display()))?;
        let bytes = ccmp_io::load_raw_file(&resolved).map_err(|err| err.to_string())?;
        Ok::<_, String>((resolved, bytes))
    };
    let (left, right) = rayon::join(|| read(paths[0]), || read(paths[1]));
    let (left_path, left) = left?;
    let (right_path, right) = right?;
    let labels = [
        encoding_at(options.encodings, 0),
        encoding_at(options.encodings, 1),
    ];
    let classify_explicit = |bytes: &[u8], label: Option<&str>| {
        label
            .map(|label| ccmp_io::load_bytes_as(bytes, label).map_err(|err| err.to_string()))
            .transpose()
    };
    // Validate explicit labels even when the other side is clearly binary.
    let (left_text, right_text) = if labels == [None, None] {
        (None, None)
    } else {
        let (a, b) = rayon::join(
            || classify_explicit(&left, labels[0]),
            || classify_explicit(&right, labels[1]),
        );
        (a?, b?)
    };
    let is_binary = |bytes: &[u8], decoded: Option<&ccmp_io::LoadedText>| {
        decoded.map_or_else(|| ccmp_io::auto_detect_binary(bytes), |text| text.is_binary)
    };
    if is_binary(&left, left_text.as_ref()) || is_binary(&right, right_text.as_ref()) {
        drop((left_text, right_text));
        return Ok(DetectedFilePair::Binary(BinaryComparison::from_bytes(
            paths.map(Path::to_owned),
            [left, right],
            started,
        )));
    }
    let decode = |path, bytes: Vec<u8>, explicit: Option<ccmp_io::LoadedText>| {
        let text = explicit.unwrap_or_else(|| ccmp_io::load_bytes(&bytes, Default::default()));
        (text, path, ccmp_io::fingerprint(&bytes))
    };
    let (left, right) = rayon::join(
        || decode(left_path, left, left_text),
        || decode(right_path, right, right_text),
    );
    register_loaded(
        state,
        paths,
        [left, right],
        LoadTextOptions {
            encodings: options.encodings,
            access: options.access,
            protected: options.protected,
            force_text: false,
        },
        lease,
    )
    .map(DetectedFilePair::Text)
}

fn register_loaded<const N: usize>(
    state: &AppState,
    paths: [&Path; N],
    loaded: impl IntoIterator<Item = TextInput>,
    options: LoadTextOptions<'_>,
    lease: Option<Arc<dyn Send + Sync>>,
) -> Result<[DocView; N], String> {
    if !options.access.is_empty() && options.access.len() != N {
        return Err("comparison permissions do not match the number of inputs".into());
    }
    let mut views = Vec::with_capacity(N);
    for (side, (path, (loaded, resolved, stamp))) in paths.into_iter().zip(loaded).enumerate() {
        let access = options.access.get(side).cloned().unwrap_or_default();
        let id = state.insert(
            path.to_owned(),
            loaded,
            Some((resolved, stamp)),
            options.protected || lease.is_some() || access.is_protected(),
        )?;
        views.push(state.with_doc(id, |doc| {
            doc.readonly |= access.readonly;
            let access_lease: Option<Arc<dyn Send + Sync>> = match (access.lease, lease.clone()) {
                (Some(side), Some(shared)) if !Arc::ptr_eq(&side, &shared) => {
                    Some(Arc::new((side, shared)))
                }
                (side, shared) => side.or(shared),
            };
            if doc.archive_lease.is_none() {
                doc.archive_lease = access_lease;
            }
            doc.force_text = options.force_text;
            doc.encoding_override = encoding_at(options.encodings, side).map(str::to_owned);
            Ok(doc.view())
        })?);
    }
    views
        .try_into()
        .map_err(|_| "invalid comparison inputs".into())
}

#[cfg(test)]
mod file_detection_tests {
    use super::*;

    #[test]
    fn reload_honors_the_open_mode_when_a_file_acquires_a_nul() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("input.txt");
        std::fs::write(&path, b"original").unwrap();
        let state = AppState::new();
        let open = |force_text| {
            let [view] = register_files(
                &state,
                [path.as_path()],
                LoadTextOptions {
                    force_text,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
            view.meta.doc_id
        };
        let forced = open(true);
        let automatic = open(false);
        std::fs::write(&path, b"\xff\xfe\0\0\x2d\x4e").unwrap();
        let encoding = Some("UTF-16LE".to_owned());
        assert!(state.reload_as(automatic, encoding.clone()).is_err());
        assert_eq!(state.view(automatic).unwrap().text, "original");
        let view = state.reload_as(forced, encoding).unwrap();
        assert_eq!(view.text, "\0中");
        assert!(view.meta.lossy);
        assert_eq!(state.reload(forced).unwrap().text, view.text);
        assert!(state.save(forced, None, false).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"\xff\xfe\0\0\x2d\x4e");
    }

    #[test]
    fn detected_pair_preserves_the_raw_bytes_and_recognizes_utf16() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["左.txt", "右.txt"].map(|name| temp.path().join(name));
        let inputs = paths.each_ref().map(PathBuf::as_path);
        let utf16 = [0xff, 0xfe, 0x2d, 0x4e, b'\r', 0, b'\n', 0];
        let utf16_no_bom = [b'A', 0, b'\n', 0];
        std::fs::write(inputs[0], utf16).unwrap();
        std::fs::write(inputs[1], utf16_no_bom).unwrap();
        let state = AppState::new();
        let DetectedFilePair::Binary(binary) =
            detect_file_pair(&state, inputs, AutoFileOptions::default(), None).unwrap()
        else {
            panic!("automatic decoding sees NUL in the file without a BOM");
        };
        assert_eq!(
            binary.row(0).unwrap().bytes,
            [&utf16[..], &utf16_no_bom[..]]
        );
        let DetectedFilePair::Text([left, right]) = detect_file_pair(
            &state,
            inputs,
            AutoFileOptions {
                encodings: &[None, Some("UTF-16LE".into())],
                ..Default::default()
            },
            None,
        )
        .unwrap() else {
            panic!("the BOM and the explicit decoder identify both inputs as text");
        };
        assert_eq!(left.text, "中\n");
        assert_eq!(right.text, "A\n");
        assert_eq!(left.meta.eol, "crlf");
        assert_eq!(left.meta.bom, "utf16le");
        assert!(!right.meta.lossy);
    }
}

pub fn open_pair(
    state: &AppState,
    paths: [&Path; 2],
    load: LoadTextOptions<'_>,
    options: PairOptions<'_>,
    lease: Option<Arc<dyn Send + Sync>>,
) -> Result<PairView, String> {
    let started = Instant::now();
    let [left, right] = register_files(state, paths, load, lease)?;
    let ids = [left.meta.doc_id, right.meta.doc_id];
    let versions = [left.meta.version, right.meta.version];
    let diff = match indexed_pair(state, ids, Some(versions), options, started) {
        Ok(diff) => diff,
        Err(error) => {
            for id in ids {
                state.remove(id);
            }
            return Err(error);
        }
    };
    Ok(PairView {
        left,
        right,
        chunks: diff.chunks,
        added: diff.added,
        removed: diff.removed,
        elapsed_ms: diff.elapsed_ms,
    })
}

pub fn compare_pair(
    state: &AppState,
    ids: [u64; 2],
    versions: Option<[u64; 2]>,
    options: PairOptions<'_>,
) -> Result<DiffResult, String> {
    indexed_pair(state, ids, versions, options, Instant::now())
}

fn indexed_pair(
    state: &AppState,
    ids: [u64; 2],
    versions: Option<[u64; 2]>,
    options: PairOptions<'_>,
    started: Instant,
) -> Result<DiffResult, String> {
    let [left, right] = state.diff_inputs_with_endings(ids, versions, options.compare_eol)?;
    Ok(compute_indexed_diff(&left, &right, options, started))
}

pub fn compare_text(left: &str, right: &str, options: PairOptions<'_>) -> DiffResult {
    let started = Instant::now();
    let left = DiffSide::new(left.to_owned());
    let right = DiffSide::new(right.to_owned());
    compute_indexed_diff(&left, &right, options, started)
}

fn compute_indexed_diff(
    left: &DiffSide,
    right: &DiffSide,
    options: PairOptions<'_>,
    started: Instant,
) -> DiffResult {
    let filter = DiffOptions {
        ignore_blank_lines: options.ignore_blank_lines,
        text_filters: options.text_filters.to_vec(),
    };
    let diff = if options.sync_points.is_empty() {
        ccmp_core::diff_pair_with(left, right, Algorithm::Histogram, &filter)
    } else {
        ccmp_core::diff_pair_sync(
            left,
            right,
            options.sync_points,
            Algorithm::Histogram,
            &filter,
        )
    };
    let mut diff = if options.compare_eol {
        join_strict_eof_change(diff, left, right)
    } else {
        diff
    };
    if !options.compare_eol {
        align_terminal_row(&mut diff, left, right, options.sync_points);
    }
    let mut chunks = Vec::new();
    let mut ignored_gaps = Vec::new();
    for chunk in &diff.chunks {
        if chunk.kind.is_change() {
            chunks.push(chunk_view(chunk));
        } else if options.ignore_blank_lines && chunk.base.len() != chunk.target.len() {
            ignored_gaps.push(IgnoredGap {
                before_change: chunks.len(),
                span: chunk_view(chunk),
            });
        }
    }
    DiffResult {
        chunks,
        added: diff.added,
        removed: diff.removed,
        elapsed_ms: started.elapsed().as_millis() as u64,
        ignored_gaps,
    }
}

// The tokenizer emits the editable empty row after a final newline as its
// own insertion/deletion. Pair it with the unmatched tail of an adjoining
// replacement, leaving the shared prefix of that replacement aligned.
fn align_terminal_row(diff: &mut Diff, left: &DiffSide, right: &DiffSide, anchors: &[SyncPoint]) {
    let [.., previous, last] = diff.chunks.as_mut_slice() else {
        return;
    };
    if previous.kind != ChangeKind::Replace
        || previous.base.end != last.base.start
        || previous.target.end != last.target.start
        || last.base.end != left.line_count()
        || last.target.end != right.line_count()
        || anchors
            .iter()
            .any(|a| a.base == last.base.start && a.target == last.target.start)
    {
        return;
    }
    let base = previous.base_len();
    let target = previous.target_len();
    match last.kind {
        ChangeKind::Insert
            if base > target && last.target_len() == 1 && right.text().ends_with('\n') =>
        {
            previous.base.end -= base - target;
            last.base.start = previous.base.end;
        }
        ChangeKind::Delete
            if target > base && last.base_len() == 1 && left.text().ends_with('\n') =>
        {
            previous.target.end -= target - base;
            last.target.start = previous.target.end;
        }
        _ => return,
    }
    last.kind = ChangeKind::Replace;
}

/// Keep the final display row and the adjacent changed line in one desktop
/// action. The engine reports the display row separately from line tokens.
pub(crate) fn join_strict_eof_change(mut diff: Diff, left: &DiffSide, right: &DiffSide) -> Diff {
    let (left_end, right_end) = (left.line_count(), right.line_count());
    let Some((last, preceding)) = diff.chunks.split_last_mut() else {
        return diff;
    };
    let terminal = last.base.end == left_end
        && last.target.end == right_end
        // Ignoring blank lines can mark this display row equal while
        // the preceding nonblank line still differs in its separator.
        && match (last.base.len(), last.target.len()) {
            (1, 0) => left.text().ends_with('\n'),
            (0, 1) => right.text().ends_with('\n'),
            _ => false,
        };
    if terminal
        && let Some(previous) = preceding.last_mut()
        && previous.kind.is_change()
        && previous.base.end == last.base.start
        && previous.target.end == last.target.start
    {
        if last.kind == ChangeKind::Equal {
            diff.removed += last.base_len();
            diff.added += last.target_len();
        }
        previous.base.end = left_end;
        previous.target.end = right_end;
        previous.kind = if previous.base.is_empty() {
            ChangeKind::Insert
        } else if previous.target.is_empty() {
            ChangeKind::Delete
        } else {
            ChangeKind::Replace
        };
        diff.chunks.pop();
    }
    diff
}

fn chunk_view(chunk: &Chunk) -> ChunkView {
    ChunkView {
        kind: kind_name(chunk.kind),
        base_start: chunk.base.start,
        base_end: chunk.base.end,
        target_start: chunk.target.start,
        target_end: chunk.target.end,
    }
}

#[cfg(test)]
mod alignment_tests {
    use super::*;

    #[test]
    fn eof_editor_row_pairs_with_the_unmatched_changed_line_in_either_direction() {
        for (left, right) in [
            ("IME-LEFT\n你好", "IME-RIGHT\n"),
            ("IME-RIGHT\n", "IME-LEFT\n你好"),
        ] {
            let diff = compare_text(left, right, PairOptions::default());
            assert_eq!((diff.added, diff.removed), (2, 2));
            assert_eq!(diff.chunks.len(), 2);
            for (row, chunk) in diff.chunks.iter().enumerate() {
                let range = row as u32..row as u32 + 1;
                assert_eq!(chunk.kind, "replace");
                assert_eq!(chunk.lines(PairSide::Left), range);
                assert_eq!(chunk.lines(PairSide::Right), range);
            }
        }
        let diff = compare_text("same", "same\n", PairOptions::default());
        assert_eq!(diff.chunks.len(), 1);
        assert_eq!(diff.chunks[0].kind, "insert");
    }

    #[test]
    fn strict_eol_reports_an_empty_row_between_sync_points() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left.txt");
        let right = temp.path().join("right.txt");
        std::fs::write(&left, "标题 🧪\r\n\n底部\r\n").unwrap();
        std::fs::write(&right, "标题 🧪\r\n\r底部\r\n").unwrap();
        let state = AppState::new();
        let [left, right] =
            register_files(&state, [&left, &right], LoadTextOptions::default(), None)
                .unwrap()
                .map(|doc| doc.meta);
        let anchors = [
            SyncPoint { base: 1, target: 1 },
            SyncPoint { base: 2, target: 2 },
        ];
        let compare = |compare_eol, ignore_blank_lines| {
            compare_pair(
                &state,
                [left.doc_id, right.doc_id],
                Some([left.version, right.version]),
                PairOptions {
                    compare_eol,
                    ignore_blank_lines,
                    sync_points: &anchors,
                    ..PairOptions::default()
                },
            )
            .unwrap()
        };
        let result = compare(true, false);
        assert_eq!(result.chunks.len(), 1);
        assert_eq!(result.chunks[0].kind, "replace");
        assert_eq!(result.chunks[0].lines(PairSide::Left), 1..2);
        assert_eq!(result.chunks[0].lines(PairSide::Right), 1..2);
        assert!(compare(false, false).chunks.is_empty());
        assert!(compare(true, true).chunks.is_empty());
    }

    #[test]
    fn filtered_recompare_uses_current_document_versions_and_line_ending_options() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left.txt");
        let right = temp.path().join("right.txt");
        std::fs::write(&left, "id=12\r\n中文\r\nend=44").unwrap();
        std::fs::write(&right, "id=98\n中文\nend=55").unwrap();
        let state = AppState::new();
        let docs =
            register_files(&state, [&left, &right], LoadTextOptions::default(), None).unwrap();
        let [left, right] = docs.map(|doc| doc.meta);
        let ids = [left.doc_id, right.doc_id];
        let versions = [left.version, right.version];
        let digits = [r"\d+".to_owned()];
        let options = PairOptions {
            text_filters: &digits,
            ..PairOptions::default()
        };
        let compare = |versions, options| compare_pair(&state, ids, Some(versions), options);
        assert!(compare(versions, options).unwrap().chunks.is_empty());
        let strict = PairOptions {
            compare_eol: true,
            ..options
        };
        let chunks = compare(versions, strict).unwrap().chunks;
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].lines(PairSide::Right), 0..2);

        let edit = state
            .apply_utf8_edits(
                right.doc_id,
                right.version,
                &[crate::Utf8Edit {
                    from: 0,
                    to: 0,
                    insert: "🧪".into(),
                }],
            )
            .unwrap();
        assert!(edit.applied);
        assert_eq!(
            compare(versions, options).unwrap_err(),
            "stale diff request"
        );
        let versions = [left.version, edit.version];
        let chunks = compare(versions, options).unwrap().chunks;
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].lines(PairSide::Right), 0..1);

        let digits_and_prefix = [r"\d+".to_owned(), "^🧪".to_owned()];
        let options = PairOptions {
            text_filters: &digits_and_prefix,
            ..options
        };
        assert!(compare(versions, options).unwrap().chunks.is_empty());
        assert_eq!(
            compare(
                versions,
                PairOptions {
                    compare_eol: true,
                    ..options
                }
            )
            .unwrap()
            .chunks[0]
                .lines(PairSide::Right),
            0..2
        );
        assert_eq!(
            compare(versions, PairOptions::default())
                .unwrap()
                .chunks
                .len(),
            2
        );
    }

    #[test]
    fn ignored_blanks_keep_physical_anchors_and_the_same_wire_changes() {
        let left = "top\nbefore\nkeep\nold\nshared\n\t \nafter\nbottom\n";
        let right = "top\n\nbefore\nkeep\nnew\nshared\nafter\nbottom\n";
        let anchor = [SyncPoint { base: 3, target: 4 }];
        for sync_points in [&[][..], &anchor[..]] {
            let result = compare_text(
                left,
                right,
                PairOptions {
                    ignore_blank_lines: true,
                    sync_points,
                    ..PairOptions::default()
                },
            );
            let (left_side, right_side) = (PairSide::Left, PairSide::Right);
            let spans: Vec<_> = result
                .alignment_spans()
                .map(|(id, span)| (id, span.lines(left_side), span.lines(right_side)))
                .collect();
            assert_eq!(
                spans,
                [
                    (None, 1..1, 1..2),
                    (Some(0), 3..4, 4..5),
                    (None, 5..6, 6..6)
                ]
            );
            assert_eq!((result.added, result.removed), (1, 1));
            for (source, target) in [
                (0.5, 0.5),
                (1., 2.),
                (2.5, 3.5),
                (4.5, 5.5),
                (5.5, 6.),
                (6., 6.),
            ] {
                assert_eq!(result.map_display_line(left_side, source), target);
            }
            for (source, target) in [
                (0.75, 0.75),
                (1.5, 1.),
                (2.25, 1.25),
                (5.25, 4.25),
                (6., 6.),
            ] {
                assert_eq!(result.map_display_line(right_side, source), target);
            }
            let wire = serde_json::to_value(&result).unwrap();
            assert_eq!(wire.as_object().unwrap().len(), 4);
            assert_eq!(
                wire["chunks"],
                serde_json::json!([{
                    "kind": "replace", "base_start": 3, "base_end": 4,
                    "target_start": 4, "target_end": 5
                }])
            );
        }
    }
}

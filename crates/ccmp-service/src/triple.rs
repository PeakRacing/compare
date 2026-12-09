use std::{iter::Peekable, ops::Range, path::Path, sync::Arc, time::Instant};

use ccmp_core::{Algorithm, ChangeKind, Chunk, Diff, DiffSide, diff_pair, merge};
use serde::Serialize;

use crate::{
    AppState, DocView, EndingEditReceipt, EndingSnapshot, Eol, LoadTextOptions, Utf8Edit,
    kind_name,
    pair::join_strict_eof_change,
    pair_runtime::map_line,
    register_files,
    text_tools::{ReplacementEndings, text_digest},
};

pub use ccmp_core::merge::{MergeOperation, MergeSide};

/// The three panes are always ordered LOCAL, RESULT, REMOTE on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergePane {
    Local,
    Result,
    Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergeRevision {
    pub ids: [u64; 3],
    pub versions: [u64; 3],
    pub compare_eol: bool,
}

#[derive(Debug, Serialize)]
pub struct MergeChunkView {
    pub kind: &'static str,
    pub merged_start: u32,
    pub merged_end: u32,
    pub local_start: u32,
    pub local_end: u32,
    pub remote_start: u32,
    pub remote_end: u32,
    /// Native gutters need to distinguish which side actually changed.
    #[serde(skip)]
    changed: [bool; 2],
}

impl MergeChunkView {
    pub fn lines(&self, pane: MergePane) -> Range<u32> {
        match pane {
            MergePane::Local => self.local_start..self.local_end,
            MergePane::Result => self.merged_start..self.merged_end,
            MergePane::Remote => self.remote_start..self.remote_end,
        }
    }

    pub fn changed_on(&self, side: MergeSide) -> bool {
        self.changed[match side {
            MergeSide::Local => 0,
            MergeSide::Remote => 1,
        }]
    }
}

#[derive(Debug, Serialize)]
pub struct TripleDiff {
    pub chunks: Vec<MergeChunkView>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct TripleView {
    pub local: DocView,
    pub merged: DocView,
    pub remote: DocView,
    pub chunks: Vec<MergeChunkView>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct AutoMergeView {
    pub doc: DocView,
    pub unresolved: usize,
    pub applied: usize,
    #[serde(rename = "endingReceipt", skip_serializing_if = "Option::is_none")]
    pub ending_receipt: Option<EndingEditReceipt>,
}

pub struct MergeEdit {
    pub edit: Option<Utf8Edit>,
    pub endings: Option<ReplacementEndings>,
    pub ending_receipt: Option<EndingEditReceipt>,
    pub unresolved: usize,
    pub applied: usize,
}

pub fn open_triple(
    state: &AppState,
    paths: [&Path; 3],
    load: LoadTextOptions<'_>,
    compare_eol: bool,
    lease: Option<Arc<dyn Send + Sync>>,
) -> Result<TripleView, String> {
    let started = Instant::now();
    let [local, merged, remote] = register_files(state, paths, load, lease)?;
    let docs = [&local, &merged, &remote];
    let ids = docs.map(|doc| doc.meta.doc_id);
    let versions = docs.map(|doc| doc.meta.version);
    match state.diff_inputs_with_endings(ids, Some(versions), compare_eol) {
        Ok([a, b, c]) => {
            let diff = indexed_triple(&a, &b, &c, compare_eol, started);
            Ok(TripleView {
                local,
                merged,
                remote,
                chunks: diff.chunks,
                elapsed_ms: diff.elapsed_ms,
            })
        }
        Err(error) => {
            for id in ids {
                state.remove(id);
            }
            Err(error)
        }
    }
}

pub fn compare_triple(
    state: &AppState,
    ids: [u64; 3],
    versions: Option<[u64; 3]>,
    compare_eol: bool,
) -> Result<TripleDiff, String> {
    let started = Instant::now();
    let [a, b, c] = state.diff_inputs_with_endings(ids, versions, compare_eol)?;
    Ok(indexed_triple(&a, &b, &c, compare_eol, started))
}

pub fn compare_three_texts(local: &str, result: &str, remote: &str) -> TripleDiff {
    let started = Instant::now();
    indexed_triple(
        &DiffSide::new(local.to_owned()),
        &DiffSide::new(result.to_owned()),
        &DiffSide::new(remote.to_owned()),
        false,
        started,
    )
}

fn indexed_triple(
    local: &DiffSide,
    result: &DiffSide,
    remote: &DiffSide,
    compare_eol: bool,
    started: Instant,
) -> TripleDiff {
    let [local_diff, remote_diff] = merge_pairs(local, result, remote, compare_eol);
    let mut local_changes = local_diff.changes().peekable();
    let mut remote_changes = remote_diff.changes().peekable();
    let chunks = merge::combine(
        &local_diff,
        &remote_diff,
        result.line_count(),
        local.line_count(),
        remote.line_count(),
    )
    .into_iter()
    .map(|chunk| MergeChunkView {
        kind: kind_name(chunk.kind),
        merged_start: chunk.merged.start,
        merged_end: chunk.merged.end,
        local_start: chunk.local.start,
        local_end: chunk.local.end,
        remote_start: chunk.remote.start,
        remote_end: chunk.remote.end,
        changed: if chunk.kind == ChangeKind::Equal {
            [false; 2]
        } else {
            [
                take_changes(&mut local_changes, &chunk.merged),
                take_changes(&mut remote_changes, &chunk.merged),
            ]
        },
    })
    .collect();
    TripleDiff {
        chunks,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

fn merge_pairs(local: &DiffSide, result: &DiffSide, remote: &DiffSide, strict: bool) -> [Diff; 2] {
    [local, remote].map(|side| {
        let diff = diff_pair(result, side, Algorithm::Histogram);
        if strict {
            join_strict_eof_change(diff, result, side)
        } else {
            diff
        }
    })
}

/// `combine` emits disjoint groups. An insertion touching an endpoint is
/// separate from a neighboring nonempty group, just as in `merge::combine`.
fn take_changes<'a>(
    changes: &mut Peekable<impl Iterator<Item = &'a Chunk>>,
    group: &Range<u32>,
) -> bool {
    let mut any = false;
    while changes.peek().is_some_and(|change| {
        let range = &change.base;
        if range.is_empty() && !group.is_empty() {
            group.start < range.start && range.start < group.end
        } else {
            group.start <= range.start && range.end <= group.end
        }
    }) {
        changes.next();
        any = true;
    }
    any
}

pub fn map_triple_line(
    changes: &[MergeChunkView],
    from: MergePane,
    to: MergePane,
    line: f64,
) -> f64 {
    if from == to {
        return line;
    }
    map_line(
        changes,
        line,
        |chunk| chunk.lines(from),
        |chunk| chunk.lines(to),
    )
}

struct BulkMerge {
    before: Arc<DiffSide>,
    output: merge::AutoMergeOutput,
    endings: Option<ReplacementEndings>,
    ending_receipt: Option<EndingEditReceipt>,
}

fn merge_output(
    state: &AppState,
    revision: MergeRevision,
    operation: MergeOperation,
) -> Result<BulkMerge, String> {
    let (preferred, old) = state.merge_target_endings(revision)?;
    let [local, result, remote] = state.diff_inputs_with_endings(
        revision.ids,
        Some(revision.versions),
        revision.compare_eol,
    )?;
    if revision.compare_eol {
        let [local_diff, remote_diff] = merge_pairs(&local, &result, &remote, true);
        let chunks = merge::combine(
            &local_diff,
            &remote_diff,
            result.line_count(),
            local.line_count(),
            remote.line_count(),
        );
        let mut source_endings = Vec::with_capacity(result.line_count().saturating_sub(1) as usize);
        let output = merge::merge_chunks(
            &result,
            &local,
            &remote,
            chunks,
            operation,
            |_, tags, start| {
                // Gaps are conflict markers or joins after unterminated lines.
                source_endings.resize(start, None);
                source_endings.extend(tags.iter().map(|tag| {
                    Some(match tag {
                        1 => Eol::Lf,
                        2 => Eol::CrLf,
                        3 => Eol::Cr,
                        _ => unreachable!("comparison tags come from Eol::line_tag"),
                    })
                }));
            },
        );
        let separators = finish_merge_endings(
            &output.text,
            preferred,
            Vec::with_capacity(source_endings.len()),
            |line| source_endings.get(line).copied().flatten(),
        )?;
        let ending_receipt =
            state.prepare_merge_ending_copy(revision, result.text(), &output.text, separators)?;
        return Ok(BulkMerge {
            before: result,
            output,
            endings: None,
            ending_receipt,
        });
    }

    let mut endings = old.as_ref().map(|map| Vec::with_capacity(map.0.len()));
    let output = merge::merge_indexed(&result, &local, &remote, operation, |rows, dest| {
        if let (Some(old), Some(next)) = (&old, &mut endings) {
            let from = rows.start as usize;
            let end = (rows.end as usize).min(old.0.len());
            next.resize(dest, preferred);
            if let Some(styles) = old.0.get(from..end) {
                next.extend_from_slice(styles);
            }
        }
    });
    let endings = match old.zip(endings) {
        Some((old, new)) if result.text() != output.text => Some(ReplacementEndings {
            old,
            new: EndingSnapshot(Arc::new(finish_merge_endings(
                &output.text,
                preferred,
                new,
                |_| None,
            )?)),
            before: text_digest([result.text()]),
            after: text_digest([output.text.as_str()]),
        }),
        _ => None,
    };
    Ok(BulkMerge {
        before: result,
        output,
        endings,
        ending_receipt: None,
    })
}

fn finish_merge_endings(
    text: &str,
    preferred: Eol,
    mut styles: Vec<Eol>,
    source_ending: impl Fn(usize) -> Option<Eol>,
) -> Result<Vec<Eol>, String> {
    let mut count = 0;
    let mut previous = None;
    let mut previous_copied = false;
    for (line, part) in text.split_inclusive('\n').enumerate() {
        if !part.ends_with('\n') {
            break;
        }
        let copied = source_ending(line);
        let mut style = copied
            .or_else(|| styles.get(line).copied())
            .unwrap_or(preferred);
        // Bare CR and LF with an empty line between them would reload as
        // one separator. Only use a different style for a generated join
        // or when comparison ignores ending styles.
        if previous == Some(Eol::Cr) && part == "\n" && style == Eol::Lf {
            if copied.is_none() {
                style = Eol::CrLf;
            } else if !previous_copied {
                styles[line - 1] = Eol::CrLf;
            } else {
                return Err("these line endings would merge an adjacent empty line".into());
            }
        }
        if let Some(slot) = styles.get_mut(line) {
            *slot = style;
        } else {
            styles.push(style);
        }
        count = line + 1;
        previous = Some(style);
        previous_copied = copied.is_some();
    }
    styles.truncate(count);
    Ok(styles)
}

/// The Tauri command still replaces the result document and returns its view.
pub fn apply_merge(
    state: &AppState,
    ids: [u64; 3],
    versions: Option<[u64; 3]>,
    operation: MergeOperation,
    compare_eol: bool,
) -> Result<AutoMergeView, String> {
    let versions = versions.map_or_else(|| state.merge_versions(ids), Ok)?;
    let revision = MergeRevision {
        ids,
        versions,
        compare_eol,
    };
    let BulkMerge {
        before,
        output: out,
        endings,
        ending_receipt,
    } = merge_output(state, revision, operation)?;
    let (doc, ending_receipt) = match ending_receipt {
        Some(receipt) => {
            let (doc, receipt) = state.apply_merged_ending_copy(revision, out.text, receipt)?;
            (doc, Some(receipt))
        }
        None if before.text() == out.text => (state.unchanged_merge_view(revision)?, None),
        None => (
            state.replace_merged_with_endings(revision, out.text, endings.map(|maps| maps.new))?,
            None,
        ),
    };
    Ok(AutoMergeView {
        doc,
        unresolved: out.unresolved,
        applied: out.applied,
        ending_receipt,
    })
}

/// Native editors apply the returned edit through their normal undo history.
/// The caller checks the same revision again immediately before applying it.
pub fn prepare_merge(
    state: &AppState,
    revision: MergeRevision,
    operation: MergeOperation,
) -> Result<MergeEdit, String> {
    let BulkMerge {
        before,
        output: out,
        endings,
        ending_receipt,
    } = merge_output(state, revision, operation)?;
    Ok(MergeEdit {
        edit: replacement(before.text(), &out.text),
        endings,
        ending_receipt,
        unresolved: out.unresolved,
        applied: out.applied,
    })
}

fn replacement(before: &str, after: &str) -> Option<Utf8Edit> {
    let mut from = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    if from == before.len() && from == after.len() {
        return None;
    }
    while !before.is_char_boundary(from) || !after.is_char_boundary(from) {
        from -= 1;
    }
    let mut suffix = before.as_bytes()[from..]
        .iter()
        .rev()
        .zip(after.as_bytes()[from..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - suffix)
        || !after.is_char_boundary(after.len() - suffix)
    {
        suffix -= 1;
    }
    Some(Utf8Edit {
        from,
        to: before.len() - suffix,
        insert: after[from..after.len() - suffix].into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_mixed_fixture(inputs: [&str; 3]) -> (tempfile::TempDir, Arc<AppState>, MergeRevision) {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| temp.path().join(name));
        for (path, text) in paths.iter().zip(inputs) {
            std::fs::write(path, text).unwrap();
        }
        let state = AppState::new();
        let opened = open_triple(
            &state,
            paths.each_ref().map(|path| path.as_path()),
            LoadTextOptions::default(),
            false,
            None,
        )
        .unwrap();
        let docs = [opened.local.meta, opened.merged.meta, opened.remote.meta];
        let revision = MergeRevision {
            ids: docs.each_ref().map(|doc| doc.doc_id),
            versions: docs.each_ref().map(|doc| doc.version),
            compare_eol: false,
        };
        (temp, state, revision)
    }

    #[test]
    fn bulk_merge_saves_matching_bytes_from_the_web_and_native_paths() {
        // Use a dedicated disjoint sample for diff alignment. A same-length
        // replacement retains its separator, and unchanged rows can shift.
        let inputs = [
            "标题\n甲🧪\n保留\n新增\n锚点\n结尾\n最后",
            "\u{feff}标题\r\n基础\n保留\r锚点\r\n结尾\n最后",
            "标题\n基础\n保留\n锚点\n乙🧫\n最后",
        ];
        let expected = "\u{feff}标题\r\n甲🧪\n保留\r新增\r\n锚点\r\n乙🧫\n最后";
        for native in [false, true] {
            let (temp, state, revision) = open_mixed_fixture(inputs);
            let id = revision.ids[1];
            let version = crate::DocumentVersion {
                id,
                version: revision.versions[1],
            };
            if native {
                let plan = prepare_merge(&state, revision, MergeOperation::Auto).unwrap();
                assert_eq!((plan.applied, plan.unresolved), (3, 0));
                let endings = plan.endings.unwrap();
                assert!(
                    state
                        .apply_utf8_edits_with_endings(version, &[plan.edit.unwrap()], endings.new)
                        .unwrap()
                        .applied
                );
            } else {
                let out = apply_merge(
                    &state,
                    revision.ids,
                    Some(revision.versions),
                    MergeOperation::Auto,
                    false,
                )
                .unwrap();
                assert_eq!((out.applied, out.unresolved), (3, 0));
                assert!(out.doc.meta.dirty);
            }
            state.save(id, None, false).unwrap();
            assert_eq!(
                std::fs::read_to_string(temp.path().join("result.txt")).unwrap(),
                expected,
                "native={native}"
            );
        }
    }

    #[test]
    fn bulk_merge_does_not_mark_unchanged_results_dirty_or_accept_an_old_version() {
        let (_, state, revision) = open_mixed_fixture(["头\n尾", "头\r\n尾", "头\r尾"]);
        let out = apply_merge(
            &state,
            revision.ids,
            Some(revision.versions),
            MergeOperation::Auto,
            false,
        )
        .unwrap();
        assert_eq!(out.doc.meta.version, revision.versions[1]);
        assert!(!out.doc.meta.dirty);
        let edit = Utf8Edit {
            from: 0,
            to: 0,
            insert: "新".into(),
        };
        state
            .apply_utf8_edits(revision.ids[0], revision.versions[0], &[edit])
            .unwrap();
        assert!(prepare_merge(&state, revision, MergeOperation::Auto).is_err());
        assert!(
            apply_merge(
                &state,
                revision.ids,
                Some(revision.versions),
                MergeOperation::Auto,
                false,
            )
            .is_err()
        );
    }

    #[test]
    fn strict_auto_merges_disjoint_endings_with_and_without_text_changes() {
        let base = "\u{feff}甲\n锚\n乙\n尾🧪";
        for (local, remote, expected, text_changed) in [
            (
                "甲\r\n锚\n乙\n尾🧪",
                "甲\n锚\n乙\r尾🧪",
                "\u{feff}甲\r\n锚\n乙\r尾🧪",
                false,
            ),
            (
                "甲新\r\n锚\n乙\n尾🧪",
                "甲\n锚\n乙\n尾🧪\r",
                "\u{feff}甲新\r\n锚\n乙\n尾🧪\r",
                true,
            ),
        ] {
            for native in [true, false] {
                let (temp, state, mut revision) = open_mixed_fixture([local, base, remote]);
                revision.compare_eol = true;
                let id = revision.ids[1];
                let version = crate::DocumentVersion {
                    id,
                    version: revision.versions[1],
                };
                if native {
                    let plan = prepare_merge(&state, revision, MergeOperation::Auto).unwrap();
                    assert_eq!((plan.applied, plan.unresolved), (2, 0));
                    assert_eq!(plan.edit.is_some(), text_changed);
                    let receipt = plan.ending_receipt.unwrap();
                    if let Some(edit) = plan.edit {
                        assert!(
                            state
                                .apply_native_ending_copy(version, &[edit], &receipt, None)
                                .unwrap()
                                .unwrap()
                                .applied
                        );
                    } else {
                        state.edit_ending_copy(version, receipt, None).unwrap();
                    }
                } else {
                    let out = apply_merge(
                        &state,
                        revision.ids,
                        Some(revision.versions),
                        MergeOperation::Auto,
                        true,
                    )
                    .unwrap();
                    assert_eq!((out.applied, out.unresolved), (2, 0));
                    assert!(out.ending_receipt.is_some());
                }
                let saved = state.save(id, None, false).unwrap();
                assert_eq!(saved.version, version.version + 1);
                assert_eq!(
                    std::fs::read(temp.path().join("result.txt")).unwrap(),
                    expected.as_bytes()
                );
            }
        }
    }

    #[test]
    fn strict_conflicts_include_endings_and_pull_does_not_resolve_them() {
        let base = "\u{feff}首\n锚\n同🧪\n尾";
        let local = "首\r锚\n同🧪\r\n尾";
        let remote = "首\n锚\n同🧪\r尾";
        let cases = [
            (
                MergeOperation::Auto,
                (1, 1),
                "\u{feff}首\r锚\n<<<<<<< LOCAL\n同🧪\r\n=======\n同🧪\r>>>>>>> REMOTE\n尾",
            ),
            (
                MergeOperation::Pull(MergeSide::Local),
                (1, 1),
                "\u{feff}首\r锚\n同🧪\n尾",
            ),
            (MergeOperation::Pull(MergeSide::Remote), (0, 1), base),
            (
                MergeOperation::Resolve(MergeSide::Local),
                (2, 0),
                "\u{feff}首\r锚\n同🧪\r\n尾",
            ),
            (
                MergeOperation::Resolve(MergeSide::Remote),
                (1, 0),
                "\u{feff}首\n锚\n同🧪\r尾",
            ),
        ];
        for (operation, counts, expected) in cases {
            let (temp, state, revision) = open_mixed_fixture([local, base, remote]);
            let out = apply_merge(
                &state,
                revision.ids,
                Some(revision.versions),
                operation,
                true,
            )
            .unwrap();
            assert_eq!((out.applied, out.unresolved), counts, "{operation:?}");
            assert_eq!(
                out.ending_receipt.is_some(),
                counts.0 > 0 || operation == MergeOperation::Auto
            );
            state.save(revision.ids[1], None, false).unwrap();
            assert_eq!(
                std::fs::read(temp.path().join("result.txt")).unwrap(),
                expected.as_bytes(),
                "{operation:?}"
            );
            if expected == base {
                assert_eq!(out.doc.meta.version, revision.versions[1]);
                assert!(!out.doc.meta.dirty);
            }
        }
    }

    #[test]
    fn strict_merge_rejects_a_separator_boundary_that_would_fuse_two_rows() {
        let (temp, state, revision) = open_mixed_fixture(["A\rX\nB", "A\nX\nB", "A\n\nB"]);
        let error = apply_merge(
            &state,
            revision.ids,
            Some(revision.versions),
            MergeOperation::Auto,
            true,
        )
        .unwrap_err();
        assert!(error.contains("merge an adjacent empty line"), "{error}");
        let result = state.view(revision.ids[1]).unwrap();
        assert_eq!(result.text, "A\nX\nB");
        assert_eq!(result.meta.version, revision.versions[1]);
        assert!(!result.meta.dirty);
        assert_eq!(
            std::fs::read(temp.path().join("result.txt")).unwrap(),
            b"A\nX\nB"
        );
    }

    #[test]
    fn strict_conflict_joins_preserve_the_source_separators() {
        for (inputs, expected) in [
            (
                ["A\r", "A", "C\n"],
                "<<<<<<< LOCAL\nA\r\r\n=======\nC\n\n>>>>>>> REMOTE",
            ),
            (
                ["\nY", "X\rY", "Z\rY"],
                "<<<<<<< LOCAL\r\n\n=======\rZ\r>>>>>>> REMOTE\rY",
            ),
        ] {
            let (temp, state, revision) = open_mixed_fixture(inputs);
            let out = apply_merge(
                &state,
                revision.ids,
                Some(revision.versions),
                MergeOperation::Auto,
                true,
            )
            .unwrap();
            assert_eq!((out.applied, out.unresolved), (0, 1));
            state.save(revision.ids[1], None, false).unwrap();
            assert_eq!(
                std::fs::read(temp.path().join("result.txt")).unwrap(),
                expected.as_bytes()
            );
            let reopened = open_triple(
                &state,
                ["local.txt", "result.txt", "remote.txt"]
                    .map(|name| temp.path().join(name))
                    .each_ref()
                    .map(|path| path.as_path()),
                LoadTextOptions::default(),
                true,
                None,
            )
            .unwrap();
            assert_eq!(reopened.merged.text, out.doc.text);
        }
    }

    #[test]
    fn changes_tag_the_actual_side_and_map_insertion_boundaries() {
        let diff = compare_three_texts(
            "zero\na\nnew\nkeep\nb",
            "zero\na\nkeep\nb",
            "zero\nx\nkeep\ny",
        );
        let changes: Vec<_> = diff.chunks.iter().filter(|c| c.kind != "equal").collect();
        assert_eq!(changes.len(), 3);
        assert!(changes[0].changed_on(MergeSide::Remote));
        assert!(!changes[0].changed_on(MergeSide::Local));
        assert!(changes[1].changed_on(MergeSide::Local));
        assert!(!changes[1].changed_on(MergeSide::Remote));
        assert!(changes[2].changed_on(MergeSide::Remote));
        assert_eq!(
            map_triple_line(&diff.chunks, MergePane::Result, MergePane::Local, 2.0),
            3.0
        );
    }

    #[test]
    fn native_replacement_preserves_utf8_boundaries_at_both_ends() {
        let before = "头甲🧪尾";
        let after = "头申🧫尾";
        let edit = replacement(before, after).unwrap();
        assert_eq!(&before[..edit.from], "头");
        assert_eq!(&before[edit.to..], "尾");
        assert_eq!(edit.insert, "申🧫");
        assert!(replacement(after, after).is_none());
    }
}

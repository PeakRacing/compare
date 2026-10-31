//! Diff and merge engine for CodeComparison.
//!
//! Public model:
//! - [`DiffInput`] is a normalised pair of texts (filters already applied).
//! - [`Diff`] is a list of [`Chunk`]s in *base* line coordinates.
//! - For two panes, a chunk groups a range in pane 0 with a range in pane 1.
//! - For three panes (LOCAL, MERGED, REMOTE), two [`Diff`]s are computed
//!   against the middle pane and combined by [`merge::combine`].

pub mod inline;
pub mod merge;
pub mod merge3;

use std::ops::Range;

use serde::{Deserialize, Serialize};

/// A half-open line range `[start, end)`.
pub type LineRange = Range<u32>;

/// Diff algorithm choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Algorithm {
    /// Histogram diff (git's default since 2.39); best all-round choice.
    #[default]
    Histogram,
    /// Classic Myers diff.
    Myers,
}

/// How a chunk changes the base side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Equal,
    Insert,
    Delete,
    Replace,
    /// Only produced by a three-way combination.
    Conflict,
}

impl ChangeKind {
    pub fn is_change(self) -> bool {
        !matches!(self, ChangeKind::Equal)
    }

    /// A one-letter tag suitable for gutter/overview rendering.
    pub fn tag(self) -> char {
        match self {
            ChangeKind::Equal => '=',
            ChangeKind::Insert => '+',
            ChangeKind::Delete => '-',
            ChangeKind::Replace => '~',
            ChangeKind::Conflict => '!',
        }
    }
}

/// One aligned region between two line sequences.
///
/// For an insertion, `base.start == base.end`; the inserted lines are
/// `target`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub kind: ChangeKind,
    pub base: LineRange,
    pub target: LineRange,
}

impl Chunk {
    pub fn new(kind: ChangeKind, base: LineRange, target: LineRange) -> Self {
        Self { kind, base, target }
    }

    pub fn base_len(&self) -> u32 {
        self.base.end - self.base.start
    }

    pub fn target_len(&self) -> u32 {
        self.target.end - self.target.start
    }
}

/// One side of a comparison: a text plus its precomputed line hashes.
#[derive(Debug, Clone)]
pub struct DiffSide {
    text: String,
    starts: Vec<u32>,
    hashes: Vec<u64>,
}

impl DiffSide {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let mut starts = Vec::with_capacity(64);
        starts.push(0u32);
        for (i, b) in text.as_bytes().iter().enumerate() {
            if *b == b'\n' {
                starts.push((i + 1) as u32);
            }
        }
        let mut side = Self {
            text,
            starts,
            hashes: Vec::new(),
        };
        side.hashes = side
            .line_iter()
            .map(|line| hash_line(line.as_bytes()))
            .collect();
        side
    }

    /// Extract the text covering lines `start..end` (0-based). The trailing
    /// newline is dropped for partial ranges so the slice contains exactly
    /// `end - start` lines.
    pub fn slice_lines(&self, start: u32, end: u32) -> DiffSide {
        let start = start as usize;
        let end = end as usize;
        if end <= start || start >= self.starts.len() {
            return DiffSide::new("");
        }
        let start_byte = self.starts[start] as usize;
        let end_byte = if end >= self.starts.len() {
            self.text.len()
        } else {
            (self.starts[end] as usize).saturating_sub(1)
        };
        if end_byte <= start_byte {
            return DiffSide::new("");
        }
        DiffSide::new(self.text[start_byte..end_byte].to_owned())
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> u32 {
        self.starts.len() as u32
    }

    /// Number of lines that carry content when compared by `imara-diff`.
    ///
    /// `imara-diff` tokenises with `str::lines` semantics: an empty text has no
    /// tokens and a trailing newline does not create a final empty token. Our
    /// editor model keeps that final empty line (GTK buffer convention), so it
    /// is handled separately after the token diff.
    pub fn logical_line_count(&self) -> u32 {
        if self.text.is_empty() {
            0
        } else {
            let newlines = self.text.bytes().filter(|b| *b == b'\n').count() as u32;
            newlines + u32::from(!self.text.ends_with('\n'))
        }
    }

    pub fn line(&self, index: u32) -> Option<&str> {
        let start = *self.starts.get(index as usize)? as usize;
        let end = match self.starts.get(index as usize + 1) {
            // Every start except the first is preceded by a newline; strip it.
            Some(next) => (*next as usize).saturating_sub(1),
            // The final line has no terminator, unless the text ends in one.
            None => self.text.len(),
        };
        self.text.get(start..end.max(start))
    }

    pub fn lines(&self) -> Lines<'_> {
        Lines {
            side: self,
            next: 0,
        }
    }

    fn line_iter(&self) -> impl Iterator<Item = &str> {
        self.lines()
    }
}

/// Zero-allocation line iterator over a [`DiffSide`].
pub struct Lines<'a> {
    side: &'a DiffSide,
    next: u32,
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let line = self.side.line(self.next)?;
        self.next += 1;
        Some(line)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = (self.side.line_count() - self.next) as usize;
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for Lines<'_> {}

/// Fast line hash (FNV-1a 64). Collisions are resolved by byte comparison
/// before a chunk is emitted as equal, so this only affects performance.
fn hash_line(bytes: &[u8]) -> u64 {
    // FNV-1a is fast enough for short lines and has no dependency.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

/// Compute a two-way diff.
pub fn diff_pair(base: &DiffSide, target: &DiffSide, algorithm: Algorithm) -> Diff {
    imp::compute(base, target, algorithm, true)
}

/// Compute a two-way diff without the indentation heuristic (tests/benchmarks).
pub fn diff_pair_raw(base: &DiffSide, target: &DiffSide, algorithm: Algorithm) -> Diff {
    imp::compute(base, target, algorithm, false)
}

/// Options controlling how lines take part in a comparison.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffOptions {
    /// Lines that are empty or whitespace-only do not count as changes.
    pub ignore_blank_lines: bool,
    /// Regular expressions whose matches are removed before comparison.
    pub text_filters: Vec<String>,
}

/// Remove every match of each text filter, line by line.
fn filter_text(text: &str, patterns: &[String]) -> String {
    use regex::Regex;

    let regexes: Vec<Regex> = patterns
        .iter()
        .filter_map(|pattern| Regex::new(pattern).ok())
        .collect();
    if regexes.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for segment in text.split_inclusive('\n') {
        let (line, newline) = match segment.strip_suffix('\n') {
            Some(line) => (line, "\n"),
            None => (segment, ""),
        };
        let mut filtered = line.to_owned();
        for regex in &regexes {
            filtered = regex.replace_all(&filtered, "").into_owned();
        }
        out.push_str(&filtered);
        out.push_str(newline);
    }
    out
}

/// Compute a two-way diff with Meld-style line filters applied.
pub fn diff_pair_with(
    base: &DiffSide,
    target: &DiffSide,
    algorithm: Algorithm,
    options: &DiffOptions,
) -> Diff {
    let base_filtered = if options.text_filters.is_empty() {
        None
    } else {
        Some(filter_text(base.text(), &options.text_filters))
    };
    let target_filtered = if options.text_filters.is_empty() {
        None
    } else {
        Some(filter_text(target.text(), &options.text_filters))
    };
    let filtered_base;
    let filtered_target;
    let (base, target) = match (&base_filtered, &target_filtered) {
        (Some(base), Some(target)) => {
            filtered_base = DiffSide::new(base);
            filtered_target = DiffSide::new(target);
            (&filtered_base, &filtered_target)
        }
        _ => (base, target),
    };
    let diff = imp::compute(base, target, algorithm, true);
    if !options.ignore_blank_lines {
        return diff;
    }
    let keep = |side: &DiffSide| {
        (0..side.line_count())
            .map(|index| {
                side.line(index)
                    .map(|line| !line.trim().is_empty())
                    .unwrap_or(false)
            })
            .collect::<Vec<_>>()
    };
    merge_equal_chunks(apply_line_filter(diff, &keep(base), &keep(target)))
}

/// A user-defined anchor that forces the two sides to stay aligned at the
/// given 0-based line numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPoint {
    pub base: u32,
    pub target: u32,
}

/// Diff two sides in independent segments separated by sync points.
pub fn diff_pair_sync(
    base: &DiffSide,
    target: &DiffSide,
    sync_points: &[SyncPoint],
    algorithm: Algorithm,
    options: &DiffOptions,
) -> Diff {
    let base_lines = base.line_count();
    let target_lines = target.line_count();
    let mut points: Vec<SyncPoint> = sync_points
        .iter()
        .copied()
        .filter(|point| {
            point.base > 0
                && point.target > 0
                && point.base < base_lines
                && point.target < target_lines
        })
        .collect();
    points.sort_by_key(|point| (point.base, point.target));
    points.dedup();
    let mut ordered: Vec<SyncPoint> = Vec::with_capacity(points.len());
    for point in points {
        if ordered
            .last()
            .map(|last| point.base > last.base && point.target > last.target)
            .unwrap_or(true)
        {
            ordered.push(point);
        }
    }

    let mut chunks: Vec<Chunk> = Vec::new();
    let (mut base_pos, mut target_pos) = (0u32, 0u32);
    let final_point = SyncPoint {
        base: base_lines,
        target: target_lines,
    };
    for point in ordered.into_iter().chain(std::iter::once(final_point)) {
        if point.base <= base_pos || point.target <= target_pos {
            continue;
        }
        let base_empty = point.base == base_pos;
        let target_empty = point.target == target_pos;
        if base_empty && target_empty {
            continue;
        }
        if base_empty {
            chunks.push(Chunk {
                kind: ChangeKind::Insert,
                base: base_pos..base_pos,
                target: target_pos..point.target,
            });
        } else if target_empty {
            chunks.push(Chunk {
                kind: ChangeKind::Delete,
                base: base_pos..point.base,
                target: target_pos..target_pos,
            });
        } else {
            let base_slice = base.slice_lines(base_pos, point.base);
            let target_slice = target.slice_lines(target_pos, point.target);
            let segment = diff_pair_with(&base_slice, &target_slice, algorithm, options);
            for mut chunk in segment.chunks {
                chunk.base.start += base_pos;
                chunk.base.end += base_pos;
                chunk.target.start += target_pos;
                chunk.target.end += target_pos;
                chunks.push(chunk);
            }
        }
        base_pos = point.base;
        target_pos = point.target;
    }
    merge_equal_chunks(Diff::new(chunks))
}

fn merge_equal_chunks(diff: Diff) -> Diff {
    let mut chunks: Vec<Chunk> = Vec::with_capacity(diff.chunks.len());
    for chunk in diff.chunks {
        if let Some(last) = chunks.last_mut() {
            if last.kind == ChangeKind::Equal && chunk.kind == ChangeKind::Equal {
                last.base.end = chunk.base.end;
                last.target.end = chunk.target.end;
                continue;
            }
        }
        chunks.push(chunk);
    }
    Diff::new(chunks)
}

/// A full two-way diff result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diff {
    pub chunks: Vec<Chunk>,
    /// Number of added lines (target side).
    pub added: u32,
    /// Number of removed lines (base side).
    pub removed: u32,
}

impl Diff {
    pub fn new(chunks: Vec<Chunk>) -> Self {
        let (mut added, mut removed) = (0u32, 0u32);
        for chunk in &chunks {
            let base_len = chunk.base.end.saturating_sub(chunk.base.start);
            let target_len = chunk.target.end.saturating_sub(chunk.target.start);
            match chunk.kind {
                ChangeKind::Equal => {}
                ChangeKind::Insert => added += target_len,
                ChangeKind::Delete => removed += base_len,
                ChangeKind::Replace | ChangeKind::Conflict => {
                    added += target_len;
                    removed += base_len;
                }
            }
        }
        Self {
            chunks,
            added,
            removed,
        }
    }

    pub fn changes(&self) -> impl Iterator<Item = &Chunk> {
        self.chunks.iter().filter(|c| c.kind.is_change())
    }
}

/// Suppress whitespace-only / filtered differences by remapping.
///
/// `keep` returns true for lines that participate in the comparison. Pairs of
/// runs whose removed lines are all filtered and whose added lines are all
/// filtered collapse to `Equal` (Meld's "same when filtered" semantics).
pub fn apply_line_filter(diff: Diff, base_keep: &[bool], target_keep: &[bool]) -> Diff {
    let mut chunks = diff.chunks;
    for chunk in &mut chunks {
        if chunk.kind == ChangeKind::Equal {
            continue;
        }
        let base_kept = chunk
            .base
            .clone()
            .any(|i| base_keep.get(i as usize).copied().unwrap_or(true));
        let target_kept = chunk
            .target
            .clone()
            .any(|i| target_keep.get(i as usize).copied().unwrap_or(true));
        if !base_kept && !target_kept {
            chunk.kind = ChangeKind::Equal;
        }
    }
    Diff::new(chunks)
}

/// Diff module internals. Wrapper kept separate so the public surface stays
/// small and the engine can be swapped.
mod imp {
    use super::{Algorithm, ChangeKind, Chunk, Diff, DiffSide};
    use imara_diff::{Algorithm as ImaraAlgorithm, Diff as ImaraDiff, InternedInput, TokenSource};

    /// Tokenises text into lines *without* their line terminator.
    ///
    /// `imara-diff`'s built-in `&str` source keeps the newline in each token and
    /// therefore reports a missing final newline as a changed line. A comparison
    /// tool should compare line content; line-ending differences are represented
    /// by the trailing-empty-line chunk instead.
    #[derive(Clone, Copy)]
    struct ContentLines<'a> {
        text: &'a str,
        pos: usize,
    }

    impl<'a> ContentLines<'a> {
        fn new(text: &'a str) -> Self {
            Self { text, pos: 0 }
        }
    }

    impl<'a> Iterator for ContentLines<'a> {
        type Item = &'a str;

        fn next(&mut self) -> Option<&'a str> {
            if self.pos >= self.text.len() {
                return None;
            }
            let rest = &self.text[self.pos..];
            match rest.find('\n') {
                Some(end) => {
                    self.pos += end + 1;
                    Some(&rest[..end])
                }
                None => {
                    self.pos = self.text.len();
                    Some(rest)
                }
            }
        }
    }

    impl<'a> TokenSource for ContentLines<'a> {
        type Token = &'a str;
        type Tokenizer = Self;

        fn tokenize(&self) -> Self {
            *self
        }

        fn estimate_tokens(&self) -> u32 {
            (self.text.len() / 24).max(1) as u32
        }
    }

    pub fn compute(
        base: &DiffSide,
        target: &DiffSide,
        algorithm: Algorithm,
        postprocess: bool,
    ) -> Diff {
        // Prefix/suffix trimming happens naturally inside imara-diff, but an
        // explicit fast path avoids interning entirely for identical sides.
        if base.line_count() == target.line_count()
            && base.hashes == target.hashes
            && base.text() == target.text()
        {
            let chunks = vec![Chunk::new(
                ChangeKind::Equal,
                0..base.line_count(),
                0..target.line_count(),
            )];
            return Diff::new(chunks);
        }

        let input = InternedInput::new(
            ContentLines::new(base.text()),
            ContentLines::new(target.text()),
        );
        let mut diff = ImaraDiff::compute(
            match algorithm {
                Algorithm::Histogram => ImaraAlgorithm::Histogram,
                Algorithm::Myers => ImaraAlgorithm::Myers,
            },
            &input,
        );
        if postprocess {
            diff.postprocess_lines(&input);
        }

        let mut chunks = Vec::new();
        for hunk in diff.hunks() {
            // imara-diff ranges are line indices in the interned sequences.
            let base_range = hunk.before.clone();
            let target_range = hunk.after.clone();
            let kind = if hunk.before.is_empty() {
                ChangeKind::Insert
            } else if hunk.after.is_empty() {
                ChangeKind::Delete
            } else {
                ChangeKind::Replace
            };
            chunks.push(Chunk::new(kind, base_range, target_range));
        }
        // imara-diff only returns hunks for differences, so reconstruct the
        // equal gaps so callers can render contiguous line maps.
        let base_logical = base.logical_line_count();
        let target_logical = target.logical_line_count();
        rebuild_equal_gaps(&mut chunks, base_logical, target_logical);
        append_trailing_empty_line(&mut chunks, base, target, base_logical, target_logical);
        Diff::new(chunks)
    }

    /// `imara-diff` drops a final empty line (a trailing newline is not a
    /// token). Re-attach that line so the chunk map covers the editor buffers.
    fn append_trailing_empty_line(
        chunks: &mut Vec<Chunk>,
        base: &DiffSide,
        target: &DiffSide,
        base_logical: u32,
        target_logical: u32,
    ) {
        let base_extra = base.line_count() - base_logical;
        let target_extra = target.line_count() - target_logical;
        match (base_extra, target_extra) {
            (0, 0) => {}
            (1, 1) => chunks.push(Chunk::new(
                ChangeKind::Equal,
                base_logical..base.line_count(),
                target_logical..target.line_count(),
            )),
            (1, 0) => chunks.push(Chunk::new(
                ChangeKind::Delete,
                base_logical..base.line_count(),
                target_logical..target_logical,
            )),
            (0, 1) => chunks.push(Chunk::new(
                ChangeKind::Insert,
                base_logical..base_logical,
                target_logical..target.line_count(),
            )),
            _ => unreachable!("a text has at most one trailing empty line"),
        }
    }

    fn rebuild_equal_gaps(chunks: &mut Vec<Chunk>, base_len: u32, target_len: u32) {
        let mut out = Vec::with_capacity(chunks.len() * 2 + 1);
        let (mut bpos, mut tpos) = (0u32, 0u32);
        for chunk in chunks.drain(..) {
            debug_assert!(
                chunk.base.end <= base_len && chunk.target.end <= target_len,
                "imara-diff produced a range outside the token model"
            );
            if chunk.base.start > bpos || chunk.target.start > tpos {
                out.push(Chunk::new(
                    ChangeKind::Equal,
                    bpos..chunk.base.start,
                    tpos..chunk.target.start,
                ));
            }
            bpos = chunk.base.end;
            tpos = chunk.target.end;
            out.push(chunk);
        }
        if bpos < base_len || tpos < target_len {
            out.push(Chunk::new(
                ChangeKind::Equal,
                bpos..base_len,
                tpos..target_len,
            ));
        }
        *chunks = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side(text: &str) -> DiffSide {
        DiffSide::new(text)
    }

    #[test]
    fn identical_texts_produce_one_equal_chunk() {
        let d = diff_pair(&side("a\nb\nc\n"), &side("a\nb\nc\n"), Algorithm::Histogram);
        assert_eq!(d.chunks.len(), 1);
        assert_eq!(d.chunks[0].kind, ChangeKind::Equal);
        // A trailing newline yields a final empty line, matching GTK buffers.
        assert_eq!(d.chunks[0].base, 0..4);
        assert_eq!(d.chunks[0].target, 0..4);
        assert_eq!(d.added, 0);
        assert_eq!(d.removed, 0);
    }

    #[test]
    fn histogram_matches_last_line_without_trailing_newline() {
        // Regression for line tokenisation: the trailing newline must not
        // make the last line unmatchable. Histogram finds the single-line
        // replace; Myers' pruning heuristic is allowed to be non-minimal.
        let d = diff_pair(&side("c\nc"), &side("a\nd\na\nc\nd"), Algorithm::Histogram);
        assert_eq!(d.added + d.removed, 5, "chunks: {:?}", d.chunks);
    }

    #[test]
    fn sync_points_force_alignment() {
        let d = diff_pair_sync(
            &side("x\n1\n2\n3\n"),
            &side("1\n2\n3\nx\n"),
            &[SyncPoint { base: 1, target: 1 }],
            Algorithm::Histogram,
            &DiffOptions::default(),
        );
        // The sync point pins x against 1 even though the plain diff would
        // delete x at the top and insert it at the bottom.
        assert_eq!(d.chunks[0].kind, ChangeKind::Replace);
        assert_eq!(d.chunks[0].base, 0..1);
        assert_eq!(d.chunks[0].target, 0..1);
        let mut base = 0;
        let mut target = 0;
        for chunk in &d.chunks {
            assert_eq!(chunk.base.start, base);
            assert_eq!(chunk.target.start, target);
            base = chunk.base.end;
            target = chunk.target.end;
        }
        assert_eq!(base, 5);
        assert_eq!(target, 5);
    }

    #[test]
    fn sync_points_split_insertions() {
        let d = diff_pair_sync(
            &side("a\nb\n"),
            &side("a\nX\nb\n"),
            &[SyncPoint { base: 1, target: 2 }],
            Algorithm::Histogram,
            &DiffOptions::default(),
        );
        let changes: Vec<_> = d.changes().collect();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Insert);
        assert_eq!(changes[0].base, 1..1);
        assert_eq!(changes[0].target, 1..2);
    }

    #[test]
    fn detects_single_line_replace() {
        let d = diff_pair(&side("a\nb\nc\n"), &side("a\nB\nc\n"), Algorithm::Histogram);
        let changes: Vec<_> = d.changes().collect();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Replace);
        assert_eq!(changes[0].base, 1..2);
        assert_eq!(changes[0].target, 1..2);
    }

    #[test]
    fn ignore_blank_lines_collapses_blank_only_changes() {
        let options = DiffOptions {
            ignore_blank_lines: true,
            ..DiffOptions::default()
        };
        let d = diff_pair_with(
            &side("a\n\nb\n"),
            &side("a\nb\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 0, "chunks: {:?}", d.chunks);
        assert_eq!(d.added, 0);
        assert_eq!(d.removed, 0);
    }

    #[test]
    fn ignore_blank_lines_keeps_real_changes() {
        let options = DiffOptions {
            ignore_blank_lines: true,
            ..DiffOptions::default()
        };
        let d = diff_pair_with(
            &side("a\n\nb\n"),
            &side("a\nB\n\nb\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 1, "chunks: {:?}", d.chunks);
    }

    #[test]
    fn detects_insert_and_delete() {
        let ins = diff_pair(&side("a\nc\n"), &side("a\nb\nc\n"), Algorithm::Histogram);
        assert_eq!(ins.changes().count(), 1);
        let del = diff_pair(&side("a\nb\nc\n"), &side("a\nc\n"), Algorithm::Histogram);
        let change = del.changes().next().unwrap();
        assert_eq!(change.kind, ChangeKind::Delete);
        assert_eq!(change.base, 1..2);
        assert_eq!(change.target, 1..1);
    }

    #[test]
    fn line_ranges_cover_inputs() {
        let d = diff_pair(
            &side("one\ntwo\nthree\nfour\nfive\n"),
            &side("one\n2\nthree\nfour\n5\n"),
            Algorithm::Histogram,
        );
        let mut last_base = 0;
        let mut last_target = 0;
        for chunk in &d.chunks {
            assert_eq!(chunk.base.start, last_base);
            assert_eq!(chunk.target.start, last_target);
            last_base = chunk.base.end;
            last_target = chunk.target.end;
        }
        assert_eq!(last_base, 6);
        assert_eq!(last_target, 6);
    }

    #[test]
    fn empty_sides_are_handled() {
        let d = diff_pair(&side(""), &side("a\nb\n"), Algorithm::Histogram);
        assert!(d.changes().any(|c| c.kind == ChangeKind::Insert));
        let d = diff_pair(&side("a\n"), &side(""), Algorithm::Histogram);
        assert!(d.changes().any(|c| c.kind == ChangeKind::Delete));
    }

    #[test]
    fn text_filters_remove_matches() {
        let options = DiffOptions {
            ignore_blank_lines: false,
            text_filters: vec![r"\d+".to_owned()],
        };
        let d = diff_pair_with(
            &side("port: 8000\nhost: a\n"),
            &side("port: 9000\nhost: a\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 0, "chunks: {:?}", d.chunks);

        let d = diff_pair_with(
            &side("port: 8000\nhost: a\n"),
            &side("port: 9000\nhost: b\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 1, "chunks: {:?}", d.chunks);
    }
}

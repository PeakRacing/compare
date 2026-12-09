//! Three-way combination of two two-way diffs against a middle pane.
//!
//! GUI model (Meld compatible): panes are LOCAL, MERGED (middle, editable
//! output), REMOTE. [`combine`] turns the two independent diffs into one
//! conflict-aware chunk list whose ranges cover all three panes, so the view can
//! decorate and navigate every pane with a single chunk sequence.
//!
//! Meld's `AutoMergeDiffer` additionally rewrites the middle pane on load. That
//! is a separate, optional step (CLI `--auto-merge`); the chunk model here is
//! purely descriptive.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::{Algorithm, ChangeKind, Diff, DiffSide, diff_pair};

/// A chunk of the three-way view with aligned ranges in all panes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeChunk {
    pub kind: ChangeKind,
    /// Line range in the merged (middle) pane.
    pub merged: Range<u32>,
    /// Corresponding line range in LOCAL. Equal to `merged` when LOCAL is
    /// untouched for this chunk.
    pub local: Range<u32>,
    /// Corresponding line range in REMOTE. Equal to `merged` when REMOTE is
    /// untouched for this chunk.
    pub remote: Range<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Local,
    Remote,
}

#[derive(Clone, Debug)]
struct Change {
    side: Side,
    merged: Range<u32>,
    other: Range<u32>,
}

#[derive(Clone, Debug)]
struct Group {
    merged: Range<u32>,
    local: bool,
    remote: bool,
    local_delta: i64,
    remote_delta: i64,
}

fn collect(diff: &Diff, side: Side) -> Vec<Change> {
    diff.changes()
        .map(|chunk| Change {
            side,
            merged: chunk.base.clone(),
            other: chunk.target.clone(),
        })
        .collect()
}

/// Whether two merged-pane ranges interact. Empty ranges (pure inserts) are
/// points and only overlap a non-empty range strictly inside it, or another
/// empty range at the same point.
fn touches(a: &Range<u32>, b: &Range<u32>) -> bool {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => a.start == b.start,
        (true, false) => b.start < a.start && a.start < b.end,
        (false, true) => a.start < b.start && b.start < a.end,
        (false, false) => a.start < b.end && b.start < a.end,
    }
}

fn classify(merged_len: u32, side_len: u32) -> ChangeKind {
    if merged_len == 0 {
        ChangeKind::Insert
    } else if side_len == 0 {
        ChangeKind::Delete
    } else {
        ChangeKind::Replace
    }
}

/// Combine LOCAL-vs-MERGED and MERGED-vs-REMOTE diffs into aligned chunks.
///
/// `merged_lines`, `local_lines` and `remote_lines` are the pane line counts
/// (`DiffSide::line_count`); they close out the trailing equal chunk.
pub fn combine(
    local_vs_merged: &Diff,
    merged_vs_remote: &Diff,
    merged_lines: u32,
    local_lines: u32,
    remote_lines: u32,
) -> Vec<MergeChunk> {
    let mut changes = collect(local_vs_merged, Side::Local);
    changes.extend(collect(merged_vs_remote, Side::Remote));
    changes.sort_by_key(|change| (change.merged.start, change.merged.end));

    let mut groups: Vec<Group> = Vec::new();
    for change in changes {
        let delta = change.other.len() as i64 - change.merged.len() as i64;
        let merge_into = groups
            .last()
            .is_some_and(|group| touches(&group.merged, &change.merged));
        match groups.last_mut() {
            Some(group) if merge_into => {
                group.merged.start = group.merged.start.min(change.merged.start);
                group.merged.end = group.merged.end.max(change.merged.end);
                match change.side {
                    Side::Local => {
                        group.local = true;
                        group.local_delta += delta;
                    }
                    Side::Remote => {
                        group.remote = true;
                        group.remote_delta += delta;
                    }
                }
            }
            _ => groups.push(Group {
                merged: change.merged.clone(),
                local: change.side == Side::Local,
                remote: change.side == Side::Remote,
                local_delta: if change.side == Side::Local { delta } else { 0 },
                remote_delta: if change.side == Side::Remote {
                    delta
                } else {
                    0
                },
            }),
        }
    }

    let mut emitter = Emitter {
        out: Vec::new(),
        merged_pos: 0,
        local_pos: 0,
        remote_pos: 0,
    };

    for group in groups {
        if emitter.merged_pos < group.merged.start {
            let gap = group.merged.start - emitter.merged_pos;
            let merged = emitter.merged_pos..group.merged.start;
            emitter.push(ChangeKind::Equal, merged, gap, gap);
        }
        let merged_len = group.merged.end - group.merged.start;
        let local_len = (merged_len as i64 + group.local_delta).max(0) as u32;
        let remote_len = (merged_len as i64 + group.remote_delta).max(0) as u32;
        let kind = match (group.local, group.remote) {
            (true, true) => ChangeKind::Conflict,
            (true, false) => classify(merged_len, local_len),
            (false, true) => classify(merged_len, remote_len),
            (false, false) => unreachable!("group without a change"),
        };
        let merged = group.merged.clone();
        emitter.push(kind, merged, local_len, remote_len);
    }

    if emitter.merged_pos < merged_lines {
        let merged = emitter.merged_pos..merged_lines;
        let local_len = local_lines.saturating_sub(emitter.local_pos);
        let remote_len = remote_lines.saturating_sub(emitter.remote_pos);
        emitter.push(ChangeKind::Equal, merged, local_len, remote_len);
    }

    debug_assert_eq!(emitter.merged_pos, merged_lines);
    debug_assert_eq!(emitter.local_pos, local_lines);
    debug_assert_eq!(emitter.remote_pos, remote_lines);
    emitter.out
}

struct Emitter {
    out: Vec<MergeChunk>,
    merged_pos: u32,
    local_pos: u32,
    remote_pos: u32,
}

impl Emitter {
    fn push(&mut self, kind: ChangeKind, merged: Range<u32>, local_len: u32, remote_len: u32) {
        let merged_end = merged.end;
        let local = self.local_pos..self.local_pos + local_len;
        let remote = self.remote_pos..self.remote_pos + remote_len;
        self.out.push(MergeChunk {
            kind,
            merged,
            local: local.clone(),
            remote: remote.clone(),
        });
        self.merged_pos = merged_end;
        self.local_pos = local.end;
        self.remote_pos = remote.end;
    }
}

/// Number of chunks that still need a user decision.
pub fn unresolved_count(chunks: &[MergeChunk]) -> usize {
    chunks
        .iter()
        .filter(|chunk| chunk.kind == ChangeKind::Conflict)
        .count()
}

/// Result of Meld-style auto-merging into the middle pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMergeOutput {
    pub text: String,
    /// Chunks that could not be resolved and were left as conflict markers.
    pub unresolved: usize,
    /// Chunks that were applied or auto-resolved.
    pub applied: usize,
}

/// Which pane wins when the user asks to merge everything from one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeSide {
    Local,
    Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeOperation {
    Auto,
    Pull(MergeSide),
    Resolve(MergeSide),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LineBlock<'a> {
    text: &'a str,
    tags: &'a [u8],
    // A block containing one empty line and a block containing no lines
    // have the same bytes but are different when joined to their neighbors.
    lines: usize,
}

impl<'a> LineBlock<'a> {
    fn at(side: &'a DiffSide, range: &Range<u32>) -> Self {
        let (text, tags) = side.slice_text_and_tags(range.start, range.end);
        Self {
            text,
            tags,
            lines: range.len(),
        }
    }
}

struct MergeWriter<F> {
    text: String,
    lines: usize,
    map_rows: F,
}

impl<F: FnMut(Option<Range<u32>>, &[u8], usize)> MergeWriter<F> {
    fn copy(&mut self, block: LineBlock<'_>, result_rows: Option<Range<u32>>) {
        if block.lines > 0 {
            (self.map_rows)(result_rows, block.tags, self.lines);
            self.push(block);
        }
    }

    fn push(&mut self, block: LineBlock<'_>) {
        if self.lines != 0 {
            self.text.push('\n');
        }
        self.text.push_str(block.text);
        self.lines += block.lines;
    }

    fn line(&mut self, text: &'static str) {
        self.push(LineBlock {
            text,
            tags: &[],
            lines: 1,
        });
    }
}

/// Merge using borrowed line indexes. Reports retained and one-for-one
/// replacement ranges with their new starting rows, for per-line metadata.
pub fn merge_indexed(
    merged: &DiffSide,
    local: &DiffSide,
    remote: &DiffSide,
    operation: MergeOperation,
    mut map_result_rows: impl FnMut(Range<u32>, usize),
) -> AutoMergeOutput {
    let local_diff = diff_pair(merged, local, Algorithm::Histogram);
    let remote_diff = diff_pair(merged, remote, Algorithm::Histogram);
    let chunks = combine(
        &local_diff,
        &remote_diff,
        merged.line_count(),
        local.line_count(),
        remote.line_count(),
    );
    merge_chunks(
        merged,
        local,
        remote,
        chunks,
        operation,
        |rows, _, start| {
            if let Some(rows) = rows {
                map_result_rows(rows, start);
            }
        },
    )
}

/// Render the supplied three-way alignment. Each copied block reports its
/// source tags, any one-to-one result rows, and its first output row.
pub fn merge_chunks(
    merged: &DiffSide,
    local: &DiffSide,
    remote: &DiffSide,
    chunks: Vec<MergeChunk>,
    operation: MergeOperation,
    map_rows: impl FnMut(Option<Range<u32>>, &[u8], usize),
) -> AutoMergeOutput {
    let mut out = MergeWriter {
        text: String::with_capacity(merged.text().len()),
        lines: 0,
        map_rows,
    };
    let mut unresolved = 0usize;
    let mut applied = 0usize;
    for chunk in chunks {
        let middle = LineBlock::at(merged, &chunk.merged);
        if chunk.kind == ChangeKind::Equal {
            out.copy(middle, Some(chunk.merged));
            continue;
        }
        let chosen = match operation {
            MergeOperation::Auto => {
                let left = LineBlock::at(local, &chunk.local);
                let right = LineBlock::at(remote, &chunk.remote);
                let chosen = if chunk.kind == ChangeKind::Conflict
                    && left != right
                    && left != middle
                    && right != middle
                {
                    out.line("<<<<<<< LOCAL");
                    out.copy(left, None);
                    out.line("=======");
                    out.copy(right, None);
                    out.line(">>>>>>> REMOTE");
                    unresolved += 1;
                    continue;
                } else if left != middle {
                    left
                } else {
                    right
                };
                applied += 1;
                chosen
            }
            MergeOperation::Pull(_) if chunk.kind == ChangeKind::Conflict => {
                unresolved += 1;
                middle
            }
            MergeOperation::Pull(side) | MergeOperation::Resolve(side) => {
                let chosen = match side {
                    MergeSide::Local => LineBlock::at(local, &chunk.local),
                    MergeSide::Remote => LineBlock::at(remote, &chunk.remote),
                };
                if chosen != middle {
                    applied += 1;
                }
                chosen
            }
        };
        let retained = (chosen.lines == middle.lines).then_some(chunk.merged);
        out.copy(chosen, retained);
    }
    AutoMergeOutput {
        text: out.text,
        unresolved,
        applied,
    }
}

fn merge_texts(
    merged: &str,
    local: &str,
    remote: &str,
    operation: MergeOperation,
) -> AutoMergeOutput {
    merge_indexed(
        &DiffSide::new(merged),
        &DiffSide::new(local),
        &DiffSide::new(remote),
        operation,
        |_, _| {},
    )
}

/// Apply changes from either side and mark conflicts that need a decision.
pub fn auto_merge(merged: &str, local: &str, remote: &str) -> AutoMergeOutput {
    merge_texts(merged, local, remote, MergeOperation::Auto)
}

/// Pull every non-conflicting change from one side into the MERGED pane.
///
/// Conflict chunks are left untouched, matching Meld's "pull all changes"
/// actions; use [`auto_merge`] to also resolve unambiguous conflicts, or
/// [`resolve_all`] to take one side everywhere.
pub fn pull_all(merged: &str, local: &str, remote: &str, side: MergeSide) -> AutoMergeOutput {
    merge_texts(merged, local, remote, MergeOperation::Pull(side))
}

/// Resolve every chunk by taking `side` verbatim: conflicts, inserts and
/// replacements all follow the chosen pane, so no conflict markers remain.
pub fn resolve_all(merged: &str, local: &str, remote: &str, side: MergeSide) -> AutoMergeOutput {
    merge_texts(merged, local, remote, MergeOperation::Resolve(side))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Algorithm, DiffSide, diff_pair};

    fn lines(text: &str) -> u32 {
        DiffSide::new(text).line_count()
    }

    fn combined(merged: &str, local: &str, remote: &str) -> Vec<MergeChunk> {
        let merged_side = DiffSide::new(merged);
        let local_diff = diff_pair(&merged_side, &DiffSide::new(local), Algorithm::Histogram);
        let remote_diff = diff_pair(&merged_side, &DiffSide::new(remote), Algorithm::Histogram);
        let chunks = combine(
            &local_diff,
            &remote_diff,
            lines(merged),
            lines(local),
            lines(remote),
        );
        // Ranges must tile every pane exactly once.
        let mut m = 0;
        let mut l = 0;
        let mut r = 0;
        for chunk in &chunks {
            assert_eq!(chunk.merged.start, m);
            assert_eq!(chunk.local.start, l);
            assert_eq!(chunk.remote.start, r);
            m = chunk.merged.end;
            l = chunk.local.end;
            r = chunk.remote.end;
        }
        assert_eq!(m, lines(merged));
        assert_eq!(l, lines(local));
        assert_eq!(r, lines(remote));
        chunks
    }

    #[test]
    fn local_only_replace_produces_one_change() {
        let chunks = combined("a\nb\nc\n", "a\nB\nc\n", "a\nb\nc\n");
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].kind, ChangeKind::Equal);
        assert_eq!(chunks[1].kind, ChangeKind::Replace);
        assert_eq!(chunks[1].merged, 1..2);
        assert_eq!(chunks[1].local, 1..2);
        assert_eq!(chunks[1].remote, 1..2);
        assert_eq!(chunks[2].kind, ChangeKind::Equal);
        assert!(chunks[2].merged.end == 4);
    }

    #[test]
    fn overlapping_edits_conflict() {
        let chunks = combined("a\nb\nc\n", "a\nX\nc\n", "a\nY\nc\n");
        let conflict = chunks
            .iter()
            .find(|chunk| chunk.kind == ChangeKind::Conflict)
            .expect("conflict chunk");
        assert_eq!(conflict.merged, 1..2);
        assert_eq!(conflict.local, 1..2);
        assert_eq!(conflict.remote, 1..2);
        assert_eq!(unresolved_count(&chunks), 1);
    }

    #[test]
    fn inserts_at_same_point_conflict() {
        let chunks = combined("a\nb\n", "a\nX\nb\n", "a\nY\nb\n");
        let conflict = chunks
            .iter()
            .find(|chunk| chunk.kind == ChangeKind::Conflict)
            .expect("conflict chunk");
        assert_eq!(conflict.merged, 1..1);
        assert_eq!(conflict.local, 1..2);
        assert_eq!(conflict.remote, 1..2);
    }

    #[test]
    fn disjoint_edits_stay_separate() {
        let merged = "a\nb\nc\nd\ne\n";
        let chunks = combined(merged, "a\nB\nc\nd\ne\n", "a\nb\nc\nD\ne\n");
        let changed: Vec<_> = chunks
            .iter()
            .filter(|chunk| chunk.kind != ChangeKind::Equal)
            .collect();
        assert_eq!(changed.len(), 2);
        assert_eq!(changed[0].merged, 1..2);
        assert_eq!(changed[1].merged, 3..4);
    }

    #[test]
    fn local_delete_has_empty_local_range() {
        let chunks = combined("a\nb\nc\n", "a\nc\n", "a\nb\nc\n");
        let change = chunks
            .iter()
            .find(|chunk| chunk.kind == ChangeKind::Delete)
            .expect("delete chunk");
        assert_eq!(change.merged, 1..2);
        assert_eq!(change.local, 1..1);
        assert_eq!(change.remote, 1..2);
    }

    #[test]
    fn conflict_side_range_includes_unchanged_lines() {
        // LOCAL rewrites two lines; REMOTE rewrites only the first. The
        // conflict still covers the full merged region on every side.
        let chunks = combined("a\nb\nc\nd\n", "a\nB\nC\nd\n", "a\nX\nc\nd\n");
        let conflict = chunks
            .iter()
            .find(|chunk| chunk.kind == ChangeKind::Conflict)
            .expect("conflict chunk");
        assert_eq!(conflict.merged, 1..3);
        assert_eq!(conflict.local, 1..3);
        assert_eq!(conflict.remote, 1..3);
    }

    #[test]
    fn local_insertion_shifts_unchanged_remote_region() {
        // LOCAL replaces one line with two, shifting later local line numbers.
        // A following REMOTE-only change must still map monotonically.
        let chunks = combined("a\nb\nc\nd\n", "a\nB1\nB2\nc\nd\n", "a\nb\nC\nd\n");
        let remote = chunks
            .iter()
            .find(|chunk| chunk.kind != ChangeKind::Equal && chunk.merged == (2..3))
            .expect("remote change");
        assert_eq!(remote.merged, 2..3);
        assert_eq!(remote.local, 3..4);
    }

    #[test]
    fn auto_merge_applies_both_sides() {
        let out = auto_merge("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n");
        assert_eq!(out.text, "A\nb\nC\n");
        assert_eq!(out.unresolved, 0);
    }

    #[test]
    fn auto_merge_resolves_identical_conflict() {
        let out = auto_merge("a\nb\nc\n", "a\nX\nc\n", "a\nX\nc\n");
        assert_eq!(out.text, "a\nX\nc\n");
        assert_eq!(out.unresolved, 0);
    }

    #[test]
    fn auto_merge_keeps_true_conflict_markers() {
        let out = auto_merge("a\nb\nc\n", "a\nL\nc\n", "a\nR\nc\n");
        assert_eq!(out.unresolved, 1);
        assert!(out.text.contains("<<<<<<< LOCAL"));
        assert!(out.text.contains(">>>>>>> REMOTE"));
    }

    #[test]
    fn auto_merge_takes_side_that_changed() {
        // LOCAL untouched; REMOTE edits the middle line.
        let out = auto_merge("a\nb\nc\n", "a\nb\nc\n", "a\nR\nc\n");
        assert_eq!(out.text, "a\nR\nc\n");
        assert_eq!(out.unresolved, 0);
    }

    #[test]
    fn pull_all_local_applies_only_local_changes() {
        let out = pull_all("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n", MergeSide::Local);
        assert_eq!(out.text, "A\nb\nc\n");
        assert_eq!(out.applied, 1);
        assert_eq!(out.unresolved, 0);
    }

    #[test]
    fn pull_all_remote_applies_only_remote_changes() {
        let out = pull_all("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n", MergeSide::Remote);
        assert_eq!(out.text, "a\nb\nC\n");
        assert_eq!(out.applied, 1);
    }

    #[test]
    fn pull_all_leaves_conflicts_untouched() {
        let out = pull_all("a\nb\nc\n", "a\nL\nc\n", "a\nR\nc\n", MergeSide::Local);
        assert_eq!(out.text, "a\nb\nc\n");
        assert_eq!(out.applied, 0);
        assert_eq!(out.unresolved, 1);
    }

    #[test]
    fn resolve_all_takes_one_side_everywhere() {
        let out = resolve_all("a\nb\nc\n", "a\nL\nc\n", "a\nR\nc\n", MergeSide::Remote);
        assert_eq!(out.text, "a\nR\nc\n");
        assert_eq!(out.unresolved, 0);
        assert_eq!(out.applied, 1);
    }

    #[test]
    fn bulk_merge_keeps_empty_rows_and_distinguishes_an_empty_file_from_an_inserted_line() {
        assert_eq!(auto_merge("", "\n", "").text, "\n");
        assert_eq!(auto_merge("甲\n", "甲", "甲\n").text, "甲");
        assert_eq!(
            auto_merge("甲\n乙\n", "甲\n\n乙\n", "甲\n乙\n").text,
            "甲\n\n乙\n"
        );
        assert_eq!(auto_merge("", "", "").text, "");
        assert_eq!(
            auto_merge("top\nbase\nbottom", "top\n\nbottom", "top\nremote\nbottom").text,
            "top\n<<<<<<< LOCAL\n\n=======\nremote\n>>>>>>> REMOTE\nbottom"
        );
    }

    #[test]
    fn resolving_all_reconstructs_each_side_with_or_without_a_final_newline() {
        let samples = [
            "",
            "甲",
            "甲🧪\n",
            "\n",
            "\n甲\n\n",
            "one\nthree",
            "one\n\nthree\n",
        ];
        for base in samples {
            for local in samples {
                for remote in samples {
                    for (side, expected) in [(MergeSide::Local, local), (MergeSide::Remote, remote)]
                    {
                        let out = resolve_all(base, local, remote, side);
                        assert_eq!(
                            out.text, expected,
                            "base={base:?} local={local:?} remote={remote:?} side={side:?}"
                        );
                        assert_eq!(out.unresolved, 0);
                    }
                }
            }
        }
    }
}

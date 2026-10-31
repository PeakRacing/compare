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

use crate::{ChangeKind, Diff};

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

fn side_lines(side: &crate::DiffSide, range: &Range<u32>) -> Vec<String> {
    side.lines()
        .skip(range.start as usize)
        .take((range.end - range.start) as usize)
        .map(str::to_owned)
        .collect()
}

fn compute_chunks(
    merged: &str,
    local: &str,
    remote: &str,
) -> (
    Vec<MergeChunk>,
    crate::DiffSide,
    crate::DiffSide,
    crate::DiffSide,
) {
    use crate::{Algorithm, DiffSide, diff_pair};

    let merged_side = DiffSide::new(merged.to_owned());
    let local_side = DiffSide::new(local.to_owned());
    let remote_side = DiffSide::new(remote.to_owned());
    let local_diff = diff_pair(&merged_side, &local_side, Algorithm::Histogram);
    let remote_diff = diff_pair(&merged_side, &remote_side, Algorithm::Histogram);
    let chunks = combine(
        &local_diff,
        &remote_diff,
        merged_side.line_count(),
        local_side.line_count(),
        remote_side.line_count(),
    );
    (chunks, merged_side, local_side, remote_side)
}

/// Auto-merge LOCAL and REMOTE changes into the MERGED pane.
///
/// Non-conflicting changes from either side are applied. A conflict is resolved
/// automatically when the two sides agree, or when one side is unchanged from
/// the middle; anything else is left as a `<<<<<<< LOCAL` marker block.
pub fn auto_merge(merged: &str, local: &str, remote: &str) -> AutoMergeOutput {
    let (chunks, merged_side, local_side, remote_side) = compute_chunks(merged, local, remote);

    let mut out: Vec<String> = Vec::new();
    let mut unresolved = 0usize;
    let mut applied = 0usize;
    for chunk in chunks {
        let middle = side_lines(&merged_side, &chunk.merged);
        let left = side_lines(&local_side, &chunk.local);
        let right = side_lines(&remote_side, &chunk.remote);
        match chunk.kind {
            ChangeKind::Equal => out.extend(middle),
            ChangeKind::Conflict => {
                if left == right {
                    out.extend(left);
                    applied += 1;
                } else if left == middle {
                    out.extend(right);
                    applied += 1;
                } else if right == middle {
                    out.extend(left);
                    applied += 1;
                } else {
                    out.push("<<<<<<< LOCAL".to_owned());
                    out.extend(left);
                    out.push("=======".to_owned());
                    out.extend(right);
                    out.push(">>>>>>> REMOTE".to_owned());
                    unresolved += 1;
                }
            }
            _ => {
                // Exactly one side changed for this chunk.
                if left != middle {
                    out.extend(left);
                } else {
                    out.extend(right);
                }
                applied += 1;
            }
        }
    }

    AutoMergeOutput {
        text: out.join("\n"),
        unresolved,
        applied,
    }
}

/// Pull every non-conflicting change from one side into the MERGED pane.
///
/// Conflict chunks are left untouched, matching Meld's "pull all changes"
/// actions; use [`auto_merge`] to also resolve unambiguous conflicts, or
/// [`resolve_all`] to take one side everywhere.
pub fn pull_all(merged: &str, local: &str, remote: &str, side: MergeSide) -> AutoMergeOutput {
    let (chunks, merged_side, local_side, remote_side) = compute_chunks(merged, local, remote);

    let mut out: Vec<String> = Vec::new();
    let mut applied = 0usize;
    let mut unresolved = 0usize;
    for chunk in chunks {
        let middle = side_lines(&merged_side, &chunk.merged);
        let chosen = match side {
            MergeSide::Local => side_lines(&local_side, &chunk.local),
            MergeSide::Remote => side_lines(&remote_side, &chunk.remote),
        };
        match chunk.kind {
            ChangeKind::Equal => out.extend(middle),
            ChangeKind::Conflict => {
                out.extend(middle);
                unresolved += 1;
            }
            _ => {
                if chosen != middle {
                    out.extend(chosen);
                    applied += 1;
                } else {
                    out.extend(middle);
                }
            }
        }
    }

    AutoMergeOutput {
        text: out.join("\n"),
        unresolved,
        applied,
    }
}

/// Resolve every chunk by taking `side` verbatim: conflicts, inserts and
/// replacements all follow the chosen pane, so no conflict markers remain.
pub fn resolve_all(merged: &str, local: &str, remote: &str, side: MergeSide) -> AutoMergeOutput {
    let (chunks, merged_side, local_side, remote_side) = compute_chunks(merged, local, remote);

    let mut out: Vec<String> = Vec::new();
    let mut applied = 0usize;
    for chunk in chunks {
        let middle = side_lines(&merged_side, &chunk.merged);
        let chosen = match side {
            MergeSide::Local => side_lines(&local_side, &chunk.local),
            MergeSide::Remote => side_lines(&remote_side, &chunk.remote),
        };
        if chunk.kind == ChangeKind::Equal || chosen == middle {
            out.extend(middle);
        } else {
            out.extend(chosen);
            applied += 1;
        }
    }

    AutoMergeOutput {
        text: out.join("\n"),
        unresolved: 0,
        applied,
    }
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
}

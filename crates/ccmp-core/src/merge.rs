//! Three-way combination of two two-way diffs against a middle pane.
//!
//! GUI model (Meld compatible): panes are LOCAL, MERGED (middle, editable
//! output), REMOTE. `combine(local_vs_merged, merged_vs_remote)` produces a
//! conflict-aware chunk list over the middle pane.

use serde::{Deserialize, Serialize};

use crate::{ChangeKind, Diff};

/// A chunk of the merged (middle) pane that has one or two change sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeChunk {
    pub kind: ChangeKind,
    /// Line range in the merged pane.
    pub merged: std::ops::Range<u32>,
    /// Corresponding range in LOCAL, when this chunk touches it.
    pub local: Option<std::ops::Range<u32>>,
    /// Corresponding range in REMOTE, when this chunk touches it.
    pub remote: Option<std::ops::Range<u32>>,
}

/// Combine the two diffs into a conflict-aware list over the merged pane.
///
/// M0 implementation: concatenate the change chunks from both sides, tagged by
/// source, without the full Meld conflict heuristic. M2 replaces the body with
/// the paper's interval-merge algorithm (and `AutoMergeDiffer` semantics).
pub fn combine(local_vs_merged: &Diff, merged_vs_remote: &Diff) -> Vec<MergeChunk> {
    let mut out = Vec::new();
    for chunk in local_vs_merged.changes() {
        out.push(MergeChunk {
            kind: chunk.kind,
            merged: chunk.target.clone(),
            local: Some(chunk.base.clone()),
            remote: None,
        });
    }
    for chunk in merged_vs_remote.changes() {
        out.push(MergeChunk {
            kind: chunk.kind,
            merged: chunk.target.clone(),
            local: None,
            remote: Some(chunk.base.clone()),
        });
    }
    out.sort_by_key(|c| (c.merged.start, c.merged.end));
    out
}

/// Apply a merge chunk's source text into a merged document.
///
/// Returns the replacement `(range_in_merged, new_lines)` pairs, newest range
/// first so callers can apply them without invalidating earlier offsets.
pub fn apply_chunk(chunk: &MergeChunk, merged_lines: &mut Vec<String>) {
    let _ = (chunk, merged_lines);
    // Implemented in M2 together with conflict markers and source selection.
}

/// Number of unresolved conflicts (M2).
pub fn unresolved_count(_chunks: &[MergeChunk]) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Chunk;

    #[test]
    fn combine_is_empty_for_equal_diffs() {
        let diff = Diff::new(vec![Chunk::new(ChangeKind::Equal, 0..1, 0..1)]);
        assert!(combine(&diff, &diff).is_empty());
    }
}

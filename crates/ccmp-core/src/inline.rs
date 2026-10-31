//! Intra-line (word-level) diff used for inline highlighting.
//!
//! The public API is intentionally small: callers pass the two changed line
//! slices and get back ranges measured in bytes of each slice.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::ChangeKind;

/// A word-level chunk inside one replaced line pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineChunk {
    pub kind: ChangeKind,
    /// Byte range in the base line.
    pub base: Range<usize>,
    /// Byte range in the target line.
    pub target: Range<usize>,
}

/// Diff two strings at word granularity.
///
/// M0 implementation: trim the common prefix/suffix and report the middle as
/// one replacement. A token-level Myers diff replaces this in M1; the API does
/// not change.
pub fn diff_words(base: &str, target: &str) -> Vec<InlineChunk> {
    if base == target {
        return vec![InlineChunk {
            kind: ChangeKind::Equal,
            base: 0..base.len(),
            target: 0..target.len(),
        }];
    }
    let mut prefix = 0;
    for ((ai, ac), (bi, bc)) in base.char_indices().zip(target.char_indices()) {
        if ac != bc {
            break;
        }
        prefix = ai + ac.len_utf8();
        let _ = bi;
    }
    let mut suffix = 0;
    let mut base_iter = base[prefix..].chars().rev();
    let mut target_iter = target[prefix..].chars().rev();
    loop {
        match (base_iter.next(), target_iter.next()) {
            (Some(a), Some(b)) if a == b => suffix += a.len_utf8(),
            _ => break,
        }
    }
    let base_mid = prefix..base.len() - suffix;
    let target_mid = prefix..target.len() - suffix;
    let mut chunks = Vec::with_capacity(3);
    if base_mid.start > 0 {
        chunks.push(InlineChunk {
            kind: ChangeKind::Equal,
            base: 0..base_mid.start,
            target: 0..target_mid.start,
        });
    }
    if !base_mid.is_empty() || !target_mid.is_empty() {
        let kind = if base_mid.is_empty() {
            ChangeKind::Insert
        } else if target_mid.is_empty() {
            ChangeKind::Delete
        } else {
            ChangeKind::Replace
        };
        chunks.push(InlineChunk {
            kind,
            base: base_mid,
            target: target_mid,
        });
    }
    if suffix > 0 {
        chunks.push(InlineChunk {
            kind: ChangeKind::Equal,
            base: base.len() - suffix..base.len(),
            target: target.len() - suffix..target.len(),
        });
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_lines_are_one_equal_chunk() {
        let chunks = diff_words("hello world", "hello world");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].kind, ChangeKind::Equal);
    }

    #[test]
    fn trims_common_prefix_and_suffix() {
        let chunks = diff_words("let x = 1;", "let y = 1;");
        assert!(chunks.iter().any(|c| c.kind == ChangeKind::Replace));
        assert_eq!(chunks.first().unwrap().base.start, 0);
        assert_eq!(chunks.last().unwrap().base.end, "let x = 1;".len());
    }
}

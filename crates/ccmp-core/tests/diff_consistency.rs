//! Property tests for the line diff.
//!
//! The diff must always be *applicable*: concatenating its chunks reproduces
//! both inputs, ranges are contiguous, and the reported insert/delete counts
//! agree with the chunks. Myers uses a pruning heuristic and is therefore not
//! required to be minimal; it is checked for validity and against the LCS lower
//! bound. Histogram (the default) is only required to be a valid diff.

use ccmp_core::{Algorithm, ChangeKind, Chunk, DiffSide, diff_pair};
use proptest::prelude::*;

fn random_text(lines: &[String], trailing_newline: bool) -> String {
    let mut text = lines.join("\n");
    if trailing_newline && !text.is_empty() {
        text.push('\n');
    }
    text
}

fn is_add(kind: ChangeKind) -> bool {
    matches!(
        kind,
        ChangeKind::Insert | ChangeKind::Replace | ChangeKind::Conflict
    )
}

fn is_remove(kind: ChangeKind) -> bool {
    matches!(
        kind,
        ChangeKind::Delete | ChangeKind::Replace | ChangeKind::Conflict
    )
}

fn apply_chunks(side: &DiffSide, chunks: &[Chunk], target: &DiffSide) -> Vec<String> {
    let mut out = Vec::new();
    let mut base_pos = 0u32;
    let mut target_pos = 0u32;
    for chunk in chunks {
        assert_eq!(chunk.base.start, base_pos, "base ranges must be contiguous");
        assert_eq!(
            chunk.target.start, target_pos,
            "target ranges must be contiguous"
        );
        match chunk.kind {
            ChangeKind::Equal => {
                for index in chunk.base.clone() {
                    out.push(side.line(index).expect("line in range").to_string());
                }
            }
            ChangeKind::Delete => {}
            ChangeKind::Insert | ChangeKind::Replace | ChangeKind::Conflict => {
                for index in chunk.target.clone() {
                    out.push(target.line(index).expect("line in range").to_string());
                }
            }
        }
        base_pos = chunk.base.end;
        target_pos = chunk.target.end;
    }
    assert_eq!(base_pos, side.line_count());
    assert_eq!(target_pos, target.line_count());
    out
}

fn lcs_len(a: &[String], b: &[String]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    for left in a {
        let mut cur = vec![0usize; b.len() + 1];
        for (j, right) in b.iter().enumerate() {
            cur[j + 1] = if left == right {
                prev[j] + 1
            } else {
                prev[j + 1].max(cur[j])
            };
        }
        prev = cur;
    }
    prev[b.len()]
}

fn sides_from(lines: &[String]) -> (DiffSide, Vec<String>) {
    let side = DiffSide::new(lines.join("\n"));
    let lines: Vec<String> = side.lines().map(str::to_owned).collect();
    (side, lines)
}

proptest! {
    #[test]
    fn diff_round_trips(
        left in prop::collection::vec("[a-z]{1,6}", 0..40),
        right in prop::collection::vec("[a-z]{1,6}", 0..40),
        trailing in any::<bool>(),
    ) {
        let left_text = random_text(&left, trailing);
        let right_text = random_text(&right, trailing);
        let base = DiffSide::new(left_text);
        let target = DiffSide::new(right_text);
        let diff = diff_pair(&base, &target, Algorithm::Histogram);

        let rebuilt = apply_chunks(&base, &diff.chunks, &target);
        let expected: Vec<String> = target.lines().map(str::to_owned).collect();
        prop_assert_eq!(rebuilt, expected);

        let added: u32 = diff
            .chunks
            .iter()
            .filter(|c| is_add(c.kind))
            .map(|c| c.target_len())
            .sum();
        let removed: u32 = diff
            .chunks
            .iter()
            .filter(|c| is_remove(c.kind))
            .map(|c| c.base_len())
            .sum();
        prop_assert_eq!(added, diff.added);
        prop_assert_eq!(removed, diff.removed);
    }

    #[test]
    fn myers_is_valid_diff(
        left in prop::collection::vec("[a-z]{1,4}", 0..24),
        right in prop::collection::vec("[a-z]{1,4}", 0..24),
    ) {
        let (base, base_lines) = sides_from(&left);
        let (target, target_lines) = sides_from(&right);
        let diff = diff_pair(&base, &target, Algorithm::Myers);
        let rebuilt = apply_chunks(&base, &diff.chunks, &target);
        prop_assert_eq!(rebuilt, target_lines.clone());

        let added: u32 = diff
            .chunks
            .iter()
            .filter(|c| is_add(c.kind))
            .map(|c| c.target_len())
            .sum();
        let removed: u32 = diff
            .chunks
            .iter()
            .filter(|c| is_remove(c.kind))
            .map(|c| c.base_len())
            .sum();
        prop_assert_eq!(added, diff.added);
        prop_assert_eq!(removed, diff.removed);

        let edit_distance =
            base_lines.len() + target_lines.len() - 2 * lcs_len(&base_lines, &target_lines);
        prop_assert!((diff.added + diff.removed) as usize >= edit_distance);
        prop_assert!(
            (diff.added + diff.removed) as usize <= base_lines.len() + target_lines.len()
        );
    }
}

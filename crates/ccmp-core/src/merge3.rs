//! True three-way merge against a common base.
//!
//! This is the headless engine (`ccmp merge`), distinct from the GUI's
//! merged-middle-pane model in [`crate::merge`]. It computes base-to-local and
//! base-to-remote diffs, applies non-overlapping edits, and emits conflict
//! markers (or resolves in favour of one side) where both sides changed the
//! same base region differently.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::{Algorithm, Diff, DiffSide};

/// Conflict-marker style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeStyle {
    /// `<<<<<<<` / `=======` / `>>>>>>>`.
    #[default]
    Merge,
    /// Adds the original base section (`||||||| BASE`).
    Diff3,
    /// Like merge, but trims common leading/trailing lines out of conflicts.
    Zdiff3,
}

/// How to resolve conflicting regions automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Favor {
    #[default]
    None,
    Local,
    Remote,
}

/// Result of a three-way merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeOutput {
    pub text: String,
    pub conflicts: usize,
    pub local_regions: usize,
    pub remote_regions: usize,
}

#[derive(Debug, Clone)]
struct Change {
    base: Range<u32>,
    other: Range<u32>,
    local: bool,
}

#[derive(Debug, Clone)]
struct Group {
    base: Range<u32>,
    local: bool,
    remote: bool,
    local_delta: i64,
    remote_delta: i64,
}

fn collect(diff: &Diff, local: bool) -> Vec<Change> {
    diff.changes()
        .map(|chunk| Change {
            base: chunk.base.clone(),
            other: chunk.target.clone(),
            local,
        })
        .collect()
}

fn touches(a: &Range<u32>, b: &Range<u32>) -> bool {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => a.start == b.start,
        (true, false) => b.start < a.start && a.start < b.end,
        (false, true) => a.start < b.start && b.start < a.end,
        (false, false) => a.start < b.end && b.start < a.end,
    }
}

fn lines_of(side: &DiffSide, start: u32, len: u32) -> Vec<String> {
    side.lines()
        .skip(start as usize)
        .take(len as usize)
        .map(str::to_owned)
        .collect()
}

fn emit_conflict(
    out: &mut Vec<String>,
    style: MergeStyle,
    local: Vec<String>,
    base: Vec<String>,
    remote: Vec<String>,
    favor: Favor,
) -> bool {
    if local == remote {
        out.extend(local);
        return false;
    }
    match favor {
        Favor::Local => {
            out.extend(local);
            return false;
        }
        Favor::Remote => {
            out.extend(remote);
            return false;
        }
        Favor::None => {}
    }

    let (prefix, suffix) = if style == MergeStyle::Zdiff3 {
        let max = local.len().min(remote.len());
        let mut prefix = 0;
        while prefix < max && local[prefix] == remote[prefix] {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < max - prefix
            && local[local.len() - 1 - suffix] == remote[remote.len() - 1 - suffix]
        {
            suffix += 1;
        }
        (prefix, suffix)
    } else {
        (0, 0)
    };

    out.extend(local[..prefix].iter().cloned());
    out.push("<<<<<<< LOCAL".to_owned());
    out.extend(local[prefix..local.len() - suffix].iter().cloned());
    if style == MergeStyle::Diff3 {
        out.push("||||||| BASE".to_owned());
        out.extend(base);
    }
    out.push("=======".to_owned());
    out.extend(remote[prefix..remote.len() - suffix].iter().cloned());
    out.push(">>>>>>> REMOTE".to_owned());
    out.extend(local[local.len() - suffix..].iter().cloned());
    true
}

/// Merge `local` and `remote` against `base`.
pub fn merge3(
    base: &str,
    local: &str,
    remote: &str,
    style: MergeStyle,
    favor: Favor,
) -> MergeOutput {
    let base_side = DiffSide::new(base.to_owned());
    let local_side = DiffSide::new(local.to_owned());
    let remote_side = DiffSide::new(remote.to_owned());
    let local_diff = crate::diff_pair(&base_side, &local_side, Algorithm::Histogram);
    let remote_diff = crate::diff_pair(&base_side, &remote_side, Algorithm::Histogram);

    let mut changes = collect(&local_diff, true);
    changes.extend(collect(&remote_diff, false));
    changes.sort_by_key(|change| (change.base.start, change.base.end));

    let mut groups: Vec<Group> = Vec::new();
    for change in changes {
        let delta = change.other.len() as i64 - change.base.len() as i64;
        let merge_into = groups
            .last()
            .is_some_and(|group| touches(&group.base, &change.base));
        match groups.last_mut() {
            Some(group) if merge_into => {
                group.base.start = group.base.start.min(change.base.start);
                group.base.end = group.base.end.max(change.base.end);
                if change.local {
                    group.local = true;
                    group.local_delta += delta;
                } else {
                    group.remote = true;
                    group.remote_delta += delta;
                }
            }
            _ => groups.push(Group {
                base: change.base.clone(),
                local: change.local,
                remote: !change.local,
                local_delta: if change.local { delta } else { 0 },
                remote_delta: if change.local { 0 } else { delta },
            }),
        }
    }

    let mut out: Vec<String> = Vec::new();
    let mut conflicts = 0usize;
    let mut local_regions = 0usize;
    let mut remote_regions = 0usize;
    let mut base_pos = 0u32;
    let mut local_pos = 0u32;
    let mut remote_pos = 0u32;

    for group in groups {
        if base_pos < group.base.start {
            let len = group.base.start - base_pos;
            out.extend(lines_of(&base_side, base_pos, len));
            local_pos += len;
            remote_pos += len;
        }
        let base_len = group.base.end - group.base.start;
        let local_len = (base_len as i64 + group.local_delta).max(0) as u32;
        let remote_len = (base_len as i64 + group.remote_delta).max(0) as u32;

        if group.local && group.remote {
            local_regions += 1;
            remote_regions += 1;
            let local_lines = lines_of(&local_side, local_pos, local_len);
            let base_lines = lines_of(&base_side, group.base.start, base_len);
            let remote_lines = lines_of(&remote_side, remote_pos, remote_len);
            if emit_conflict(
                &mut out,
                style,
                local_lines,
                base_lines,
                remote_lines,
                favor,
            ) {
                conflicts += 1;
            }
        } else if group.local {
            local_regions += 1;
            out.extend(lines_of(&local_side, local_pos, local_len));
        } else {
            remote_regions += 1;
            out.extend(lines_of(&remote_side, remote_pos, remote_len));
        }

        base_pos = group.base.end;
        local_pos += local_len;
        remote_pos += remote_len;
    }

    if base_pos < base_side.line_count() {
        out.extend(lines_of(
            &base_side,
            base_pos,
            base_side.line_count() - base_pos,
        ));
    }

    MergeOutput {
        text: out.join("\n"),
        conflicts,
        local_regions,
        remote_regions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merge(base: &str, local: &str, remote: &str) -> MergeOutput {
        merge3(base, local, remote, MergeStyle::Merge, Favor::None)
    }

    #[test]
    fn non_overlapping_edits_apply_both() {
        let result = merge("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n");
        assert_eq!(result.text, "A\nb\nC\n");
        assert_eq!(result.conflicts, 0);
        assert_eq!(result.local_regions, 1);
        assert_eq!(result.remote_regions, 1);
    }

    #[test]
    fn identical_edit_on_both_sides_is_not_a_conflict() {
        let result = merge("a\nb\nc\n", "a\nX\nc\n", "a\nX\nc\n");
        assert_eq!(result.text, "a\nX\nc\n");
        assert_eq!(result.conflicts, 0);
    }

    #[test]
    fn different_edits_conflict() {
        let result = merge("a\nb\nc\n", "a\nL\nc\n", "a\nR\nc\n");
        assert_eq!(result.conflicts, 1);
        assert!(result.text.contains("<<<<<<< LOCAL"));
        assert!(result.text.contains(">>>>>>> REMOTE"));
        assert!(result.text.contains("L"));
        assert!(result.text.contains("R"));
    }

    #[test]
    fn favor_local_resolves_conflicts() {
        let result = merge3(
            "a\nb\nc\n",
            "a\nL\nc\n",
            "a\nR\nc\n",
            MergeStyle::Merge,
            Favor::Local,
        );
        assert_eq!(result.text, "a\nL\nc\n");
        assert_eq!(result.conflicts, 0);
    }

    #[test]
    fn diff3_includes_base_section() {
        let result = merge3(
            "a\nb\nc\n",
            "a\nL\nc\n",
            "a\nR\nc\n",
            MergeStyle::Diff3,
            Favor::None,
        );
        assert!(result.text.contains("||||||| BASE"));
        assert!(result.text.contains("\nb\n"));
    }

    #[test]
    fn insertions_at_different_points_do_not_conflict() {
        let result = merge("a\nb\n", "a\nX\nb\n", "a\nb\nY\n");
        assert_eq!(result.text, "a\nX\nb\nY\n");
        assert_eq!(result.conflicts, 0);
    }

    #[test]
    fn delete_versus_edit_conflicts() {
        let result = merge("a\nb\nc\n", "a\nc\n", "a\nB\nc\n");
        assert_eq!(result.conflicts, 1);
    }

    #[test]
    fn preserves_missing_final_newline() {
        let result = merge("a\nb", "a\nB", "a\nb");
        assert_eq!(result.text, "a\nB");
        assert_eq!(result.conflicts, 0);
    }
}

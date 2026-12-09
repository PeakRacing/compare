use std::ops::Range;

use ropey::Rope;

use crate::Utf8Edit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyDirection {
    LeftToRight,
    RightToLeft,
}

/// Splice logical lines, including the editor's final empty line. Separators
/// outside the changed block retain their meaning even at a non-terminated EOF.
pub(crate) fn line_block_edit(
    source: &Rope,
    source_lines: Range<usize>,
    target: &Rope,
    target_lines: Range<usize>,
) -> Result<Option<Utf8Edit>, String> {
    if source_lines == (0..source.len_lines()) && target_lines == (0..target.len_lines()) {
        return Ok((source != target).then(|| Utf8Edit {
            from: 0,
            to: target.len_bytes(),
            insert: source.to_string(),
        }));
    }
    let edit = line_block_replacement(source, source_lines, target, target_lines)?;
    Ok((target.byte_slice(edit.from..edit.to) != edit.insert.as_str()).then_some(edit))
}

/// Return the splice even when the normalized text is identical. Strict
/// comparison also needs the separators covered by such a splice.
pub(crate) fn line_block_replacement(
    source: &Rope,
    source_lines: Range<usize>,
    target: &Rope,
    target_lines: Range<usize>,
) -> Result<Utf8Edit, String> {
    for (rope, lines) in [(source, &source_lines), (target, &target_lines)] {
        if lines.start > lines.end || lines.end > rope.len_lines() {
            return Err("change block is outside the current document".into());
        }
    }
    let byte = |rope: &Rope, line: usize| {
        if line == rope.len_lines() {
            rope.len_bytes()
        } else {
            rope.line_to_byte(line)
        }
    };
    let mut from = byte(target, target_lines.start);
    let to = byte(target, target_lines.end);
    let mut insert = String::new();
    if !source_lines.is_empty() {
        let start = byte(source, source_lines.start);
        let end =
            byte(source, source_lines.end) - usize::from(source_lines.end < source.len_lines());
        if target_lines.start == target.len_lines() {
            insert.push('\n');
        }
        for part in source.byte_slice(start..end).chunks() {
            insert.push_str(part);
        }
        if target_lines.end < target.len_lines() {
            insert.push('\n');
        }
    } else if !target_lines.is_empty()
        && target_lines.end == target.len_lines()
        && target_lines.start > 0
    {
        from -= 1;
    }
    Ok(Utf8Edit { from, to, insert })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_edits_match_line_splicing_for_eof_and_unicode() {
        let samples = ["", "a", "a\n", "\n", "甲🧪\n乙", "one\n\nthree\n"];
        for source in samples {
            for target in samples {
                let s = Rope::from_str(source);
                let t = Rope::from_str(target);
                let sl: Vec<_> = source.split('\n').collect();
                let tl: Vec<_> = target.split('\n').collect();
                for a in 0..=sl.len() {
                    for b in a..=sl.len() {
                        for c in 0..=tl.len() {
                            for d in c..=tl.len() {
                                let expected = [&tl[..c], &sl[a..b], &tl[d..]].concat().join("\n");
                                let actual =
                                    line_block_edit(&s, a..b, &t, c..d).unwrap().map_or_else(
                                        || target.to_owned(),
                                        |edit| {
                                            format!(
                                                "{}{}{}",
                                                &target[..edit.from],
                                                edit.insert,
                                                &target[edit.to..]
                                            )
                                        },
                                    );
                                assert_eq!(
                                    actual, expected,
                                    "{source:?} {a}..{b} -> {target:?} {c}..{d}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

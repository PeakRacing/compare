use std::ops::Range;

use ccmp_service::Utf8Edit;
use editor_rope::extra::esoterica::ropes_are_instances;
use gpui_kit::component::input::{InputEdit, InputEditsEvent, Rope};

pub fn same_snapshot(before: &Rope, after: &Rope) -> bool {
    ropes_are_instances(before, after)
}

/// Recover the committed part of a composition when the editor didn't emit an
/// event. Compare borrowed text and allocate just the changed span.
pub fn snapshot_edit(before: &Rope, after: &Rope) -> Option<Utf8Edit> {
    let (from, to, end) = changed_span(before, after);
    (from != to || from != end).then(|| Utf8Edit {
        from,
        to,
        insert: after.slice(from..end).to_string(),
    })
}

/// GPUI's snapshots are in event order. Use the snapshot attached to each
/// edit, since the editor may already have processed the next input event.
pub fn edits(
    previous: &Rope,
    event: &InputEditsEvent,
    late_ime_base: Option<usize>,
) -> Result<Vec<Utf8Edit>, String> {
    convert(previous, event.edits(), late_ime_base)
}

fn convert(
    previous: &Rope,
    events: &[(InputEdit, Rope)],
    late_ime_base: Option<usize>,
) -> Result<Vec<Utf8Edit>, String> {
    let mut before = previous;
    let mut edits = Vec::with_capacity(events.len());
    for (index, (edit, after)) in events.iter().enumerate() {
        let (from, to, end) = (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
        // The first event after an unmark can still refer to the original
        // preedit buffer. Its after-snapshot is current, so take the delta
        // from what we've already committed, without replaying the preedit.
        if from == 0
            && end == after.len()
            && (to == before.len() || (index == 0 && late_ime_base == Some(to)))
        {
            edits.extend(snapshot_edit(before, after));
        } else if from > to
            || from > end
            || to > before.len()
            || end > after.len()
            || before.len() - to != after.len() - end
        {
            return Err(tr!(
                "编辑增量与当前文档不匹配。",
                "The edit does not match the current document."
            )
            .into());
        } else if from != to || from != end {
            let insert = after.try_slice(from..end).map_err(|e| e.to_string())?;
            edits.push(Utf8Edit {
                from,
                to,
                insert: insert.to_string(),
            });
        }
        before = after;
    }
    Ok(edits)
}

fn changed_span(before: &Rope, after: &Rope) -> (usize, usize, usize) {
    if same_snapshot(before, after) {
        return (before.len(), before.len(), before.len());
    }
    common_span(before, after.len(), after.chunks(), || {
        after.chunks_at(after.len()).0.reversed()
    })
}

pub fn reload_span(before: &Rope, after: &str) -> (usize, usize, usize) {
    common_span(before, after.len(), std::iter::once(after), || {
        std::iter::once(after)
    })
}

pub(super) fn reload_selection(
    selection: Range<usize>,
    (start, old_end, new_end): (usize, usize, usize),
) -> Range<usize> {
    let map = |offset: usize, after_insertion: bool| {
        if offset < start || offset == start && !after_insertion {
            offset
        } else if offset >= old_end {
            new_end + (offset - old_end)
        } else {
            start
        }
    };
    map(selection.start, !selection.is_empty())..map(selection.end, false)
}

fn common_span<'a, R: Iterator<Item = &'a str>>(
    before: &Rope,
    after_len: usize,
    after_chunks: impl Iterator<Item = &'a str>,
    after_reversed: impl FnOnce() -> R,
) -> (usize, usize, usize) {
    let old_len = before.len();
    let limit = old_len.min(after_len);
    let mut prefix = matching_edge::<false>(before.chunks(), after_chunks, limit);
    // Equal bytes can stop inside a scalar. Keep the changed span on
    // character boundaries in both documents.
    while before.get_byte(prefix).is_some_and(is_continuation) {
        prefix -= 1;
    }
    if prefix == limit {
        return (prefix, old_len, after_len);
    }
    let mut suffix = matching_edge::<true>(
        before.chunks_at(old_len).0.reversed(),
        after_reversed(),
        limit - prefix,
    );
    while suffix > 0 && is_continuation(before.byte(old_len - suffix)) {
        suffix -= 1;
    }
    (prefix, old_len - suffix, after_len - suffix)
}

fn is_continuation(byte: u8) -> bool {
    byte & 0b1100_0000 == 0b1000_0000
}

fn matching_edge<'a, 'b, const REVERSE: bool>(
    mut before_chunks: impl Iterator<Item = &'a str>,
    mut after_chunks: impl Iterator<Item = &'b str>,
    limit: usize,
) -> usize {
    let mut before: &[u8] = &[];
    let mut after: &[u8] = &[];
    let mut matched = 0;
    while matched < limit {
        if before.is_empty() {
            let Some(chunk) = before_chunks.next() else {
                break;
            };
            before = chunk.as_bytes();
        }
        if after.is_empty() {
            let Some(chunk) = after_chunks.next() else {
                break;
            };
            after = chunk.as_bytes();
        }
        // Rebalancing can move the chunk boundaries on just one side.
        let count = before.len().min(after.len()).min(limit - matched);
        let (left, right);
        if REVERSE {
            (before, left) = before.split_at(before.len() - count);
            (after, right) = after.split_at(after.len() - count);
        } else {
            (left, before) = before.split_at(count);
            (right, after) = after.split_at(count);
        }
        if !std::ptr::eq(left, right) && left != right {
            let left = left.iter();
            let right = right.iter();
            matched += if REVERSE {
                left.rev()
                    .zip(right.rev())
                    .take_while(|(a, b)| a == b)
                    .count()
            } else {
                left.zip(right).take_while(|(a, b)| a == b).count()
            };
            break;
        }
        matched += count;
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::input::RopeExt;

    #[test]
    fn reload_selection_keeps_unchanged_bytes_at_insertion_boundaries() {
        let before = Rope::from("甲🧪尾");
        let span = reload_span(&before, "甲新🧪尾");
        assert_eq!(reload_selection(0..3, span), 0..3);
        assert_eq!(reload_selection(3..3, span), 3..3);
        assert_eq!(reload_selection(3..7, span), 6..10);
        assert_eq!(reload_selection(7..10, span), 10..13);
        let span = reload_span(&before, "甲尾");
        assert_eq!(reload_selection(3..7, span), 3..3);
        assert_eq!(reload_selection(7..10, span), 3..6);
    }

    #[test]
    fn whole_buffer_ime_event_keeps_unicode_boundaries_and_unchanged_lines() {
        let before = Rope::from("same\n甲🧪乙\nlast");
        let after = Rope::from("same\n甲中文乙\nlast");
        let (from, old_end, new_end) = changed_span(&before, &after);
        assert_eq!(
            reload_span(&before, "same\n甲中文乙\nlast"),
            (from, old_end, new_end)
        );
        assert_eq!(before.slice(from..old_end).to_string(), "🧪");
        assert_eq!(after.slice(from..new_end).to_string(), "中文");
        assert_eq!(
            changed_span(&before, &before),
            (before.len(), before.len(), before.len())
        );
    }

    #[test]
    fn chunked_spans_match_scalar_edges_after_unicode_edits() {
        fn scalar_span(before: &str, after: &str) -> (usize, usize, usize) {
            let prefix: usize = before
                .chars()
                .zip(after.chars())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum();
            let suffix: usize = before[prefix..]
                .chars()
                .rev()
                .zip(after[prefix..].chars().rev())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum();
            (prefix, before.len() - suffix, after.len() - suffix)
        }

        let line = "甲🧪é\nβ\r\n末\r";
        let text = format!("\u{feff}{}尾", line.repeat(400));
        for before in ["", line, text.as_str()] {
            let original = Rope::from(before);
            for (from, c) in before
                .char_indices()
                .step_by(19)
                .chain([(before.len(), '\0')])
            {
                let to = (from + c.len_utf8()).min(before.len());
                // The emoji share leading bytes; é and ũ share a trailing byte.
                for insert in ["", "🧫", "ũ", "中文\n"] {
                    let mut after = before.to_owned();
                    after.replace_range(from..to, insert);
                    let mut edited = original.clone();
                    edited.remove(from..to);
                    edited.insert(from, insert);
                    let expected = scalar_span(before, &after);
                    assert_eq!(changed_span(&original, &edited), expected);
                    assert_eq!(
                        changed_span(&original, &Rope::from(after.as_str())),
                        expected
                    );
                    assert_eq!(reload_span(&original, &after), expected);
                }
            }
        }
    }

    #[test]
    fn editor_snapshots_are_converted_in_event_order() {
        let before = Rope::from("A🧪B\n末尾");
        let middle = Rope::from("A中B\n末尾");
        let after = Rope::from("A中B\n");
        let edit = |old: &Rope, new: &Rope, start, end, new_end| InputEdit {
            start_byte: start,
            old_end_byte: end,
            new_end_byte: new_end,
            start_position: old.offset_to_point(start),
            old_end_position: old.offset_to_point(end),
            new_end_position: new.offset_to_point(new_end),
        };
        let first = edit(&before, &middle, 1, 5, 4);
        let second = edit(&middle, &after, 6, middle.len(), 6);
        assert_eq!(
            convert(&before, &[(first, middle), (second, after.clone())], None).unwrap(),
            [
                Utf8Edit {
                    from: 1,
                    to: 5,
                    insert: "中".into()
                },
                Utf8Edit {
                    from: 6,
                    to: 12,
                    insert: String::new()
                },
            ]
        );
        assert!(convert(&before, &[(second, after)], None).is_err());
    }
}

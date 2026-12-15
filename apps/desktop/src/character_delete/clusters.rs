use std::ops::Range;

use editor_rope::Rope;

mod extend_ranges;

use extend_ranges::EXTEND_RANGES;

const JOINER: char = '\u{200d}';

/// GPUI 1.0 deletes whole graphemes. Keep native grouping on the ASCII fast
/// path and supply explicit ranges where CodeMirror can split a grapheme.
pub(super) fn deletion(text: &Rope, at: usize, forward: bool) -> Option<Range<usize>> {
    // prev_boundary slices its chunk up to the caret. Looking two bytes
    // back can select the previous chunk when the caret is one byte in.
    let probe = if forward { at } else { at.saturating_sub(1) };
    let (chunk, start) = text.chunk(probe);
    let local = if forward {
        at - start
    } else {
        (at - start).saturating_sub(2)
    };
    if chunk
        .as_bytes()
        .get(local..local + 2)
        .is_some_and(|bytes| bytes.is_ascii())
    {
        return None;
    }
    // Retain native undo grouping when both algorithms agree. If a cluster
    // crosses a Rope chunk, prefer the explicit range computed across chunks.
    let mut cursor = unicode_segmentation::GraphemeCursor::new(at, text.len(), true);
    if forward {
        let (_, end) = next_boundary(text, at)?;
        (cursor.next_boundary(chunk, start) != Ok(Some(end))).then_some(at..end)
    } else {
        let scalar = text.chars_at(at).reversed().next()?;
        if scalar == '\n' {
            return None;
        }
        let native = cursor.prev_boundary(chunk, start);
        let mut start = preceding_boundary(text, at, scalar, false);
        // CodeMirror Backspace omits combining marks from the cluster. If
        // it consumes a BMP variation selector, it also consumes its base.
        if text
            .slice(start..at)
            .chars()
            .any(|ch| matches!(ch, '\u{fe00}'..='\u{fe0f}'))
            && let Some(base) = text
                .chars_at(start)
                .reversed()
                .next()
                .filter(|&ch| ch != '\n')
        {
            start = preceding_boundary(text, start, base, false);
        }
        (native != Ok(Some(start))).then_some(start..at)
    }
}

pub(crate) fn cluster_boundary(text: &Rope, at: usize, forward: bool) -> Option<usize> {
    if forward {
        return next_boundary(text, at).map(|(_, end)| end);
    }
    let scalar = text.chars_at(at).reversed().next()?;
    if scalar == '\n' {
        Some(at - 1)
    } else {
        Some(preceding_boundary(text, at, scalar, true))
    }
}

fn next_boundary(text: &Rope, at: usize) -> Option<(usize, usize)> {
    let mut chars = text.chars_at(at);
    let mut previous = chars.next()?;
    let scalar_end = at + previous.len_utf8();
    if previous == '\n' {
        return Some((scalar_end, scalar_end));
    }
    let mut end = scalar_end;
    for next in chars {
        if next == '\n'
            || (next != JOINER
                && previous != JOINER
                && !extends(next)
                && !joins_regional(text, end, previous, next))
        {
            break;
        }
        end += next.len_utf8();
        previous = next;
    }
    Some((scalar_end, end))
}

fn preceding_boundary(text: &Rope, end: usize, mut right: char, include_extending: bool) -> usize {
    let mut start = end - right.len_utf8();
    for left in text.chars_at(start).reversed() {
        if left == '\n'
            || (left != JOINER
                && right != JOINER
                && !(include_extending && extends(right))
                && !joins_regional(text, start, left, right))
        {
            break;
        }
        start -= left.len_utf8();
        right = left;
    }
    start
}

fn extends(ch: char) -> bool {
    if ch < '\u{0300}' {
        return false;
    }
    let code = u32::from(ch);
    let range = EXTEND_RANGES.partition_point(|&(_, end)| end < code);
    EXTEND_RANGES
        .get(range)
        .is_some_and(|&(start, _)| start <= code)
}

fn joins_regional(text: &Rope, boundary: usize, left: char, right: char) -> bool {
    fn is_indicator(ch: char) -> bool {
        matches!(ch, '\u{1f1e6}'..='\u{1f1ff}')
    }

    // Regional indicators form pairs counted from the beginning of the run,
    // including when the caret is between the two halves of a flag.
    is_indicator(left)
        && is_indicator(right)
        && text
            .chars_at(boundary)
            .reversed()
            .take_while(|&ch| is_indicator(ch))
            .count()
            % 2
            == 1
}

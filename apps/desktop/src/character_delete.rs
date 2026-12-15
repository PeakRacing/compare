//! Text grouping for editor movement and deletion. Scan borrowed Rope chunks
//! from the caret and stop once the next group has been identified.

use std::ops::Range;

use editor_rope::RopeSlice;
use gpui_kit::component::input::{Rope, RopeExt};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};

use crate::display_workspace::fast_view_size;

mod clusters;
pub(super) use clusters::cluster_boundary;

pub(super) fn character(
    text: &Rope,
    at: usize,
    forward: bool,
    tab_width: usize,
) -> Option<Range<usize>> {
    if !forward && let Some(range) = indent_before(text, at, tab_width) {
        return Some(range);
    }
    clusters::deletion(text, at, forward)
}

fn indent_before(text: &Rope, at: usize, tab_width: usize) -> Option<Range<usize>> {
    let row = text.offset_to_point(at).row;
    let start = text.line_start_offset(row);
    // Short leading indentation is special. Backspace in text and on a
    // long line of whitespace still uses the editor's normal key action.
    if at == start || at - start >= 200 {
        return None;
    }
    let tab_width = tab_width.max(1);
    let mut column = 0;
    let mut trailing_spaces = 0;
    for byte in text.slice(start..at).bytes() {
        match byte {
            b' ' => {
                column += 1;
                trailing_spaces += 1;
            }
            b'\t' => {
                column += tab_width - column % tab_width;
                trailing_spaces = 0;
            }
            _ => return None,
        }
    }
    let unit = 2;
    let step = (column + unit - 1) % unit + 1;
    let bytes = if trailing_spaces == 0 {
        1 // Remove the preceding Tab as a single character.
    } else {
        step.min(trailing_spaces)
    };
    Some(at - bytes..at)
}

pub(super) fn group(
    text: &Rope,
    selection: Range<usize>,
    forward: bool,
    name: &str,
) -> Option<Range<usize>> {
    if !selection.is_empty() {
        return Some(selection);
    }
    let at = selection.start;
    let row = text.offset_to_point(at).row;
    let edge = if forward {
        text.line_end_offset(row)
    } else {
        text.line_start_offset(row)
    };
    if at == edge {
        // Joining lines is its own edit; never absorb indentation or a
        // word from the adjacent line.
        return if forward {
            (at < text.len()).then(|| at..at + 1)
        } else {
            at.checked_sub(1).map(|before| before..at)
        };
    }
    let (from, to) = (at.min(edge), at.max(edge));
    let extra = extra_word_chars(text, name, at, || false);
    let distance = group_bytes(
        text.slice(from..to),
        forward,
        extra,
        GroupUse::Delete,
        || false,
    )?;
    (distance != 0).then(|| {
        if forward {
            at..at + distance
        } else {
            at - distance..at
        }
    })
}

pub(super) fn movement_target(
    text: &Rope,
    at: usize,
    forward: bool,
    name: &str,
    stop: impl FnMut() -> bool,
) -> Option<usize> {
    if at == if forward { text.len() } else { 0 } {
        return Some(at);
    }
    let span = if forward { at..text.len() } else { 0..at };
    let stop = std::cell::RefCell::new(stop);
    let stopped = || (stop.borrow_mut())();
    let distance = group_bytes(
        text.slice(span),
        forward,
        extra_word_chars(text, name, at, stopped),
        GroupUse::Move,
        stopped,
    )?;
    if stopped() {
        return None;
    }
    Some(if forward {
        at + distance
    } else {
        at - distance
    })
}

fn extra_word_chars<'a>(
    text: &'a Rope,
    name: &'a str,
    at: usize,
    stop: impl Fn() -> bool + 'a,
) -> impl FnMut(char) -> bool + 'a {
    let mut rules = if fast_view_size(text.len(), text.lines_len()) {
        Some("")
    } else {
        let ext = name
            .rsplit_once('.')
            .map_or("", |(_, ext)| ext)
            .to_ascii_lowercase();
        (!crate::structure::word_context::is_mixed(&ext))
            .then(|| crate::structure::word_context::fixed_for_extension(&ext))
    };
    move |ch| {
        if let Some(extra) = rules {
            return extra.contains(ch);
        }
        // Ordinary letters, whitespace, and unrelated punctuation never need
        // a mixed-language parse. Resolve once for this caret when needed.
        if !matches!(ch, '-' | '$') {
            return false;
        }
        rules
            .get_or_insert_with(|| {
                crate::structure::word_context::at(text, name, at, &stop).unwrap_or("")
            })
            .contains(ch)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Space,
    Word,
    Other,
}

fn category(chars: impl Iterator<Item = char>, extra: &mut impl FnMut(char) -> bool) -> Category {
    let mut space = true;
    for c in chars {
        if c.is_alphanumeric() || c == '_' || extra(c) {
            return Category::Word;
        }
        // ECMAScript whitespace includes the zero-width no-break space
        // and does not include NEL.
        space &= (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}';
    }
    if space {
        Category::Space
    } else {
        Category::Other
    }
}

/// Select the group adjacent to a hit-tested caret. A pathological line must
/// not turn a mouse gesture into a scan of the entire document.
pub(super) fn pointer_group(
    text: &Rope,
    at: usize,
    prefer_before: bool,
    name: &str,
) -> Range<usize> {
    const CONTEXT: usize = 4096;
    let row = text.offset_to_point(at).row;
    let line = text.line_start_offset(row)..text.line_end_offset(row);
    let at = at.clamp(line.start, line.end);
    let mut start = at.saturating_sub(CONTEXT).max(line.start);
    let mut end = at.saturating_add(CONTEXT).min(line.end);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let window = text.slice(start..end).to_string();
    let at_local = at - start;
    let prefer_before = at_local == window.len() || (at_local > 0 && prefer_before);
    let mut extra = extra_word_chars(text, name, at, || false);
    let Some((index, hit)) = window.grapheme_indices(true).find(|(index, grapheme)| {
        let next = *index + grapheme.len();
        if prefer_before {
            *index < at_local && at_local <= next
        } else {
            *index <= at_local && at_local < next
        }
    }) else {
        return at..at;
    };
    let kind = category(hit.chars(), &mut extra);
    let left: usize = window[..index]
        .graphemes(true)
        .rev()
        .take_while(|g| category(g.chars(), &mut extra) == kind)
        .map(str::len)
        .sum();
    let after = index + hit.len();
    let right: usize = window[after..]
        .graphemes(true)
        .take_while(|g| category(g.chars(), &mut extra) == kind)
        .map(str::len)
        .sum();
    start + index - left..start + after + right
}

enum GroupUse {
    Delete,
    Move,
}

fn group_bytes(
    text: RopeSlice<'_>,
    forward: bool,
    mut extra: impl FnMut(char) -> bool,
    purpose: GroupUse,
    mut stop: impl FnMut() -> bool,
) -> Option<usize> {
    let origin = if forward { 0 } else { text.len() };
    let mut cursor = GraphemeCursor::new(origin, text.len(), true);
    let (mut chunk, mut start) = text.chunk(origin);
    let mut at = origin;
    let mut current = None;
    loop {
        if stop() {
            return None;
        }
        let next = match if forward {
            cursor.next_boundary(chunk, start)
        } else {
            cursor.prev_boundary(chunk, start)
        } {
            Ok(Some(next)) => next,
            Ok(None) => break,
            Err(GraphemeIncomplete::NextChunk) if start + chunk.len() < text.len() => {
                (chunk, start) = text.chunk(start + chunk.len());
                continue;
            }
            Err(GraphemeIncomplete::PrevChunk) if start > 0 => {
                (chunk, start) = text.chunk(start - 1);
                continue;
            }
            Err(GraphemeIncomplete::PreContext(end)) if end > 0 => {
                let (context, offset) = text.chunk(end - 1);
                cursor.provide_context(&context[..end - offset], offset);
                continue;
            }
            Err(_) => return None,
        };
        let (from, to) = (at.min(next), at.max(next));
        let next_category = if start <= from && to <= start + chunk.len() {
            category(chunk[from - start..to - start].chars(), &mut extra)
        } else {
            // A combining mark or an emoji sequence can straddle chunks.
            category(text.slice(from..to).chars(), &mut extra)
        };
        if current.is_some_and(|kind| kind != next_category) {
            break;
        }
        let accept_as_group = match purpose {
            // Delete across a single leading ASCII space. A run of spaces
            // or a tab forms its own deletion group.
            GroupUse::Delete => at != origin || to - from != 1 || text.get_byte(from) != Some(b' '),
            // Movement skips all leading whitespace, including line
            // breaks, before crossing one group of words or punctuation.
            GroupUse::Move => next_category != Category::Space,
        };
        if accept_as_group {
            current = Some(next_category);
        }
        at = next;
    }
    Some(origin.abs_diff(at))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui_kit::TestAppContext;

    use super::*;
    use crate::{Side, workspace_tests::Harness};

    const BEFORE: &str = if cfg!(target_os = "macos") {
        "alt-backspace"
    } else {
        "ctrl-backspace"
    };
    const AFTER: &str = if cfg!(target_os = "macos") {
        "alt-delete"
    } else {
        "ctrl-delete"
    };
    const UNDO: &str = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    const REDO: &str = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-y"
    };

    #[test]
    fn group_ranges_follow_the_installed_codemirror_fixtures() {
        for (name, marked, forward, expected) in [
            ("script.R", "fit <- data.frame|", false, "fit <- |"),
            ("script.r", "fit <- |data.frame", true, "fit <- |"),
            ("Module.pm", "my $counter|", false, "my |"),
            ("run.pl", "my |$counter", true, "my |"),
            ("graph.jsonld", "$schema|", false, "|"),
            ("pane.vue", "<custom-panel|>", false, "<|>"),
            ("page.hbs", "<custom-panel|>", false, "<|>"),
            ("page.handlebars", "<custom-panel|>", false, "<|>"),
            ("sheet.gss", "border-top|", false, "border-|"),
            ("a.rs", "value::| tail", false, "value| tail"),
            ("a.rs", "value|:: tail", true, "value| tail"),
            ("a.rs", "value:: |tail", false, "value|tail"),
            ("a.rs", "value::  |tail", false, "value::|tail"),
            ("a.rs", "value|  ::tail", true, "value|::tail"),
            ("a.rs", "value| ::tail", true, "value|tail"),
            ("a.rs", "left  \n|   right", false, "left  |   right"),
            ("a.rs", "left|\n   right", true, "left|   right"),
            ("a.rs", "甲乙👩‍💻|::", false, "甲乙|::"),
            ("a.rs", "甲乙|👩‍💻::", true, "甲乙|"),
            ("a.rs", "e\u{0301}甲|尾", false, "|尾"),
            ("a.js", "const $value| = 3;", false, "const | = 3;"),
            ("a.ts", "let $name| = 3", false, "let | = 3"),
            ("a.css", "  font-size|: 1px", false, "  |: 1px"),
            ("a.txt", "  font-size|: 1px", false, "  font-|: 1px"),
            ("a.txt", "x|\t  tail", true, "x|tail"),
            ("a.txt", "甲|\u{3000}尾", true, "甲|尾"),
        ] {
            let at = marked.find('|').unwrap();
            let mut edited = marked.replace('|', "");
            let text = Rope::from(edited.as_str());
            let range = group(&text, at..at, forward, name).unwrap();
            edited.replace_range(range.clone(), "|");
            assert_eq!(edited, expected, "{name} {marked:?}");
        }
    }

    #[test]
    fn mixed_group_commands_follow_the_same_caret_after_a_language_change() {
        let source = "<custom-tag><script>let $value = 1</script></custom-tag>";
        let text = Rope::from(source);
        let start = source.find("$value").unwrap();
        for name in [
            "a.html",
            "a.htm",
            "a.HBS",
            "a.handlebars",
            "a.VUE",
            "a.php",
            "a.phtml",
            "a.j2",
            "a.jinja2",
            "a.liquid",
        ] {
            assert_eq!(
                movement_target(&text, start, true, name, || false),
                Some(start + 6),
                "{name}"
            );
            assert_eq!(
                pointer_group(&text, start + 2, false, name),
                start..start + 6,
                "{name}"
            );
            assert_eq!(
                group(&text, start + 6..start + 6, false, name),
                Some(start..start + 6),
                "{name}"
            );
            assert_eq!(pointer_group(&text, 4, false, name), 1..11, "{name}");
        }
        let mut edited = text.clone();
        edited.remove(13..19);
        edited.insert(13, "style ");
        assert_eq!(
            pointer_group(&edited, start + 2, false, "a.html"),
            start + 1..start + 6
        );
        assert_eq!(
            pointer_group(&text, start + 2, false, "a.html"),
            start..start + 6
        );
    }

    #[test]
    fn movement_double_click_and_deletion_share_language_word_boundaries() {
        for (name, word) in [
            ("analysis.R", "data.frame"),
            ("Module.pm", "$value"),
            ("graph.jsonld", "$schema"),
            ("page.handlebars", "custom-panel"),
        ] {
            let text = Rope::from(word);
            assert_eq!(
                movement_target(&text, 0, true, name, || false),
                Some(word.len())
            );
            assert_eq!(
                movement_target(&text, word.len(), false, name, || false),
                Some(0)
            );
            assert_eq!(pointer_group(&text, 2, false, name), 0..word.len());
            assert_eq!(group(&text, 0..0, true, name), Some(0..word.len()));
        }
        let large = Rope::from(format!("data.frame\n{}", "x".repeat(4 * 1024 * 1024)).as_str());
        assert_eq!(
            movement_target(&large, 0, true, "large.R", || false),
            Some(4)
        );
        assert_eq!(pointer_group(&large, 6, false, "large.R"), 5..10);
        assert_eq!(group(&large, 0..0, true, "large.R"), Some(0..4));
    }

    #[test]
    fn backspace_one_byte_into_a_new_rope_chunk_stays_in_bounds() {
        let text = Rope::from("a".repeat(8192).as_str());
        let first_end = text.chunk(0).0.len();
        assert!(first_end + 1 < text.len());
        assert_eq!(clusters::deletion(&text, first_end + 1, false), None);
    }

    #[test]
    fn a_group_crossing_rope_chunks_preserves_emoji_sequences() {
        let symbols = "👩‍💻🇨🇳".repeat(1200);
        let text = Rope::from(format!("甲{symbols}乙\n另起一行").as_str());
        let start = "甲".len();
        let end = start + symbols.len();
        assert!(text.slice(start..end).chunks().count() > 1);
        assert_eq!(group(&text, start..start, true, "a.rs"), Some(start..end));
        assert_eq!(group(&text, end..end, false, "a.rs"), Some(start..end));
    }

    fn select(
        h: &Harness,
        cx: &mut TestAppContext,
        side: Side,
        range: Range<usize>,
        reversed: bool,
    ) {
        h.update(cx, |view, window, cx| {
            view.pane(side).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(range, reversed, cx);
            });
        });
    }

    #[gpui_test_core::test]
    fn group_and_indent_keys_use_native_undo_and_keep_readonly_panes(cx: &mut TestAppContext) {
        let left = "value:: 𠮷👩‍💻\n";
        let right = " \t   文";
        let h = Harness::open_named(
            cx,
            ["left.rs", "right.txt"],
            [left.as_bytes(), right.as_bytes()],
        );
        let at = "value::".len();
        select(&h, cx, Side::Left, at..at, false);
        h.press(cx, BEFORE);
        h.assert_text(cx, Side::Left, "value 𠮷👩‍💻\n");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, left);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                at..at
            );
        });
        let range = left.find('𠮷').unwrap()..left.len() - 1;
        select(&h, cx, Side::Left, range.clone(), true);
        h.press(cx, AFTER);
        h.assert_text(cx, Side::Left, "value:: \n");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, left);
        h.update(cx, |view, window, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), range);
            assert!(editor.is_selection_reversed());
            view.toggle_lock(Side::Left, window, cx);
        });
        h.press(cx, BEFORE);
        h.assert_text(cx, Side::Left, left);

        select(&h, cx, Side::Right, 2..2, false);
        h.press(cx, "backspace");
        h.assert_text(cx, Side::Right, "    文");
        h.press(cx, "backspace");
        h.assert_text(cx, Side::Right, "   文");
        select(&h, cx, Side::Right, 2..2, false);
        h.press(cx, "shift-backspace");
        h.assert_text(cx, Side::Right, " 文");
        select(&h, cx, Side::Right, " 文".len().." 文".len(), false);
        h.press(cx, "backspace");
        h.assert_text(cx, Side::Right, " ");
    }

    #[gpui_test_core::test]
    fn joining_lines_does_not_consume_indent_and_undo_restores_the_original_separator(
        cx: &mut TestAppContext,
    ) {
        let source = "\u{feff}甲\r\n左::\r   右\n尾\r\n";
        let joined = "\u{feff}甲\r\n左::   右\n尾\r\n";
        let h = Harness::open_named(cx, ["left.rs", "right.txt"], [source.as_bytes(), b""]);
        let at = "甲\n左::\n".len();
        select(&h, cx, Side::Left, at..at, false);
        h.press(cx, BEFORE);
        h.assert_text(cx, Side::Left, "甲\n左::   右\n尾\n");
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read(&h.paths[0]).unwrap()
        };
        assert_eq!(save(cx), joined.as_bytes());
        h.press(cx, UNDO);
        assert_eq!(save(cx), source.as_bytes());
        h.press(cx, REDO);
        assert_eq!(save(cx), joined.as_bytes());
    }
}

//! CodeMirror-compatible single-caret line movement. The editor still moves
//! through ordinary and wrapped rows with its native glyph and column state.

use gpui_kit::{
    base::input::{
        BufferPoint, DisplayPoint, MoveEnd, MoveHome, SelectToEndOfLine, SelectToStartOfLine,
    },
    component::input::{EditorState, Rope, RopeExt},
    *,
};

use crate::{Workspace, geometry, page_motion::reveal_head, structure::Selection};

#[derive(Clone, Copy)]
pub(super) enum LineMotion {
    Home,
    ExtendHome,
    Up,
    Down,
}

#[derive(Clone, Copy, PartialEq, Eq, Action)]
#[action(namespace = ccmp_native, no_json)]
pub(super) enum LogicalLineMotion {
    Start,
    End,
    ExtendStart,
    ExtendEnd,
}

impl Workspace {
    pub(super) fn logical_line_motion(
        &mut self,
        motion: LogicalLineMotion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(side) = self.focused_editor(window, cx) else {
            cx.propagate();
            return;
        };
        let pane = self.pane(side);
        if geometry::composing(&pane.editor, window, cx) {
            return;
        }
        let editor = pane.editor.clone();
        let state = editor.read(cx);
        let others = pane.cursors.structure_others(state);
        if pane.cursors.may_have_more && others.is_none() {
            // Use GPUI's selection-aware movement if it owns secondary
            // carets that the public editor API does not expose.
            let fallback: &dyn Action = match motion {
                LogicalLineMotion::Start => &MoveHome,
                LogicalLineMotion::End => &MoveEnd,
                LogicalLineMotion::ExtendStart => &SelectToStartOfLine,
                LogicalLineMotion::ExtendEnd => &SelectToEndOfLine,
            };
            self.edit_action(fallback, window, cx);
            return;
        }
        let extend = matches!(
            motion,
            LogicalLineMotion::ExtendStart | LogicalLineMotion::ExtendEnd
        );
        let at_end = matches!(
            motion,
            LogicalLineMotion::End | LogicalLineMotion::ExtendEnd
        );
        let text = state.text();
        let destination = |selection: Selection| {
            let row = text.offset_to_point(selection.head).row;
            let head = if at_end {
                text.line_end_offset(row)
            } else {
                text.line_start_offset(row)
            };
            Selection {
                anchor: if extend { selection.anchor } else { head },
                head,
            }
        };
        let range = state.selected_range();
        let primary = destination(Selection {
            anchor: if state.is_selection_reversed() {
                range.end
            } else {
                range.start
            },
            head: state.cursor(),
        });
        let previous_scroll = state.scroll_offset();
        let mut others: Vec<_> = others
            .as_deref()
            .unwrap_or_default()
            .iter()
            .copied()
            .map(destination)
            .collect();
        let primary = crate::structure::coalesce(primary, &mut others);
        self.activate_pane(side, cx);
        self.reset_occurrences(Some(side));
        self.install_editor_selections(side, primary, Some(others.into()), cx);
        if extend {
            editor.update(cx, |state, cx| reveal_head(state, previous_scroll, cx));
        }
    }

    pub(super) fn capture_line_motion(
        &mut self,
        motion: LineMotion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.move_line_caret(motion, window, cx) {
            cx.stop_propagation();
        } else {
            cx.propagate();
        }
    }

    fn move_line_caret(
        &mut self,
        motion: LineMotion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        let pane = self.pane(side);
        if geometry::composing(&pane.editor, window, cx) {
            return true;
        }
        if pane.cursors.may_have_more || !pane.text_is_committed(cx) {
            return false;
        }

        let editor = pane.editor.clone();
        let state = editor.read(cx);
        let range = state.selected_range();
        let start = state.cursor();
        let extend = matches!(motion, LineMotion::ExtendHome);
        let destination = match motion {
            LineMotion::Home | LineMotion::ExtendHome => home(state, start, self.display.wrap),
            LineMotion::Up if !range.is_empty() => Some(range.start),
            LineMotion::Down if !range.is_empty() => Some(range.end),
            LineMotion::Up | LineMotion::Down => vertical_edge(
                state,
                start,
                matches!(motion, LineMotion::Down),
                self.display.wrap,
            ),
        };
        let Some(head) = destination else {
            return false;
        };
        let anchor = if !extend {
            head
        } else if state.is_selection_reversed() {
            range.end
        } else {
            range.start
        };
        if head == start && (extend || range.is_empty()) {
            return true;
        }
        self.activate_pane(side, cx);
        self.reset_occurrences(Some(side));
        editor.update(cx, |state, cx| {
            let mut scroll = state.scroll_offset();
            if extend
                && !self.display.wrap
                && let Some(caret) = state.range_to_bounds(&(head..head))
            {
                let text = state.text_bounds().unwrap_or_else(|| state.input_bounds());
                let margin = px(12.).min(text.size.width / 4.);
                let x = caret.left();
                if x < text.left() + margin {
                    scroll.x = (scroll.x + text.left() + margin - x).min(px(0.));
                } else if x > text.right() - margin {
                    scroll.x += text.right() - margin - x;
                }
            }
            state.set_selected_range_with_direction(
                anchor.min(head)..anchor.max(head),
                head < anchor,
                cx,
            );
            if extend {
                reveal_head(state, scroll, cx);
            }
        });
        true
    }
}

fn home(editor: &EditorState, head: usize, wrap: bool) -> Option<usize> {
    let text = editor.text();
    let point = text.offset_to_point(head);
    let start = text.line_start_offset(point.row);
    if wrap {
        let map = editor.display_map();
        let row = geometry::wrapped_caret_row(editor)?;
        let first = map
            .buffer_pos_to_display_pos(BufferPoint::new(point.row, 0))
            .row;
        if row != first {
            // On a continuation, let the native editor place the caret at
            // its start before applying the logical-line Home behavior.
            let boundary = map.display_pos_to_buffer_pos(DisplayPoint::new(row, 0));
            if boundary.line != point.row || boundary.col != point.column {
                return None;
            }
        }
    }
    let indent = indent_end(text, start, text.line_end_offset(point.row));
    Some(if head == indent { start } else { indent })
}

fn indent_end(text: &Rope, start: usize, end: usize) -> usize {
    // Match the installed CodeMirror command's 100 UTF-16 unit prefix and
    // ECMAScript whitespace. All the characters accepted here are in the BMP.
    start
        + text
            .slice(start..end)
            .chars()
            .take(100)
            .take_while(|c| {
                matches!(
                    c,
                    '\t' | '\u{000B}' | '\u{000C}' | ' ' | '\u{00A0}' | '\u{1680}' | '\u{2000}'
                        ..='\u{200A}'
                            | '\u{2028}'
                            | '\u{2029}'
                            | '\u{202F}'
                            | '\u{205F}'
                            | '\u{3000}'
                            | '\u{FEFF}'
                )
            })
            .map(char::len_utf8)
            .sum::<usize>()
}

fn vertical_edge(editor: &EditorState, head: usize, forward: bool, wrap: bool) -> Option<usize> {
    let text = editor.text();
    let point = text.offset_to_point(head);
    let (row, rows) = if wrap {
        (
            geometry::wrapped_caret_row(editor)?,
            editor.display_map().display_row_count(),
        )
    } else {
        if !editor.display_map().folded_ranges().is_empty() {
            return None;
        }
        (point.row, text.lines_len())
    };
    if !forward && row == 0 {
        Some(0)
    } else if forward && row + 1 == rows {
        Some(text.len())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::{Side, structure::Selection, workspace_tests::Harness};
    use gpui_kit::{TestAppContext, base::input::DisplayPoint, component::input::Rope};

    fn set(h: &Harness, cx: &mut TestAppContext, anchor: usize, head: usize) {
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(
                    anchor.min(head)..anchor.max(head),
                    head < anchor,
                    cx,
                );
            });
        });
    }

    fn position(h: &Harness, cx: &mut TestAppContext) -> [usize; 2] {
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            let range = editor.selected_range();
            let anchor = if editor.is_selection_reversed() {
                range.end
            } else {
                range.start
            };
            [anchor, editor.cursor()]
        })
    }

    #[gpui_test_core::test]
    fn macos_editor_aliases_move_select_and_delete_in_both_layouts(cx: &mut TestAppContext) {
        let text = "abcde\nvwxyz\nABCDE\n中🧪 two tail";
        let other = format!("added\n{text}");
        let emoji = text.find('🧪').unwrap();
        let after_emoji = emoji + '🧪'.len_utf8();
        let after_word = text.find("two").unwrap() + 3;
        let undo = if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        };

        for aligned in [false, true] {
            let h = Harness::open(cx, text.as_bytes(), other.as_bytes());
            h.update(cx, |view, window, cx| {
                crate::ui::bind_macos_editor_keys(cx);
                let mut display = view.display;
                display.align_changes = aligned;
                view.apply_display(display, window, cx);
            });

            set(&h, cx, emoji, emoji);
            for (keys, expected) in [
                ("ctrl-f", [after_emoji; 2]),
                ("ctrl-shift-b", [after_emoji, emoji]),
                ("ctrl-b", [emoji; 2]),
                ("ctrl-shift-f", [emoji, after_emoji]),
            ] {
                h.press(cx, keys);
                assert_eq!(position(&h, cx), expected, "{keys}, aligned={aligned}");
            }

            set(&h, cx, 2, 2);
            for (keys, expected) in [
                ("ctrl-n", [8; 2]),
                ("ctrl-shift-n", [8, 14]),
                ("ctrl-p", [8; 2]),
                ("ctrl-shift-p", [8, 2]),
                ("cmd-end", [text.len(); 2]),
                ("cmd-shift-home", [text.len(), 0]),
                ("cmd-home", [0; 2]),
                ("cmd-shift-end", [0, text.len()]),
                ("cmd-home ctrl-v", [text.len(); 2]),
            ] {
                h.press(cx, keys);
                assert_eq!(position(&h, cx), expected, "{keys}, aligned={aligned}");
            }

            for (key, at, edited) in [
                ("ctrl-d", emoji, text.replace('🧪', "")),
                ("ctrl-h", after_emoji, text.replace('🧪', "")),
                ("ctrl-alt-h", after_word, text.replace("two", "")),
            ] {
                set(&h, cx, at, at);
                h.press(cx, key);
                h.assert_text(cx, Side::Left, &edited);
                h.press(cx, undo);
                h.assert_text(cx, Side::Left, text);
            }

            h.update(cx, |view, window, cx| {
                view.toggle_lock(Side::Left, window, cx);
                view.find(false, window, cx);
            });
            let before = position(&h, cx);
            h.press(cx, "ctrl-f ctrl-e");
            assert_eq!(position(&h, cx), before, "search keeps its own keys");
            set(&h, cx, emoji, emoji);
            h.press(cx, "ctrl-d");
            h.assert_text(cx, Side::Left, text);
            h.assert_text(cx, Side::Right, &other);
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), text.as_bytes());
        }
    }

    #[gpui_test_core::test]
    fn linux_editor_redo_and_multiple_carets_use_the_codemirror_bindings(cx: &mut TestAppContext) {
        let text = "first\nsecond\nthird";
        let h = Harness::open(cx, text.as_bytes(), text.as_bytes());
        h.update(cx, |_, _, cx| crate::ui::bind_linux_editor_keys(cx));
        set(&h, cx, 7, 7);
        h.press(cx, "ctrl-alt-up ctrl-alt-down");
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "!", window, cx);
        });
        let edited = "f!irst\ns!econd\nt!hird";
        h.assert_text(cx, Side::Left, edited);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, text);
        h.press(cx, "ctrl-shift-z");
        h.assert_text(cx, Side::Left, edited);
        h.assert_text(cx, Side::Right, text);
    }

    #[gpui_test_core::test]
    fn line_keys_match_the_installed_codemirror_selections(cx: &mut TestAppContext) {
        let mut fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/codemirror-line-motion.json"
        ))
        .unwrap();
        let cases: Vec<(String, [usize; 2], [usize; 2])> =
            serde_json::from_value(fixture["cases"].take()).unwrap();
        let text = fixture["text"].as_str().unwrap();
        let h = Harness::open(cx, text.as_bytes(), text.as_bytes());
        let rope = Rope::from(text);
        let to_bytes = |units: usize| {
            let byte = rope.utf16_to_byte_idx(units);
            assert_eq!(rope.byte_to_utf16_idx(byte), units);
            byte
        };
        for (key, before, after) in cases {
            let [anchor, head] = before.map(to_bytes);
            set(&h, cx, anchor, head);
            h.press(cx, &key);
            assert_eq!(position(&h, cx), after.map(to_bytes), "{key} {before:?}");
        }
        h.update(cx, |view, window, cx| {
            assert!(!view.has_unsaved(cx));
            view.find(false, window, cx);
        });
        let before = position(&h, cx);
        h.press(cx, "home down shift-home");
        assert_eq!(
            position(&h, cx),
            before,
            "search field keys must not move document caret"
        );
        assert_eq!(std::fs::read(&h.paths[0]).unwrap(), text.as_bytes());
    }

    #[gpui_test_core::test]
    fn home_and_vertical_edges_follow_wrapped_rows_in_the_aligned_workbench(
        cx: &mut TestAppContext,
    ) {
        let text = format!("  \t{}\n末尾🧪", "wrapped 甲🧪 word ".repeat(60));
        let other = format!("added\n{text}");
        let h = Harness::open(cx, text.as_bytes(), other.as_bytes());
        h.update(cx, |view, window, cx| {
            crate::ui::bind_macos_editor_keys(cx);
            let mut display = view.display;
            display.wrap = true;
            display.align_changes = true;
            view.apply_display(display, window, cx);
        });
        h.resize(cx, 640., 600.);
        for _ in 0..4 {
            h.frame(cx);
        }
        let wrap_at = h.update(cx, |view, _, cx| {
            assert!(view.projected_rows(cx).is_some());
            let editor = view.pane(Side::Left).editor.read(cx);
            let point = editor
                .display_map()
                .display_pos_to_buffer_pos(DisplayPoint::new(1, 0));
            assert_eq!(point.line, 0);
            assert!(point.col > 3);
            point.col
        });
        let inside = wrap_at + text[wrap_at..].chars().next().unwrap().len_utf8();
        set(&h, cx, inside, inside);
        h.press(cx, "home");
        assert_eq!(position(&h, cx), [wrap_at; 2]);
        h.press(cx, "home");
        assert_eq!(position(&h, cx), [3; 2]);

        h.press(cx, "end"); // The same byte, at the end of the first visual row.
        assert_eq!(position(&h, cx), [wrap_at; 2]);
        h.press(cx, "up");
        assert_eq!(position(&h, cx), [0; 2]);

        set(&h, cx, inside, inside);
        h.press(cx, "shift-home");
        assert_eq!(position(&h, cx), [inside, wrap_at]);
        h.press(cx, "shift-home");
        assert_eq!(position(&h, cx), [inside, 3]);
        h.press(cx, "down");
        assert_eq!(position(&h, cx), [inside; 2]);
        let logical_end = text.find('\n').unwrap();
        h.press(cx, "ctrl-shift-e");
        assert_eq!(position(&h, cx), [inside, logical_end]);
        set(&h, cx, inside, inside);
        h.press(cx, "ctrl-e");
        assert_eq!(position(&h, cx), [logical_end; 2]);
        h.press(cx, "ctrl-a");
        assert_eq!(position(&h, cx), [0; 2]);
        h.update(cx, |view, _, cx| {
            assert!(!view.has_unsaved(cx));
            assert!(view.projected_rows(cx).is_some());
            let second = logical_end + 1 + '末'.len_utf8();
            assert!(view.install_editor_selections(
                Side::Left,
                Selection::forward(inside..inside),
                Some(vec![Selection::forward(second..second)].into()),
                cx,
            ));
        });
        h.press(cx, "ctrl-shift-e");
        assert_eq!(position(&h, cx), [inside, logical_end]);
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Left);
            let other_ranges = pane.cursors.structure_others(pane.editor.read(cx)).unwrap();
            assert_eq!(
                other_ranges.as_ref(),
                &[Selection::forward(
                    logical_end + 1 + '末'.len_utf8()..text.len()
                )],
            );
        });
        assert_eq!(std::fs::read(&h.paths[0]).unwrap(), text.as_bytes());
        assert_eq!(std::fs::read(&h.paths[1]).unwrap(), other.as_bytes());
    }
}

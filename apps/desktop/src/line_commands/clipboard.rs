use std::time::{Duration, Instant};

use super::*;
use crate::structure::LinkDestination;
use ccmp_service::text_tools::text_digest;
use gpui_kit::component::input::EditorState;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ClipboardCommand {
    Copy,
    Cut,
    Paste,
}

// CodeMirror remembers the last empty-selection copy across editor views.
// A digest avoids retaining a second copy of a long line after its tab closes.
struct LastCopiedLine(Option<(usize, [u8; 32])>);
impl Global for LastCopiedLine {}

fn copied_text(item: Option<ClipboardItem>, (len, digest): (usize, [u8; 32])) -> Option<String> {
    let mut entries = item?.into_entries();
    let (Some(ClipboardEntry::String(value)), None) = (entries.next(), entries.next()) else {
        return None;
    };
    let text = value.into_text();
    (text.len() == len && text_digest([text.as_str()]) == digest).then_some(text)
}

impl Workspace {
    pub(crate) fn capture_clipboard(
        &mut self,
        command: ClipboardCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor_clipboard(command, window, cx) {
            cx.stop_propagation();
        } else {
            cx.propagate();
        }
    }

    pub(crate) fn paste_markdown_link(
        &mut self,
        side: Side,
        editor: &Entity<EditorState>,
        destination: LinkDestination<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = self.pane(side);
        if pane.editor != *editor
            || pane.readonly()
            || pane.cursors.may_have_more
            || !editor.read(cx).presentation().is_editable()
            || editor.read(cx).selected_range().is_empty()
        {
            return false;
        }
        let Some(target) = self.line_target(side, window, cx) else {
            return false;
        };
        let pane = self.pane(side);
        if !pane.text_is_committed(cx) {
            return false;
        }
        let text = &pane.committed;
        let range = &target.selection;
        let deadline = Instant::now() + Duration::from_millis(5);
        let Some(insert) = destination.wrap(text, range, deadline) else {
            return false;
        };
        let edit = Utf8Edit {
            from: range.start,
            to: range.end,
            insert,
        };
        let plan = LineEdit {
            edit,
            selection: range.start + 1..range.end + 1,
            endings: None,
        };
        let endings = if pane.doc.as_ref().is_some_and(|doc| doc.mixed_eol)
            && destination.has_line_breaks()
        {
            let first = text.offset_to_point(range.start).row;
            let last = text.offset_to_point(range.end).row;
            let layout = (first < last).then_some(LineEndingEdit::Copy {
                source: first..last,
                insert_at: 0,
            });
            // Preserve existing separators within the label, even when
            // the clipboard adds new lines after it.
            let Ok(endings) =
                self.state
                    .plan_line_edit_endings(target.document, &plan.edit, layout)
            else {
                return true;
            };
            endings
        } else {
            None
        };
        self.finish_line_edit(target, Ok(Some((plan, endings))), true, None, window, cx);
        true
    }

    fn editor_clipboard(
        &mut self,
        command: ClipboardCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        let copied = cx.try_global::<LastCopiedLine>().and_then(|line| line.0);
        let pane = self.pane(side);
        let editor = pane.editor.read(cx);
        if editor.context_menu_capabilities().is_masked() || !self.visible {
            return false;
        }
        let has_selection = !editor.selected_range().is_empty();
        if pane.cursors.may_have_more || (has_selection && command != ClipboardCommand::Cut) {
            if command != ClipboardCommand::Paste && editor.is_copyable() {
                cx.set_global(LastCopiedLine(None));
            }
            return false;
        }
        if command == ClipboardCommand::Paste && copied.is_none() {
            return false;
        }
        let Some(target) = self.line_target(side, window, cx) else {
            return true;
        };
        let caret = target.selection.start;
        let pane = self.pane(side);
        let text = pane.editor.read(cx).text();
        let writable = !pane.readonly() && pane.text_is_committed(cx);
        let plan = if command == ClipboardCommand::Paste {
            if !writable {
                return true;
            }
            let Some(mut insert) = copied.and_then(|id| copied_text(cx.read_from_clipboard(), id))
            else {
                return false;
            };
            insert.push('\n');
            let next = caret + insert.len();
            let line = Lines::at(text, &target.selection);
            LineEdit {
                edit: Utf8Edit {
                    from: line.start,
                    to: line.start,
                    insert,
                },
                selection: next..next,
                endings: None,
            }
        } else {
            let (range, delete_end) = if has_selection {
                (target.selection.clone(), target.selection.end)
            } else {
                let line = Lines::at(text, &target.selection);
                (line.start..line.end, (line.end + 1).min(text.len()))
            };
            let content = text.slice(range.clone()).to_string();
            let cutting = command == ClipboardCommand::Cut && writable && range.start < delete_end;
            if cutting && cfg!(windows) && content.contains('\0') {
                self.fail(
                    tr!(
                        "待剪切文本含 NUL 字符，原文已保留。",
                        "The Windows clipboard cannot store NUL characters. The text was kept."
                    )
                    .to_owned(),
                    cx,
                );
                return true;
            }
            let copied = (content.len(), text_digest([content.as_str()]));
            cx.write_to_clipboard(ClipboardItem::new_string(content));
            cx.set_global(LastCopiedLine((!has_selection).then_some(copied)));
            if !cutting {
                return true;
            }
            // The platform can decline a clipboard write without reporting an error.
            if copied_text(cx.read_from_clipboard(), copied).is_none() {
                self.fail(
                    tr!(
                        "剪贴板未收到完整文本，原文已保留。",
                        "The clipboard did not retain the full text. The text was kept."
                    )
                    .to_owned(),
                    cx,
                );
                return true;
            }
            LineEdit::delete(range.start..delete_end)
        };
        self.finish_line_edit(target, Ok(Some((plan, None))), true, None, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Side;
    use crate::workspace_tests::Harness;
    use gpui_kit::{ClipboardItem, TestAppContext};
    use std::ops::Range;

    #[test]
    fn cut_requires_the_complete_text_to_round_trip_through_the_clipboard() {
        let selected = "甲\0乙\n尾";
        let id = (selected.len(), super::text_digest([selected]));
        let check =
            |text: &str| super::copied_text(Some(ClipboardItem::new_string(text.into())), id);
        assert_eq!(check(selected).as_deref(), Some(selected));
        assert_eq!(check("甲 乙\n尾"), None);
        assert_eq!(check("甲"), None);
        assert_eq!(super::copied_text(None, id), None);
    }

    fn select(h: &Harness, cx: &mut TestAppContext, side: Side, range: Range<usize>) {
        h.update(cx, |view, window, cx| {
            view.pane(side).editor.update(cx, |editor, cx| {
                editor.set_selected_range(range, cx);
                editor.focus(window, cx);
            });
        });
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn windows_cut_keeps_selected_text_with_a_null_character(cx: &mut TestAppContext) {
        let selected = "甲\0🧪";
        let text = format!("{selected}\r\n尾");
        let raw: Vec<_> = std::iter::once(0xFEFF_u16)
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        let h = Harness::open(cx, &raw, b"tail");
        h.update(cx, |view, _, cx| {
            let doc = view.pane(Side::Left).doc.as_ref().unwrap();
            assert_eq!(doc.encoding, "UTF-16LE");
            assert!(!doc.readonly);
            cx.write_to_clipboard(ClipboardItem::new_string("previous copy".into()));
        });

        select(&h, cx, Side::Left, 0..selected.len());
        h.press(cx, "ctrl-x");
        h.assert_text(cx, Side::Left, &format!("{selected}\n尾"));
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("previous copy")
        );
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Left);
            assert_eq!(pane.editor.read(cx).selected_range(), 0..selected.len());
            assert!(!pane.dirty(cx));
        });
        assert_eq!(std::fs::read(&h.paths[0]).unwrap(), raw);
    }

    #[gpui_test_core::test]
    fn selected_cut_preserves_mixed_endings_and_undo_in_both_views(cx: &mut TestAppContext) {
        let original = "\u{feff}头\r\n甲🧪\r尾\n末";
        let changed = "\u{feff}头\r\n尾\n末";
        let selected = "头\n".len().."头\n甲🧪\n".len();
        let [cut, undo, redo, save] = if cfg!(target_os = "macos") {
            ["cmd-x", "cmd-z", "cmd-shift-z", "cmd-s"]
        } else {
            ["ctrl-x", "ctrl-z", "ctrl-y", "ctrl-s"]
        };
        for aligned in [false, true] {
            let h = Harness::open(cx, original.as_bytes(), "头\n新增\n新增\n尾\n末".as_bytes());
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = aligned;
                view.apply_display(display, window, cx);
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range_with_direction(selected.clone(), true, cx);
                });
            });
            h.frame(cx);
            h.update(cx, |view, window, cx| {
                assert_eq!(view.projected_rows(cx).is_some(), aligned);
                view.toggle_lock(Side::Left, window, cx);
            });
            h.press(cx, cut);
            h.assert_text(cx, Side::Left, "头\n甲🧪\n尾\n末");
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("甲🧪\n")
            );
            h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
            if aligned {
                h.press(cx, "shift-f10");
                h.press(cx, "down enter");
            } else {
                h.press(cx, cut);
            }
            h.assert_text(cx, Side::Left, "头\n尾\n末");
            h.press(cx, save);
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), changed.as_bytes());
            h.press(cx, undo);
            h.assert_text(cx, Side::Left, "头\n甲🧪\n尾\n末");
            h.update(cx, |view, _, cx| {
                let editor = view.pane(Side::Left).editor.read(cx);
                assert_eq!(editor.selected_range(), selected);
                assert!(editor.is_selection_reversed());
            });
            h.press(cx, save);
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), original.as_bytes());
            h.press(cx, redo);
            h.press(cx, save);
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), changed.as_bytes());
        }
    }

    #[gpui_test_core::test]
    fn markdown_link_paste_preserves_mixed_endings_and_selection_history(cx: &mut TestAppContext) {
        let original = "\u{feff}引言\r\n结束\r\n\r\n段首甲\r乙🧪段尾\n\n尾声\r\n";
        let edited = "\u{feff}引言\r\n结束\r\n\r\n段首[甲\r乙🧪](https://example.org/a\r\nb\r\nc)段尾\n\n尾声\r\n";
        let normalized = |s: &str| {
            s.trim_start_matches('\u{feff}')
                .replace("\r\n", "\n")
                .replace('\r', "\n")
        };
        let before = normalized(original);
        let after = normalized(edited);
        let start = before.find("甲").unwrap();
        let end = start + "甲\n乙🧪".len();
        let [paste, undo, redo, save] = if cfg!(target_os = "macos") {
            ["cmd-v", "cmd-z", "cmd-shift-z", "cmd-s"]
        } else {
            ["ctrl-v", "ctrl-z", "ctrl-y", "ctrl-s"]
        };

        for (aligned, reversed) in [(false, true), (true, false)] {
            let h = Harness::open_named(cx, ["guide.MKD", "plain.txt"], [original.as_bytes(), b""]);
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = aligned;
                view.apply_display(display, window, cx);
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(start..end, reversed, cx);
                    editor.focus(window, cx);
                });
            });
            h.frame(cx);
            cx.write_to_clipboard(ClipboardItem::new_string(
                "https://example.org/a\r\nb\rc".into(),
            ));
            let assert_selection = |cx: &mut TestAppContext, range: Range<usize>| {
                h.update(cx, |view, _, cx| {
                    let editor = view.pane(Side::Left).editor.read(cx);
                    assert_eq!(editor.selected_range(), range);
                    assert_eq!(editor.is_selection_reversed(), reversed);
                });
            };
            h.press(cx, paste);
            h.assert_text(cx, Side::Left, &after);
            assert_selection(cx, start + 1..end + 1);
            h.press(cx, save);
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), edited.as_bytes());

            h.press(cx, undo);
            h.assert_text(cx, Side::Left, &before);
            assert_selection(cx, start..end);
            h.press(cx, save);
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), original.as_bytes());

            h.press(cx, redo);
            h.assert_text(cx, Side::Left, &after);
            assert_selection(cx, start + 1..end + 1);
        }
    }

    #[gpui_test_core::test]
    fn markdown_link_paste_follows_the_menu_and_plain_paste_rules(cx: &mut TestAppContext) {
        let h = Harness::open_named(
            cx,
            ["doc.markdown", "doc.txt"],
            [b"label and `code`", b"label"],
        );
        let paste = if cfg!(target_os = "macos") {
            "cmd-v"
        } else {
            "ctrl-v"
        };
        let link = "www.example.org";
        cx.write_to_clipboard(ClipboardItem::new_string(link.into()));
        select(&h, cx, Side::Left, 0..5);
        h.press(cx, "shift-f10");
        h.press(cx, "down down down enter");
        let first = "[label](https://www.example.org) and ";
        h.assert_text(cx, Side::Left, &format!("{first}`code`"));
        select(&h, cx, Side::Left, first.len() + 1..first.len() + 5);
        h.press(cx, paste);
        h.assert_text(cx, Side::Left, &format!("{first}`{link}`"));

        select(&h, cx, Side::Right, 0..5);
        h.press(cx, paste);
        h.assert_text(cx, Side::Right, link);
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        select(&h, cx, Side::Left, 1..6);
        h.press(cx, paste);
        h.assert_text(cx, Side::Left, &format!("{first}`{link}`"));
    }

    #[gpui_test_core::test]
    fn markdown_link_paste_accepts_a_platform_clipboard_item(cx: &mut TestAppContext) {
        use crate::projected_input::ProjectedInput;
        use gpui_kit::InputHandler as _;

        let h = Harness::open_named(cx, ["notes.md", "other.txt"], [b"word", b""]);
        select(&h, cx, Side::Left, 0..4);
        h.frame(cx);
        let (editor, markup) = h.update(cx, |view, _, cx| {
            (
                view.pane(Side::Left).editor.clone(),
                view.markup_input(Side::Left, cx).unwrap(),
            )
        });
        h.visual(cx).update(|window, cx| {
            let mut input = ProjectedInput::stock(editor, cx).with_markup_input(Some(markup));
            input.paste(
                ClipboardItem::new_string("mailto:dev@example.org".into()),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        h.assert_text(cx, Side::Left, "[word](mailto:dev@example.org)");
    }

    #[gpui_test_core::test]
    fn copy_line_between_panes_preserves_column_and_selected_paste_stays_inline(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open(cx, "甲🧪\r\nlast".as_bytes(), "éx\r\nend".as_bytes());
        let [copy, paste, undo, redo] = if cfg!(target_os = "macos") {
            ["cmd-c", "cmd-v", "cmd-z", "cmd-shift-z"]
        } else {
            ["ctrl-c", "ctrl-v", "ctrl-z", "ctrl-y"]
        };
        select(&h, cx, Side::Left, 3..3);
        h.press(cx, copy);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("甲🧪")
        );
        select(&h, cx, Side::Right, 2..2);
        h.press(cx, paste);
        h.assert_text(cx, Side::Right, "甲🧪\néx\nend");
        let assert_caret = |cx: &mut TestAppContext, at| {
            h.update(cx, |view, _, cx| {
                assert_eq!(
                    view.pane(Side::Right).editor.read(cx).selected_range(),
                    at..at
                );
            });
        };
        assert_caret(cx, 10);
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, "éx\nend");
        assert_caret(cx, 2);
        h.press(cx, redo);
        assert_caret(cx, 10);
        h.press(cx, undo);
        select(&h, cx, Side::Right, 2..3);
        h.press(cx, paste);
        h.assert_text(cx, Side::Right, "é甲🧪\nend");

        // Explicitly copying identical text cancels the line-wise behavior.
        select(&h, cx, Side::Left, 0..7);
        h.press(cx, copy);
        select(&h, cx, Side::Right, 2..2);
        h.press(cx, paste);
        h.assert_text(cx, Side::Right, "é甲🧪甲🧪\nend");
    }

    #[gpui_test_core::test]
    fn cut_empty_and_final_lines_keeps_unaffected_separators_and_respects_locks(
        cx: &mut TestAppContext,
    ) {
        let original = "甲\r\n\r乙\n终";
        let h = Harness::open(cx, original.as_bytes(), b"dest");
        let [cut, paste, undo, save] = if cfg!(target_os = "macos") {
            ["cmd-x", "cmd-v", "cmd-z", "cmd-s"]
        } else {
            ["ctrl-x", "ctrl-v", "ctrl-z", "ctrl-s"]
        };
        select(&h, cx, Side::Left, 4..4);
        h.press(cx, cut);
        h.assert_text(cx, Side::Left, "甲\n乙\n终");
        h.press(cx, save);
        assert_eq!(
            std::fs::read(&h.paths[0]).unwrap(),
            "甲\r\n乙\n终".as_bytes()
        );
        select(&h, cx, Side::Right, 2..2);
        h.press(cx, paste);
        h.assert_text(cx, Side::Right, "\ndest");
        select(&h, cx, Side::Left, 4..4);
        h.press(cx, undo);
        h.press(cx, save);
        assert_eq!(std::fs::read(&h.paths[0]).unwrap(), original.as_bytes());
        let eof = "甲\n\n乙\n终".len();
        select(&h, cx, Side::Left, eof..eof);
        h.press(cx, cut);
        h.assert_text(cx, Side::Left, "甲\n\n乙\n");
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("终")
        );
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.press(cx, paste);
        h.assert_text(cx, Side::Left, "甲\n\n乙\n");
    }
}

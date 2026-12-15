use std::ops::Range;

use ccmp_service::{DocumentVersion, LineEndingEdit, Utf8Edit, text_tools::ReplacementEndings};
use gpui_kit::{
    component::input::{Rope, RopeExt},
    *,
};

use super::{
    Busy, Side, Workspace, character_delete, geometry, line_motion::LogicalLineMotion,
    structure::Selection,
};

mod blocks;
mod clipboard;
mod text_drag;
pub(super) use clipboard::ClipboardCommand;
pub(super) use text_drag::{TextDrag, register as register_text_drag};

const EDITOR: Option<&str> = Some("NativeComparison > (Input && mode == editor)");

#[derive(Clone, Copy, PartialEq, Eq, Action)]
#[action(namespace = ccmp_native, no_json)]
pub(super) enum LineCommand {
    Select,
    DuplicateUp,
    DuplicateDown,
    MoveUp,
    MoveDown,
    Delete,
    DeleteGroupBefore,
    DeleteGroupAfter,
    IndentMore,
    IndentLess,
    BlankBelow,
    Comment,
    BlockComment,
    BlockCommentOrExtendToLineStart,
    DeleteLineTail,
    SplitLine,
    TransposeCharacters,
    MatchingBracket,
}

impl LineCommand {
    pub(crate) fn edits_blocks(self) -> bool {
        matches!(
            self,
            Self::DuplicateUp | Self::DuplicateDown | Self::MoveUp | Self::MoveDown | Self::Delete
        )
    }

    fn is_group_delete(self) -> bool {
        matches!(self, Self::DeleteGroupBefore | Self::DeleteGroupAfter)
    }

    fn is_comment(self) -> bool {
        matches!(
            self,
            Self::Comment | Self::BlockComment | Self::BlockCommentOrExtendToLineStart
        )
    }

    fn edits_at_caret(self) -> bool {
        matches!(
            self,
            Self::DeleteLineTail | Self::SplitLine | Self::TransposeCharacters
        )
    }
}

pub(super) fn bind_keys(cx: &mut App) {
    let [select, delete, comment, bracket] = if cfg!(target_os = "macos") {
        ["ctrl-l", "cmd-shift-k", "cmd-/", "cmd-shift-\\"]
    } else {
        ["alt-l", "ctrl-shift-k", "ctrl-/", "ctrl-shift-\\"]
    };
    cx.bind_keys([
        KeyBinding::new(select, LineCommand::Select, EDITOR),
        KeyBinding::new("alt-shift-up", LineCommand::DuplicateUp, EDITOR),
        KeyBinding::new("alt-shift-down", LineCommand::DuplicateDown, EDITOR),
        KeyBinding::new("alt-up", LineCommand::MoveUp, EDITOR),
        KeyBinding::new("alt-down", LineCommand::MoveDown, EDITOR),
        KeyBinding::new(delete, LineCommand::Delete, EDITOR),
        KeyBinding::new(comment, LineCommand::Comment, EDITOR),
        KeyBinding::new(bracket, LineCommand::MatchingBracket, EDITOR),
    ]);
    if cfg!(target_os = "macos") {
        bind_macos_line_keys(cx);
    } else {
        cx.bind_keys([
            KeyBinding::new("alt-a", LineCommand::BlockComment, EDITOR),
            KeyBinding::new("alt-shift-a", LineCommand::BlockComment, EDITOR),
        ]);
    }
}

fn bind_macos_line_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            "ctrl-shift-a",
            LineCommand::BlockCommentOrExtendToLineStart,
            EDITOR,
        ),
        KeyBinding::new("ctrl-k", LineCommand::DeleteLineTail, EDITOR),
        KeyBinding::new("ctrl-o", LineCommand::SplitLine, EDITOR),
        KeyBinding::new("ctrl-t", LineCommand::TransposeCharacters, EDITOR),
    ]);
}

#[derive(Clone, PartialEq, Eq)]
struct LineTarget {
    side: Side,
    document: DocumentVersion,
    selection: Range<usize>,
    reversed: bool,
}

pub(super) struct Lines {
    pub(super) first: usize,
    pub(super) last: usize,
    pub(super) start: usize,
    pub(super) end: usize,
}

impl Lines {
    pub(super) fn at(text: &Rope, selection: &Range<usize>) -> Self {
        let first = text.offset_to_point(selection.start).row;
        let mut last = text.offset_to_point(selection.end).row;
        // A selection that stops at column 1 does not include that next line.
        if last > first && selection.end == text.line_start_offset(last) {
            last -= 1;
        }
        Self {
            first,
            last,
            start: text.line_start_offset(first),
            end: text.line_end_offset(last),
        }
    }
}

pub(super) struct LineEdit {
    pub(super) edit: Utf8Edit,
    pub(super) selection: Range<usize>,
    pub(super) endings: Option<LineEndingEdit>,
}

impl LineEdit {
    fn delete(range: Range<usize>) -> Self {
        Self {
            selection: range.start..range.start,
            edit: Utf8Edit {
                from: range.start,
                to: range.end,
                insert: String::new(),
            },
            endings: None,
        }
    }
}

fn prepare(
    text: &Rope,
    selection: Range<usize>,
    command: LineCommand,
    filename: &str,
    tab_width: usize,
) -> Option<LineEdit> {
    if command.is_group_delete() {
        return character_delete::group(
            text,
            selection,
            command == LineCommand::DeleteGroupAfter,
            filename,
        )
        .map(LineEdit::delete);
    }
    if command.is_comment() {
        return super::code_comments::toggle(
            text,
            filename,
            selection,
            command != LineCommand::Comment,
        );
    }
    if command == LineCommand::BlankBelow {
        let edit = super::structure::newline::blank_below(filename, text, selection, tab_width);
        let caret = edit.from + edit.insert.len();
        return Some(LineEdit {
            edit,
            selection: caret..caret,
            endings: None,
        });
    }
    match command {
        LineCommand::DeleteLineTail => {
            let range = if selection.is_empty() {
                let at = selection.start;
                let end = text.line_end_offset(text.offset_to_point(at).row);
                at..if at == end {
                    (at + 1).min(text.len())
                } else {
                    end
                }
            } else {
                selection
            };
            return (!range.is_empty()).then(|| LineEdit::delete(range));
        }
        LineCommand::SplitLine => {
            let caret = selection.start;
            return Some(LineEdit {
                edit: Utf8Edit {
                    from: caret,
                    to: selection.end,
                    insert: "\n".into(),
                },
                selection: caret..caret,
                endings: None,
            });
        }
        LineCommand::TransposeCharacters => return transpose(text, selection),
        _ => {}
    }
    let lines = Lines::at(text, &selection);
    prepare_block(text, selection, &lines, command)
}

fn transpose(text: &Rope, selection: Range<usize>) -> Option<LineEdit> {
    let at = selection.start;
    if !selection.is_empty() || at == 0 || at == text.len() {
        return None;
    }
    let from = character_delete::cluster_boundary(text, at, false)?;
    let to = character_delete::cluster_boundary(text, at, true)?;
    let mut insert = String::with_capacity(to - from);
    insert.extend(text.slice(at..to).chunks());
    insert.extend(text.slice(from..at).chunks());
    let row = text.offset_to_point(at).row;
    let separator = if at == text.line_start_offset(row) {
        row.checked_sub(1)
    } else {
        (at == text.line_end_offset(row)).then_some(row)
    };
    Some(LineEdit {
        edit: Utf8Edit { from, to, insert },
        selection: to..to,
        endings: separator.map(|row| LineEndingEdit::Copy {
            source: row..row + 1,
            insert_at: 0,
        }),
    })
}

fn prepare_block(
    text: &Rope,
    selection: Range<usize>,
    lines: &Lines,
    command: LineCommand,
) -> Option<LineEdit> {
    let Lines {
        first,
        last,
        start,
        end,
    } = *lines;
    let mut endings = None;
    let mut next = selection.clone();
    let (range, insert) = match command {
        LineCommand::DuplicateUp | LineCommand::DuplicateDown => {
            let mut value = String::with_capacity(end - start + 1);
            let (at, prefix) = if command == LineCommand::DuplicateDown {
                let shift = end - start + 1;
                next = next.start + shift..next.end + shift;
                (start, 0)
            } else {
                value.push('\n');
                (end, 1)
            };
            for part in text.slice(start..end).chunks() {
                value.push_str(part);
            }
            if prefix == 0 {
                value.push('\n');
            }
            if last > first {
                endings = Some(LineEndingEdit::Copy {
                    source: first..last,
                    insert_at: prefix,
                });
            }
            (at..at, value)
        }
        LineCommand::MoveUp | LineCommand::MoveDown => {
            let (range, first_slice, second_slice, rotate) = if command == LineCommand::MoveUp {
                let preceding = text.line_start_offset(first.checked_sub(1)?);
                let shift = start - preceding;
                next = next.start - shift..next.end - shift;
                (preceding..end, start..end, preceding..start - 1, 1)
            } else {
                if last + 1 == text.lines_len() {
                    return None;
                }
                let following_end = text.line_end_offset(last + 1);
                let shift = following_end - end;
                next = next.start + shift..next.end + shift;
                (
                    start..following_end,
                    end + 1..following_end,
                    start..end,
                    last - first,
                )
            };
            let mut value = String::with_capacity(range.len());
            value.extend(text.slice(first_slice).chunks());
            value.push('\n');
            value.extend(text.slice(second_slice).chunks());
            if last > first {
                endings = Some(LineEndingEdit::RotateLeft(rotate));
            }
            (range, value)
        }
        LineCommand::Delete => {
            let from = start.saturating_sub(1);
            let to = if start == 0 && end < text.len() {
                end + 1
            } else {
                end
            };
            // Deleting a middle block removes the separator immediately before
            // it; the separator after the block becomes the one between its
            // former neighbors. Keep the caret on the next surviving line.
            let caret = if end < text.len() { start } else { from };
            next = caret..caret;
            (from..to, String::new())
        }
        _ => return None,
    };
    let caret_limit = text.len() - range.len() + insert.len();
    let next = next.start.min(caret_limit)..next.end.min(caret_limit);
    (!range.is_empty() || !insert.is_empty()).then_some(LineEdit {
        edit: Utf8Edit {
            from: range.start,
            to: range.end,
            insert,
        },
        selection: next,
        endings,
    })
}

impl Workspace {
    fn line_target(&self, side: Side, window: &mut Window, cx: &mut App) -> Option<LineTarget> {
        let pane = self.pane(side);
        let document = DocumentVersion::from(pane.doc.as_ref()?);
        let editor = pane.editor.read(cx);
        if !self.visible || !editor.focus_handle(cx).is_focused(window) {
            return None;
        }
        let target = LineTarget {
            side,
            document,
            selection: editor.selected_range(),
            reversed: editor.is_selection_reversed(),
        };
        (!geometry::composing(&pane.editor, window, cx)).then_some(target)
    }

    pub(super) fn delete_character(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        let pane = self.pane(side);
        let editor = pane.editor.read(cx);
        let selection = editor.selected_range();
        if pane.readonly() || pane.cursors.may_have_more || !selection.is_empty() {
            return false;
        }
        let Some(range) = character_delete::character(
            editor.text(),
            selection.start,
            forward,
            usize::from(self.display.tab_width),
        ) else {
            return false;
        };
        let Some(target) = self.line_target(side, window, cx) else {
            return false;
        };
        self.active = side;
        self.finish_line_edit(
            target,
            Ok(Some((LineEdit::delete(range), None))),
            true,
            None,
            window,
            cx,
        );
        true
    }

    pub(super) fn line_command(
        &mut self,
        command: LineCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(side) = self.sides().iter().copied().find(|&side| {
            self.pane(side)
                .editor
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        }) else {
            return false;
        };
        let Some(target) = self.line_target(side, window, cx) else {
            return true;
        };
        self.active = side;
        if command == LineCommand::Select {
            let pane = self.pane(side);
            let editor = pane.editor.read(cx);
            let Some(others) = pane.cursors.projected_others(editor) else {
                return true;
            };
            let text = editor.text();
            let mut ranges: Vec<_> = std::iter::once(&target.selection)
                .chain(others)
                .map(|range| {
                    let lines = Lines::at(text, range);
                    Selection::forward(lines.start..(lines.end + 1).min(text.len()))
                })
                .collect();
            // CodeMirror selects the first line block as the new primary.
            ranges.sort_unstable_by_key(|s| s.anchor);
            let first = ranges.remove(0);
            let mut primary = super::structure::coalesce(first, &mut ranges);
            if others.is_empty() && target.reversed {
                std::mem::swap(&mut primary.anchor, &mut primary.head);
            }
            self.install_editor_selections(side, primary, Some(ranges.into()), cx);
            self.reset_occurrences(Some(side));
            return true;
        }
        if command == LineCommand::MatchingBracket {
            self.matching_bracket(target, window, cx);
            return true;
        }
        let pane = self.pane(side);
        let moving = matches!(command, LineCommand::MoveUp | LineCommand::MoveDown);
        let extend_to_line_start = command == LineCommand::BlockCommentOrExtendToLineStart;
        if pane.readonly() && extend_to_line_start {
            self.logical_line_motion(LogicalLineMotion::ExtendStart, window, cx);
            return true;
        }
        if moving && pane.readonly() {
            // CodeMirror leaves Alt+arrow to comparison navigation in a locked pane.
            return false;
        }
        let group_delete = command.is_group_delete();
        let manual_indent = matches!(command, LineCommand::IndentMore | LineCommand::IndentLess);
        let character_edit = group_delete || manual_indent;
        if (self.busy.is_some() && !character_edit)
            || pane.readonly()
            || !pane.text_is_committed(cx)
        {
            return true;
        }
        if pane.cursors.may_have_more && command.edits_blocks() {
            return self.edit_line_blocks(command, target, window, cx);
        }
        if character_edit && pane.cursors.may_have_more {
            // The framework action still handles every selection when more
            // than one may exist.
            return false;
        }
        let tab_width = usize::from(self.display.tab_width);
        self.bracket_job = None;
        let pane = self.pane(side);
        let text = pane.committed.clone();
        let doc = pane.doc.as_ref().expect("line command document");
        let filename = crate::structure::document_language_name(doc).to_owned();
        let mixed = doc.mixed_eol;
        let commenting = command.is_comment();
        let caret_edit = command.edits_at_caret();
        if caret_edit && pane.cursors.may_have_more {
            return true;
        }
        let lines = Lines::at(&text, &target.selection);
        if (command == LineCommand::MoveUp && lines.first == 0)
            || (command == LineCommand::MoveDown && lines.last + 1 == text.lines_len())
        {
            return false;
        }
        let span = match command {
            LineCommand::MoveUp if lines.first > 0 => {
                lines.end - text.line_start_offset(lines.first - 1)
            }
            LineCommand::MoveDown if lines.last + 1 < text.lines_len() => {
                text.line_end_offset(lines.last + 1) - lines.start
            }
            _ if group_delete && !target.selection.is_empty() => target.selection.len(),
            _ => lines.end - lines.start,
        };
        let touches_mixed_endings = mixed
            && !commenting
            && !manual_indent
            && (!group_delete
                || text.offset_to_point(target.selection.start).row
                    != text.offset_to_point(target.selection.end).row
                || target.selection.is_empty()
                    && target.selection.start
                        == if command == LineCommand::DeleteGroupAfter {
                            lines.end
                        } else {
                            lines.start
                        });
        let large = span > 64 * 1024
            || (group_delete
                && target.selection.is_empty()
                && super::structure::word_context::needs_worker(
                    &text,
                    &filename,
                    target.selection.start,
                ))
            || ((touches_mixed_endings || mixed && commenting) && text.len() > 128 * 1024)
            || (commenting && super::code_comments::uses_embedded_language(&filename));
        let state = self.state.clone();
        let version = target.document;
        let selection = target.selection.clone();
        let prepare = move || {
            if manual_indent {
                return super::structure::manual_indent(
                    &text,
                    selection,
                    command == LineCommand::IndentLess,
                    tab_width,
                )
                .map(|plan| plan.map(|plan| (plan, None)));
            }
            let Some(mut plan) = prepare(&text, selection, command, &filename, tab_width) else {
                return Ok(None);
            };
            let endings = if (touches_mixed_endings || mixed && plan.endings.is_some())
                && text.slice(plan.edit.from..plan.edit.to) != plan.edit.insert.as_str()
            {
                state.plan_line_edit_endings(version, &plan.edit, plan.endings.take())?
            } else {
                None
            };
            Ok::<_, String>(Some((plan, endings)))
        };
        let preserve_selection = group_delete
            || manual_indent
            || caret_edit
            || (commenting || command == LineCommand::BlankBelow) && !pane.cursors.may_have_more;
        let finish =
            move |view: &mut Self, target, result, window: &mut Window, cx: &mut Context<Self>| {
                if extend_to_line_start && matches!(result, Ok(None)) {
                    view.logical_line_motion(LogicalLineMotion::ExtendStart, window, cx);
                } else {
                    view.finish_line_edit(target, result, preserve_selection, None, window, cx);
                }
            };
        if !large {
            finish(self, target, prepare(), window, cx);
            return true;
        }
        if self.busy.is_some() {
            return true;
        }

        // Mixed ending maps and long copies can touch large buffers. Prepare
        // them off the UI thread; typing, changing focus and undo stay live.
        self.busy = Some(Busy::EditingLines);
        let work = cx.background_spawn(async move { prepare() });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                cx.notify();
                if this.line_target(side, window, cx).as_ref() != Some(&target)
                    || manual_indent && usize::from(this.display.tab_width) != tab_width
                {
                    return;
                }
                finish(this, target, result, window, cx);
            });
        })
        .detach();
        cx.notify();
        true
    }

    fn finish_line_edit(
        &mut self,
        target: LineTarget,
        result: Result<Option<(LineEdit, Option<ReplacementEndings>)>, String>,
        preserve_selection: bool,
        new_direction: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (plan, endings) = match result {
            Ok(Some(plan)) => plan,
            Ok(None) => return,
            Err(error) => return self.fail(error, cx),
        };
        let pane = &mut self.panes[target.side.index()];
        if pane.readonly()
            || !pane.text_is_committed(cx)
            || preserve_selection && pane.cursors.may_have_more
        {
            return;
        }
        let LineEdit {
            edit, selection, ..
        } = plan;
        let reversed = new_direction.unwrap_or(target.reversed);
        pane.cursors.mark(false);
        if pane.committed.slice(edit.from..edit.to) == edit.insert.as_str() {
            // No native history entry is created for byte-identical text.
            // In particular, moving two equal lines must not stage a metadata-only edit.
            pane.editor.update(cx, |editor, cx| {
                editor.set_selected_range_with_direction(selection, reversed, cx);
            });
            return;
        }
        pane.edit_endings.stage(endings);
        if preserve_selection {
            let stock = edit.from + edit.insert.len();
            let keep_redo = selection != (stock..stock);
            let before = keep_redo.then(|| pane.committed.clone());
            let after = pane.editor.update(cx, |editor, cx| {
                // Pass an explicit edit range so the history entry retains
                // the original selection. Setting it first also separates
                // a prefix insertion from the preceding typing operation.
                editor.set_selected_range_with_direction(target.selection, target.reversed, cx);
                let text = editor.text();
                let from = text.byte_to_utf16_idx(edit.from);
                let to = text.byte_to_utf16_idx(edit.to);
                editor.replace_text_in_range(Some(from..to), &edit.insert, window, cx);
                editor.set_selected_range_with_direction(selection.clone(), reversed, cx);
                keep_redo.then(|| editor.text().clone())
            });
            if let (Some(before), Some(after)) = (before, after) {
                pane.selections
                    .remember_edit_selection(before, after, stock, selection, reversed, cx);
            }
        } else {
            pane.editor.update(cx, |editor, cx| {
                editor.set_selected_range(edit.from..edit.to, cx);
                editor.replace(edit.insert, window, cx);
                editor.set_selected_range_with_direction(selection, reversed, cx);
            });
        }
    }

    fn matching_bracket(
        &mut self,
        target: LineTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bracket_job.is_some() || self.busy.is_some() {
            return;
        }
        let side = target.side;
        let Some(stamp) = self.editor_selection_stamp(side, cx) else {
            return;
        };
        let pane = self.pane(side);
        let text = pane.committed.clone();
        let filename = pane
            .doc
            .as_ref()
            .expect("bracket command document")
            .name
            .clone();
        let mut selections = vec![stamp.selection];
        selections.extend_from_slice(stamp.additional.as_deref().unwrap_or_default());
        let tab_width = self.display.tab_width;
        let work = cx.background_spawn(async move {
            let heads: Vec<_> = selections.iter().map(|s| s.head).collect();
            let matches = super::syntax::matching_brackets(&filename, &text, &heads, tab_width);
            if !matches.iter().any(Option::is_some) {
                return None;
            }
            for (selection, at) in selections.iter_mut().zip(matches) {
                if let Some(at) = at {
                    *selection = Selection::forward(at..at);
                }
            }
            let first = selections.remove(0);
            let primary = super::structure::coalesce(first, &mut selections);
            Some((primary, selections))
        });
        self.bracket_job = Some(cx.spawn_in(window, async move |this, cx| {
            let matched = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.bracket_job = None;
                let Some((primary, others)) = matched else {
                    return;
                };
                if this.line_target(side, window, cx).as_ref() == Some(&target)
                    && this.editor_selection_stamp(side, cx).as_ref() == Some(&stamp)
                    && this.display.tab_width == tab_width
                {
                    this.install_editor_selections(side, primary, Some(others.into()), cx);
                    this.reset_occurrences(Some(side));
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui_kit::{
        Focusable, TestAppContext,
        component::input::{Redo, Rope, Undo},
    };

    use super::Side;
    use crate::workspace_tests::Harness;

    const MAC: bool = cfg!(target_os = "macos");

    #[gpui_test_core::test]
    fn character_deletion_matches_codemirror_with_undo_in_both_layouts(cx: &mut TestAppContext) {
        let samples: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/editor-character-delete.json"
        ))
        .unwrap();
        let source = samples
            .iter()
            .map(|sample| sample["doc"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        let other = format!("added\n{source}");
        let [undo, redo] = if MAC {
            ["cmd-z", "cmd-shift-z"]
        } else {
            ["ctrl-z", "ctrl-y"]
        };
        for aligned in [false, true] {
            let h = Harness::open(cx, source.as_bytes(), other.as_bytes());
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = aligned;
                view.apply_display(display, window, cx);
            });
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                assert_eq!(view.projected_rows(cx).is_some(), aligned)
            });
            let mut start = 0;
            for sample in &samples {
                let before = sample["doc"].as_str().unwrap();
                let after = sample["after"].as_str().unwrap();
                let key = sample["key"].as_str().unwrap();
                let to_byte = |text: &str, field: &str| {
                    let position = sample[field].as_u64().unwrap() as usize;
                    start + Rope::from(text).utf16_to_byte_idx(position)
                };
                let at = to_byte(before, "at");
                let head = to_byte(after, "head");
                let end = start + before.len();
                let expected = format!("{}{after}{}", &source[..start], &source[end..]);
                h.update(cx, |view, window, cx| {
                    view.pane(Side::Left).editor.update(cx, |editor, cx| {
                        editor.focus(window, cx);
                        editor.set_selected_range(at..at, cx);
                    });
                });
                let caret = |cx: &mut TestAppContext, expected| {
                    h.update(cx, |view, _, cx| {
                        let selection = view.pane(Side::Left).editor.read(cx).selected_range();
                        assert_eq!(selection, expected..expected, "{key} in {before:?}");
                    });
                };
                h.press(cx, key);
                h.assert_text(cx, Side::Left, &expected);
                caret(cx, head);
                h.press(cx, undo);
                h.assert_text(cx, Side::Left, &source);
                caret(cx, at);
                h.press(cx, redo);
                h.assert_text(cx, Side::Left, &expected);
                caret(cx, head);
                h.press(cx, undo);
                h.assert_text(cx, Side::Left, &source);
                start = end + 1;
            }
            assert_eq!(fs::read(&h.paths[0]).unwrap(), source.as_bytes());
            h.assert_text(cx, Side::Right, &other);
        }
    }

    #[gpui_test_core::test]
    fn unicode_cluster_deletion_saves_without_changing_bom_or_separators(cx: &mut TestAppContext) {
        let original = "\u{feff}头\r\n甲👩‍💻乙\r尾\n末";
        let edited = "\u{feff}头\r\n甲乙\r尾\n末";
        let h = Harness::open(cx, original.as_bytes(), b"");
        let at = "头\n甲👩‍💻".len();
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(at..at, cx);
            });
            view.toggle_lock(Side::Left, window, cx);
        });
        h.press(cx, "backspace");
        h.assert_text(cx, Side::Left, "头\n甲👩‍💻乙\n尾\n末");
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        let save = |cx: &mut TestAppContext, expected: &str| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            assert_eq!(fs::read(&h.paths[0]).unwrap(), expected.as_bytes());
        };
        h.press(cx, "backspace");
        save(cx, edited);
        h.press(cx, if MAC { "cmd-z" } else { "ctrl-z" });
        save(cx, original);
    }

    #[gpui_test_core::test]
    fn multiple_line_blocks_edit_and_save_mixed_separators_in_one_undo(cx: &mut TestAppContext) {
        let source = "首\r\nalpha\rβ\nkeep\r\n😀x\r\nlast";
        let copied = "首\r\nalpha\rβ\r\nalpha\rβ\nkeep\r\n😀x\r\n😀x\r\nlast";
        let delete = if MAC { "cmd-shift-k" } else { "ctrl-shift-k" };
        // The copy/move cursor positions come from the installed CodeMirror commands.
        for (key, expected, heads) in [
            ("alt-shift-up", copied, [5, 10, 31]),
            ("alt-shift-down", copied, [14, 19, 37]),
            ("alt-up", "alpha\rβ\r\n首\n😀x\r\nkeep\r\nlast", [1, 6, 17]),
            (
                "alt-down",
                "首\r\nkeep\nalpha\rβ\r\nlast\r\n😀x",
                [10, 15, 27],
            ),
            (delete, "首\nkeep\r\nlast", [3, 4, 11]),
        ] {
            let h = Harness::open(cx, source.as_bytes(), b"other");
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(22..22, cx);
                });
                view.add_editor_selection(Side::Left, 5..5, cx);
                view.add_editor_selection(Side::Left, 10..10, cx);
            });
            let save = |cx: &mut TestAppContext, expected: &str| {
                h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
                h.frame(cx);
                assert_eq!(fs::read(&h.paths[0]).unwrap(), expected.as_bytes(), "{key}");
            };
            h.press(cx, key);
            h.update(cx, |view, _, cx| {
                let stamp = view.editor_selection_stamp(Side::Left, cx).expect(key);
                assert_eq!(stamp.selection.range(), heads[2]..heads[2], "{key}");
                let others: Vec<_> = stamp
                    .additional
                    .unwrap()
                    .iter()
                    .map(|s| s.range())
                    .collect();
                assert_eq!(others, [heads[0]..heads[0], heads[1]..heads[1]], "{key}");
            });
            save(cx, expected);
            h.press(cx, if MAC { "cmd-z" } else { "ctrl-z" });
            save(cx, source);
            h.press(cx, if MAC { "cmd-shift-z" } else { "ctrl-y" });
            save(cx, expected);
            h.assert_text(cx, Side::Right, "other");
        }
    }

    #[gpui_test_core::test]
    fn changing_a_secondary_cursor_or_locking_cancels_a_line_block_edit(cx: &mut TestAppContext) {
        let text = "alpha\nbeta\ngamma";
        let h = Harness::open(cx, text.as_bytes(), b"other");
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(1..1, cx);
            });
            view.add_editor_selection(Side::Left, 12..12, cx);
            view.line_command(super::LineCommand::Delete, window, cx);
            view.add_editor_selection(Side::Left, 7..7, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, text);
        h.update(cx, |view, window, cx| {
            view.line_command(super::LineCommand::DuplicateDown, window, cx);
            view.toggle_lock(Side::Left, window, cx);
            assert!(view.pane(Side::Left).readonly());
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, text);
        h.update(cx, |view, _, cx| assert!(!view.has_unsaved(cx)));
    }

    #[gpui_test_core::test]
    fn indent_keys_preserve_reverse_selection_and_saved_line_endings(cx: &mut TestAppContext) {
        let original = "\u{feff}\t甲🧪\r\n    乙\r尾\n";
        let normalized = "\t甲🧪\n    乙\n尾\n";
        let outdented = "      甲🧪\n  乙\n尾\n";
        let saved = "\u{feff}      甲🧪\r\n  乙\r尾\n";
        let original_selection = 1..normalized.find('尾').unwrap();
        let mapped_selection = 6..outdented.find('尾').unwrap();
        let h = Harness::open(cx, original.as_bytes(), b"untouched");
        let less = if MAC { "cmd-[" } else { "ctrl-[" };
        let more = if MAC { "cmd-]" } else { "ctrl-]" };
        let undo = if MAC { "cmd-z" } else { "ctrl-z" };
        let redo = if MAC { "cmd-shift-z" } else { "ctrl-y" };
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.tab_width = 8;
            view.apply_display(display, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(original_selection.clone(), true, cx);
            });
        });
        let assert_selection = |cx: &mut TestAppContext, range| {
            h.update(cx, |view, _, cx| {
                let editor = view.pane(Side::Left).editor.read(cx);
                assert_eq!(editor.selected_range(), range);
                assert!(editor.is_selection_reversed());
            });
        };
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read(&h.paths[0]).unwrap()
        };
        h.press(cx, less);
        h.assert_text(cx, Side::Left, outdented);
        assert_selection(cx, mapped_selection.clone());
        assert_eq!(save(cx), saved.as_bytes());
        h.press(cx, undo);
        h.assert_text(cx, Side::Left, normalized);
        assert_selection(cx, original_selection);
        assert_eq!(save(cx), original.as_bytes());
        h.press(cx, redo);
        h.assert_text(cx, Side::Left, outdented);
        assert_selection(cx, mapped_selection);
        assert_eq!(save(cx), saved.as_bytes());

        h.press(cx, more);
        h.assert_text(cx, Side::Left, "        甲🧪\n    乙\n尾\n");
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.press(cx, less);
        h.assert_text(cx, Side::Left, "        甲🧪\n    乙\n尾\n");
    }

    #[gpui_test_core::test]
    fn large_indent_discards_a_stale_selection_and_can_be_undone(cx: &mut TestAppContext) {
        let source = "x\n".repeat(100_000) + "tail";
        let h = Harness::open(cx, source.as_bytes(), b"");
        let end = source.len() - "tail".len();
        h.update(cx, |view, window, cx| {
            let editor = view.pane(Side::Left).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(0..end, cx);
            });
            assert!(view.line_command(super::LineCommand::IndentMore, window, cx));
            assert!(matches!(view.busy, Some(crate::Busy::EditingLines)));
            editor.update(cx, |editor, cx| editor.set_selected_range(end..end, cx));
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, &source);

        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..end, cx);
            });
        });
        h.press(cx, if MAC { "cmd-]" } else { "ctrl-]" });
        h.frame(cx);
        h.assert_text(cx, Side::Left, &("  x\n".repeat(100_000) + "tail"));
        h.press(cx, if MAC { "cmd-z" } else { "ctrl-z" });
        h.assert_text(cx, Side::Left, &source);
    }

    #[gpui_test_core::test]
    fn alt_arrows_move_a_unicode_block_and_restore_mixed_endings_on_undo(cx: &mut TestAppContext) {
        let original = "\u{feff}甲🧪\r\n乙\r丙";
        let h = Harness::open(cx, original.as_bytes(), b"unrelated\n");
        let selected = 0.."甲🧪\n乙\n".len();
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(selected.clone(), true, cx);
            });
        });
        h.press(cx, "alt-down");
        h.assert_text(cx, Side::Left, "丙\n甲🧪\n乙");
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), "丙\n".len().."丙\n甲🧪\n乙".len());
            assert!(editor.is_selection_reversed());
        });
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read_to_string(&h.paths[0]).unwrap()
        };
        assert_eq!(save(cx), "\u{feff}丙\r甲🧪\r\n乙");
        h.update(cx, |view, window, cx| view.edit_action(&Undo, window, cx));
        h.frame(cx);
        assert_eq!(save(cx), original);
        h.update(cx, |view, window, cx| view.edit_action(&Redo, window, cx));
        h.frame(cx);
        assert_eq!(save(cx), "\u{feff}丙\r甲🧪\r\n乙");
        // GPUI restores its transaction caret on redo. Select the moved block
        // again before explicitly moving both lines back.
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range("丙\n".len().."丙\n甲🧪\n乙".len(), cx);
            });
        });
        h.press(cx, "alt-up");
        assert_eq!(save(cx), original);
        assert_eq!(fs::read(&h.paths[1]).unwrap(), b"unrelated\n");
    }

    #[gpui_test_core::test]
    fn move_at_a_document_boundary_falls_back_to_diff_navigation(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"head\nleft\nlast", b"head\nright\nlast");
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(0..0, cx);
            });
        });
        h.press(cx, "alt-up");
        h.assert_text(cx, Side::Left, "head\nleft\nlast");
        h.update(cx, |view, _, cx| {
            assert_eq!(view.selected, Some(0));
            assert!(!view.pane(Side::Left).dirty(cx));
        });
    }

    #[gpui_test_core::test]
    fn comment_shortcuts_match_codemirror_language_fixtures(cx: &mut TestAppContext) {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../tests/fixtures/editor-comments.json"))
                .unwrap();
        for case in cases {
            let field = |key: &str| case[key].as_str().unwrap();
            let before = field("before");
            let selection = field("selection");
            let source = [before, selection, field("after")].concat();
            let h = Harness::open_named(cx, [field("file"), "right.txt"], [source.as_bytes(), b""]);
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    let from = before.len();
                    editor.set_selected_range(from..from + selection.len(), cx);
                });
            });
            let shortcut = match (case["block"].as_bool().unwrap(), MAC) {
                (true, true) => "ctrl-a",
                (true, false) => "alt-a",
                (false, true) => "cmd-/",
                (false, false) => "ctrl-/",
            };
            h.press(cx, shortcut);
            h.assert_text(cx, Side::Left, field("result"));
            h.update(cx, |view, _, cx| {
                assert_eq!(view.pane(Side::Left).dirty(cx), field("result") != source);
            });
            h.press(cx, if MAC { "cmd-z" } else { "ctrl-z" });
            h.assert_text(cx, Side::Left, &source);
            h.update(cx, |view, _, cx| {
                assert_eq!(
                    view.pane(Side::Left).editor.read(cx).selected_range(),
                    before.len()..before.len() + selection.len()
                );
            });
        }
    }

    #[gpui_test_core::test]
    fn macos_line_edit_keys_match_codemirror_in_both_layouts(cx: &mut TestAppContext) {
        type Case = (String, String, [usize; 2], String, usize, bool);
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/editor-caret-keys.json"
        ))
        .unwrap();
        let undo = if MAC { "cmd-z" } else { "ctrl-z" };
        let redo = if MAC { "cmd-shift-z" } else { "ctrl-y" };
        for aligned in [false, true] {
            for (key, text, at, expected, caret, handled) in &cases {
                let other = format!("added\n{text}");
                let h = Harness::open(cx, text.as_bytes(), other.as_bytes());
                let before = Rope::from(text.as_str());
                let [anchor, head] = at.map(|unit| before.utf16_to_byte_idx(unit));
                h.update(cx, |view, window, cx| {
                    super::bind_macos_line_keys(cx);
                    let mut display = view.display;
                    display.align_changes = aligned;
                    view.apply_display(display, window, cx);
                    view.pane(Side::Left).editor.update(cx, |editor, cx| {
                        editor.focus(window, cx);
                        editor.set_selected_range_with_direction(
                            anchor.min(head)..anchor.max(head),
                            head < anchor,
                            cx,
                        );
                    });
                });
                h.frame(cx);
                let selection = |cx: &mut TestAppContext| {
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
                };
                h.press(cx, &key.to_ascii_lowercase());
                h.assert_text(cx, Side::Left, expected);
                let new_head = Rope::from(expected.as_str()).utf16_to_byte_idx(*caret);
                let selected = [if *handled { new_head } else { anchor }, new_head];
                assert_eq!(selection(cx), selected, "{key} in {text:?}");
                if expected != text {
                    h.press(cx, undo);
                    h.assert_text(cx, Side::Left, text);
                    assert_eq!(selection(cx), [anchor, head], "{key} undo");
                    h.press(cx, redo);
                    h.assert_text(cx, Side::Left, expected);
                    assert_eq!(selection(cx), selected, "{key} redo");
                }
                assert_eq!(fs::read(&h.paths[0]).unwrap(), text.as_bytes());
            }
        }
    }

    #[gpui_test_core::test]
    fn macos_line_edit_keys_keep_mixed_endings_and_follow_editor_focus(cx: &mut TestAppContext) {
        let source = "\u{feff}first\r\n甲🧪\r乙\nlast\r\n尾";
        let h = Harness::open(cx, source.as_bytes(), b"other");
        let undo = if MAC { "cmd-z" } else { "ctrl-z" };
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read_to_string(&h.paths[0]).unwrap()
        };
        h.update(cx, |_, _, cx| super::bind_macos_line_keys(cx));
        for (key, at, expected) in [
            (
                "ctrl-t",
                "first\n甲🧪".len(),
                "\u{feff}first\r\n甲\r🧪乙\nlast\r\n尾",
            ),
            (
                "ctrl-k",
                "first\n甲🧪".len(),
                "\u{feff}first\r\n甲🧪乙\nlast\r\n尾",
            ),
            (
                "ctrl-o",
                "first\n甲".len(),
                "\u{feff}first\r\n甲\r\n🧪\r乙\nlast\r\n尾",
            ),
        ] {
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(at..at, cx);
                });
            });
            h.press(cx, key);
            assert_eq!(save(cx), expected, "{key}");
            h.press(cx, undo);
            assert_eq!(save(cx), source, "{key} undo");
        }
        h.update(cx, |view, window, cx| view.find(false, window, cx));
        h.press(cx, "ctrl-k ctrl-o ctrl-t");
        h.assert_text(cx, Side::Left, "first\n甲🧪\n乙\nlast\n尾");
        h.update(cx, |view, window, cx| {
            view.dismiss_search(cx);
            view.toggle_lock(Side::Left, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let at = "first\n甲".len();
                editor.set_selected_range(at..at, cx);
            });
        });
        h.press(cx, "ctrl-k ctrl-o ctrl-t");
        h.assert_text(cx, Side::Left, "first\n甲🧪\n乙\nlast\n尾");
        assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), source);
    }

    #[gpui_test_core::test]
    fn macos_control_a_moves_and_shift_comments_or_extends_to_start(cx: &mut TestAppContext) {
        let text = "first\n  甲🧪";
        let h = Harness::open_named(cx, ["left.rs", "right.txt"], [text.as_bytes(); 2]);
        h.update(cx, |_, _, cx| {
            super::bind_macos_line_keys(cx);
            crate::ui::bind_macos_editor_keys(cx);
        });
        let select = |cx: &mut TestAppContext, side: Side| {
            h.update(cx, |view, window, cx| {
                view.pane(side).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range("first\n  ".len()..text.len(), cx);
                });
            });
        };
        select(cx, Side::Left);
        h.press(cx, "ctrl-a");
        h.assert_text(cx, Side::Left, text);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 6..6);
        });
        select(cx, Side::Left);
        h.press(cx, "ctrl-shift-a");
        h.assert_text(cx, Side::Left, "first\n  /* 甲🧪 */");
        h.press(cx, if MAC { "cmd-z" } else { "ctrl-z" });
        h.assert_text(cx, Side::Left, text);

        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        for side in Side::ALL {
            select(cx, side);
            h.press(cx, "ctrl-shift-a");
            h.assert_text(cx, side, text);
            h.update(cx, |view, _, cx| {
                let state = view.pane(side).editor.read(cx);
                assert_eq!(state.selected_range(), 6..8);
                assert!(state.is_selection_reversed());
            });
        }
    }

    #[gpui_test_core::test]
    fn uncomment_multiline_block_keeps_the_inner_line_endings_when_saved(cx: &mut TestAppContext) {
        let source = "\u{feff}head\r\n/*\n甲\r乙🧪\r\n*/\rtail";
        let h = Harness::open_named(cx, ["a.rs", "b.txt"], [source.as_bytes(), b""]);
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let start = "head\n".len();
                editor.set_selected_range(start..start + "/*\n甲\n乙🧪\n*/".len(), cx);
            });
        });
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read_to_string(&h.paths[0]).unwrap()
        };
        h.press(cx, if MAC { "ctrl-shift-a" } else { "alt-shift-a" });
        let expected = "\u{feff}head\r\n甲\r乙🧪\rtail";
        assert_eq!(save(cx), expected);
        h.press(cx, if MAC { "cmd-z" } else { "ctrl-z" });
        assert_eq!(save(cx), source);
        h.press(cx, if MAC { "cmd-shift-z" } else { "ctrl-y" });
        assert_eq!(save(cx), expected);
    }

    #[gpui_test_core::test]
    fn comment_shortcut_uses_python_for_build_rules_and_shell_for_pkgbuild(
        cx: &mut TestAppContext,
    ) {
        let source = "  target_甲()\n";
        let h = Harness::open_named(cx, ["library.BUILD", "PKGBUILD"], [source.as_bytes(); 2]);
        let comment = if cfg!(target_os = "macos") {
            "cmd-/"
        } else {
            "ctrl-/"
        };
        let undo = if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        };
        for side in Side::ALL {
            h.update(cx, |view, window, cx| {
                view.pane(side).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(2..2, cx);
                });
            });
            h.press(cx, comment);
            h.assert_text(cx, side, "  # target_甲()\n");
            h.press(cx, undo);
            h.assert_text(cx, side, source);
        }
    }

    #[gpui_test_core::test]
    fn comment_shortcuts_use_language_and_keep_mixed_endings_and_locked_panes(
        cx: &mut TestAppContext,
    ) {
        let source = "  甲🧪\r\n    乙\r\n  \n尾";
        let html = "<script>\n  const id = '甲';\n</script>\n<style>\n  a { color: red }\n</style>";
        let h = Harness::open_named(
            cx,
            ["code.RS", "page.html"],
            [source.as_bytes(), html.as_bytes()],
        );
        let comment = if MAC { "cmd-/" } else { "ctrl-/" };
        let block = if MAC { "ctrl-shift-a" } else { "alt-shift-a" };
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let end = "  甲🧪\n    乙\n  \n".len();
                editor.set_selected_range_with_direction(0..end, true, cx);
            });
        });
        h.press(cx, comment);
        h.assert_text(cx, Side::Left, "  // 甲🧪\n  //   乙\n  \n尾");
        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        assert_eq!(
            fs::read_to_string(&h.paths[0]).unwrap(),
            "  // 甲🧪\r\n  //   乙\r\n  \n尾"
        );
        h.update(cx, |view, window, cx| view.edit_action(&Undo, window, cx));
        h.frame(cx);
        h.assert_text(cx, Side::Left, "  甲🧪\n    乙\n  \n尾");
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                let from = "  ".len();
                editor.set_selected_range(from..from + "甲🧪".len(), cx);
            });
        });
        h.press(cx, block);
        h.assert_text(cx, Side::Left, "  /* 甲🧪 */\n    乙\n  \n尾");
        h.press(cx, block);
        h.assert_text(cx, Side::Left, "  甲🧪\n    乙\n  \n尾");
        h.update(cx, |view, window, cx| {
            view.toggle_lock(Side::Left, window, cx);
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let at = html.find("const").unwrap();
                editor.set_selected_range(at..at, cx);
            });
        });
        h.press(cx, comment);
        let commented_script = html.replace("  const", "  // const");
        h.assert_text(cx, Side::Right, &commented_script);
        h.update(cx, |view, _, cx| {
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                let at = commented_script.find("a {").unwrap();
                editor.set_selected_range(at..at, cx);
            });
        });
        h.press(cx, comment);
        h.assert_text(
            cx,
            Side::Right,
            &commented_script.replace("  a { color: red }", "  /* a { color: red } */"),
        );
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        h.press(cx, comment);
        h.assert_text(cx, Side::Left, "  甲🧪\n    乙\n  \n尾");
    }

    #[gpui_test_core::test]
    fn bracket_and_line_shortcuts_keep_all_known_selections(cx: &mut TestAppContext) {
        let text = "[\n [1,\"甲]\"],\n 0,\n\n [\"🧪\",2]\n]";
        let h = Harness::open_named(cx, ["left.json", "right.json"], [text.as_bytes(); 2]);
        let a = text.find("[1").unwrap();
        let b = text.find("[\"🧪").unwrap();
        let word = text.find('0').unwrap();
        let add = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                view.panes[Side::Left.index()].cursors.mark(false);
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(b..b, cx);
                });
                view.add_editor_selection(Side::Left, a..a, cx);
                view.add_editor_selection(Side::Left, word..word + 1, cx);
            });
        };
        let jump = if MAC { "cmd-shift-\\" } else { "ctrl-shift-\\" };
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        for align in [true, false] {
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = align;
                view.apply_display(display, window, cx);
            });
            add(cx);
            h.press(cx, jump);
            h.update(cx, |view, _, cx| {
                let state = view.editor_selection_stamp(Side::Left, cx).unwrap();
                let close_b = text.find("2]").unwrap() + 2;
                let close_a = text.find("\"]").unwrap() + 2;
                assert_eq!(state.selection.range(), close_b..close_b);
                let others: Vec<_> = state
                    .additional
                    .unwrap()
                    .iter()
                    .map(|s| s.range())
                    .collect();
                assert_eq!(others, [close_a..close_a, word..word + 1]);
            });
            h.press(cx, if MAC { "ctrl-l" } else { "alt-l" });
            h.update(cx, |view, _, cx| {
                let state = view.editor_selection_stamp(Side::Left, cx).unwrap();
                // Adjacent selected lines merge. The intervening blank line is excluded.
                assert_eq!(state.selection.range(), 2..word + 3);
                assert_eq!(state.additional.unwrap()[0].range(), b - 1..text.len() - 1);
                assert!(!view.has_unsaved(cx));
            });
            add(cx);
            h.update(cx, |view, window, cx| {
                view.line_command(super::LineCommand::MatchingBracket, window, cx);
                view.add_editor_selection(Side::Left, 0..0, cx);
            });
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                let state = view.editor_selection_stamp(Side::Left, cx).unwrap();
                assert_eq!(state.selection.range(), b..b);
                assert_eq!(state.additional.unwrap().len(), 3);
            });
        }
        h.assert_text(cx, Side::Right, text);
    }

    #[gpui_test_core::test]
    fn bracket_shortcut_reaches_the_last_line_in_large_source_files(cx: &mut TestAppContext) {
        let prefix = "x\n".repeat(99_999);
        let at = prefix.len();
        let source = prefix + r#"(")" x)"#;
        let h = Harness::open_named(
            cx,
            ["left.clj", "right.clj"],
            [source.as_bytes(), source.as_bytes()],
        );
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(at..at, cx);
            });
        });
        let jump = if MAC { "cmd-shift-\\" } else { "ctrl-shift-\\" };
        for expected in [at + 3, at] {
            h.press(cx, jump);
            h.update(cx, |view, _, cx| {
                assert_eq!(
                    view.pane(Side::Left).editor.read(cx).selected_range(),
                    expected..expected
                );
                assert!(!view.has_unsaved(cx));
            });
        }
    }

    #[gpui_test_core::test]
    fn bracket_shortcut_ignores_literals_and_comments_even_without_coloring(
        cx: &mut TestAppContext,
    ) {
        let source = "let x = [\"甲]🧪\", /* ] */ [1]];";
        let h = Harness::open_named(cx, ["a.rs", "b.txt"], [source.as_bytes(), b""]);
        let open = source.find('[').unwrap();
        let after_close = source.rfind(']').unwrap() + 1;
        h.update(cx, |view, window, cx| {
            let display = ccmp_config::native::TextPreferences {
                syntax_highlight: false,
                ..view.display
            };
            view.apply_display(display, window, cx);
            view.toggle_lock(Side::Left, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(open..open, cx);
            });
        });
        let shortcut = if MAC { "cmd-shift-\\" } else { "ctrl-shift-\\" };
        for expected in [after_close, open] {
            h.press(cx, shortcut);
            h.update(cx, |view, _, cx| {
                let pane = view.pane(Side::Left);
                assert_eq!(pane.editor.read(cx).selected_range(), expected..expected);
                assert!(!pane.dirty(cx));
            });
        }
        h.assert_text(cx, Side::Left, source);
    }

    #[gpui_test_core::test]
    fn line_shortcuts_select_and_duplicate_only_the_selected_unicode_rows(cx: &mut TestAppContext) {
        let original = "\u{feff}首\r\n甲🧪\r乙\n尾";
        let h = Harness::open(cx, original.as_bytes(), b"untouched");
        let range = "首\n".len().."首\n甲🧪\n乙\n".len();
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(
                    range.start + "甲".len()..range.end,
                    true,
                    cx,
                );
            });
        });
        h.press(cx, if MAC { "ctrl-l" } else { "alt-l" });
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), range);
            assert!(editor.is_selection_reversed());
            assert!(!view.pane(Side::Left).dirty(cx));
        });
        h.press(cx, "alt-shift-down");
        h.assert_text(cx, Side::Left, "首\n甲🧪\n乙\n甲🧪\n乙\n尾");
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(
                editor.selected_range(),
                range.start + range.len()..range.end + range.len()
            );
            assert!(editor.is_selection_reversed());
        });
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read_to_string(&h.paths[0]).unwrap()
        };
        let after = "\u{feff}首\r\n甲🧪\r乙\r\n甲🧪\r乙\n尾";
        assert_eq!(save(cx), after);
        h.update(cx, |view, window, cx| view.edit_action(&Undo, window, cx));
        h.frame(cx);
        assert_eq!(save(cx), original);
        h.update(cx, |view, window, cx| view.edit_action(&Redo, window, cx));
        h.frame(cx);
        assert_eq!(save(cx), after);
        assert_eq!(fs::read(&h.paths[1]).unwrap(), b"untouched");
    }

    #[gpui_test_core::test]
    fn line_delete_restores_mixed_eol_and_blank_below_leaves_search_and_locks_alone(
        cx: &mut TestAppContext,
    ) {
        let original = "甲\r\n乙\r最后🧪";
        let h = Harness::open(cx, original.as_bytes(), "  右🧪".as_bytes());
        let delete = if MAC { "cmd-shift-k" } else { "ctrl-shift-k" };
        let blank = if MAC { "cmd-enter" } else { "ctrl-enter" };
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let row = "甲\n乙\n".len();
                editor.set_selected_range(row..row, cx);
            });
        });
        h.press(cx, delete);
        h.assert_text(cx, Side::Left, "甲\n乙");
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read_to_string(&h.paths[0]).unwrap()
        };
        assert_eq!(save(cx), "甲\r\n乙");
        h.update(cx, |view, window, cx| view.edit_action(&Undo, window, cx));
        h.frame(cx);
        assert_eq!(save(cx), original);
        h.update(cx, |view, window, cx| {
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(2..2, cx);
            });
            view.toggle_lock(Side::Right, window, cx);
        });
        h.press(cx, blank);
        h.press(cx, "alt-shift-up");
        h.assert_text(cx, Side::Right, "  右🧪");
        h.update(cx, |view, window, cx| {
            view.toggle_lock(Side::Right, window, cx);
            view.open_search(
                crate::search_workspace::SearchScope::Pane(Side::Right),
                false,
                window,
                cx,
            );
        });
        h.press(cx, blank);
        h.assert_text(cx, Side::Right, "  右🧪");
        h.update(cx, |view, window, cx| {
            assert!(view.close_search(window, cx));
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert!(
                view.pane(Side::Right)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        h.press(cx, blank);
        h.assert_text(cx, Side::Right, "  右🧪\n  ");
        h.update(cx, |view, window, cx| view.edit_action(&Undo, window, cx));
        h.frame(cx);
        h.assert_text(cx, Side::Right, "  右🧪");
    }
}

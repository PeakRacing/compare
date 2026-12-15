use gpui_kit::base::GlobalState;

use super::*;
use crate::{delta::same_snapshot, mapped_pointer, ui::Palette};

const DRAG_THRESHOLD: Pixels = px(4.);
const INLINE_EDIT_LIMIT: usize = 64 * 1024;

pub(crate) struct TextDrag {
    source: LineTarget,
    editor: EntityId,
    text: Rope,
    start: Point<Pixels>,
    clicked: usize,
    pointer: Option<Point<Pixels>>,
    copy: bool,
}

struct DropPosition {
    side: Side,
    byte: usize,
    caret: Bounds<Pixels>,
}

fn copy_modifier(modifiers: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.alt
    } else {
        modifiers.control
    }
}

fn moved(start: Point<Pixels>, end: Point<Pixels>) -> bool {
    let distance = end - start;
    distance.x.abs().max(distance.y.abs()) >= DRAG_THRESHOLD
}

fn drop_edit(
    text: &Rope,
    selection: Range<usize>,
    to: usize,
    moving: bool,
    same_document: bool,
) -> Option<LineEdit> {
    let rows = |range: &Range<usize>| {
        text.offset_to_point(range.start).row..text.offset_to_point(range.end).row
    };
    let chosen = rows(&selection);
    if !moving {
        return Some(LineEdit {
            edit: Utf8Edit {
                from: to,
                to,
                insert: text.slice(selection.clone()).to_string(),
            },
            selection: to..to + selection.len(),
            endings: (same_document && !chosen.is_empty()).then_some(LineEndingEdit::Copy {
                source: chosen,
                insert_at: 0,
            }),
        });
    }
    if (selection.start..=selection.end).contains(&to) {
        return None;
    }
    let len = selection.len();
    let (before, after, start) = if to < selection.start {
        (to..selection.start, selection, to)
    } else {
        let start = to - len;
        (selection.clone(), selection.end..to, start)
    };
    let from = before.start;
    let end = after.end;
    let mut insert = String::with_capacity(end - from);
    for range in [&after, &before] {
        for chunk in text.slice(range.clone()).chunks() {
            insert.push_str(chunk);
        }
    }
    Some(LineEdit {
        edit: Utf8Edit {
            from,
            to: end,
            insert,
        },
        selection: start..start + len,
        endings: Some(LineEndingEdit::RotateLeft(rows(&before).len())),
    })
}

impl TextDrag {
    fn source_is_current(&self, view: &Workspace, window: &mut Window, cx: &mut App) -> bool {
        let pane = view.pane(self.source.side);
        let editor = pane.editor.read(cx);
        view.visible
            && view.busy.is_none()
            && pane.editor.entity_id() == self.editor
            && pane.doc.as_ref().map(DocumentVersion::from) == Some(self.source.document)
            && !pane.cursors.may_have_more
            && pane.text_is_committed(cx)
            && same_snapshot(editor.text(), &self.text)
            && editor.selected_range() == self.source.selection
            && editor.is_selection_reversed() == self.source.reversed
            && !geometry::composing(&pane.editor, window, cx)
    }

    fn moving_to(&self, side: Side, copy: bool) -> bool {
        side == self.source.side && !copy
    }
}

impl Workspace {
    pub(crate) fn begin_text_drag(
        &mut self,
        side: Side,
        byte: usize,
        before: bool,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.modifiers;
        if event.click_count != 1
            || modifiers.shift
            || modifiers.platform
            || (cfg!(target_os = "macos") && modifiers.control)
            || (!cfg!(target_os = "macos") && modifiers.alt)
            || self.busy.is_some()
        {
            return false;
        }
        let pane = self.pane(side);
        let Some(doc) = pane.doc.as_ref() else {
            return false;
        };
        let editor = pane.editor.read(cx);
        let selection = editor.selected_range();
        let inside = if before {
            selection.start < byte && byte <= selection.end
        } else {
            selection.contains(&byte)
        };
        if !inside || pane.cursors.may_have_more || !pane.text_is_committed(cx) {
            return false;
        }
        let drag = TextDrag {
            source: LineTarget {
                side,
                document: doc.into(),
                selection,
                reversed: editor.is_selection_reversed(),
            },
            editor: pane.editor.entity_id(),
            text: editor.text().clone(),
            start: event.position,
            clicked: byte,
            pointer: None,
            copy: copy_modifier(modifiers),
        };
        if geometry::composing(&pane.editor, window, cx) {
            return false;
        }
        let editor = pane.editor.clone();
        self.activate_pane(side, cx);
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        self.text_drag = Some(drag);
        GlobalState::suppress_text_selection(cx);
        cx.stop_propagation();
        true
    }

    fn text_drop_position(
        &self,
        at: Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<DropPosition> {
        let projected = self.projected_rows(cx).is_some();
        self.sides().iter().copied().find_map(|side| {
            let pane = self.pane(side);
            let editor = pane.editor.read(cx);
            if pane.doc.is_none()
                || pane.readonly()
                || !pane.text_is_committed(cx)
                || pane.cursors.may_have_more
            {
                return None;
            }
            let (byte, caret) = if projected {
                self.projected_drop_position(side, at, window, cx)?
            } else if editor.input_bounds().contains(&at) {
                let (byte, _) = mapped_pointer::hit(editor, at)?;
                (byte, editor.range_to_bounds(&(byte..byte))?)
            } else {
                return None;
            };
            Some(DropPosition { side, byte, caret })
        })
    }

    pub(crate) fn cancel_text_drag(&mut self, cx: &mut Context<Self>) -> bool {
        if self.text_drag.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    fn finish_text_drag(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.text_drag.take() else {
            return;
        };
        cx.notify();
        if self.focused_editor(window, cx) != Some(drag.source.side)
            || !drag.source_is_current(self, window, cx)
        {
            return;
        }
        if drag.pointer.is_none() && !moved(drag.start, event.position) {
            let editor = self.pane(drag.source.side).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selected_range(drag.clicked..drag.clicked, cx)
            });
            return;
        }
        let Some(drop) = self.text_drop_position(event.position, window, cx) else {
            return;
        };
        let moving = drag.moving_to(drop.side, copy_modifier(event.modifiers));
        if moving && (drag.source.selection.start..=drag.source.selection.end).contains(&drop.byte)
        {
            return;
        }
        self.activate_pane(drop.side, cx);
        let pane = self.pane(drop.side);
        let editor = pane.editor.clone();
        let doc = pane.doc.as_ref().expect("drop target has a document");
        let mixed = doc.mixed_eol;
        let large = drag.source.selection.len() > INLINE_EDIT_LIMIT
            || moving
                && drag.source.selection.end.max(drop.byte)
                    - drag.source.selection.start.min(drop.byte)
                    > INLINE_EDIT_LIMIT
            || mixed && pane.committed.len() > INLINE_EDIT_LIMIT * 2;
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        let Some(target) = self.line_target(drop.side, window, cx) else {
            return;
        };
        let state = self.state.clone();
        let source = drag.text.clone();
        let selection = drag.source.selection.clone();
        let document = target.document;
        let same_document = target.side == drag.source.side;
        let prepare = move || -> Result<_, String> {
            let Some(mut plan) = drop_edit(&source, selection, drop.byte, moving, same_document)
            else {
                return Ok(None);
            };
            let endings = if mixed {
                state.plan_line_edit_endings(document, &plan.edit, plan.endings.take())?
            } else {
                None
            };
            Ok(Some((plan, endings)))
        };
        if !large {
            self.finish_line_edit(target, prepare(), true, Some(false), window, cx);
            return;
        }
        self.busy = Some(Busy::EditingLines);
        let task = cx.background_spawn(async move { prepare() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                cx.notify();
                if this.pane(target.side).editor == editor
                    && this.line_target(target.side, window, cx).as_ref() == Some(&target)
                    && drag.source_is_current(this, window, cx)
                {
                    this.finish_line_edit(target, result, true, Some(false), window, cx);
                }
            });
        })
        .detach();
    }
}

pub(crate) fn register(owner: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    if let Some(view) = owner.upgrade() {
        let view = view.read(cx);
        if let Some(drag) = &view.text_drag
            && let Some(at) = drag.pointer
            && let Some(drop) = view.text_drop_position(at, window, cx)
            && !(drag.moving_to(drop.side, drag.copy)
                && (drag.source.selection.start..=drag.source.selection.end).contains(&drop.byte))
        {
            window.paint_quad(fill(
                Bounds::new(drop.caret.origin, size(px(2.), drop.caret.size.height)),
                Palette::current(cx).teal,
            ));
        }
    }
    let moving = owner.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let Some(view) = moving.upgrade() else { return };
        if view.read(cx).text_drag.is_none() {
            return;
        }
        view.update(cx, |view, cx| {
            if event.pressed_button != Some(MouseButton::Left) {
                view.cancel_text_drag(cx);
                return;
            }
            let drag = view.text_drag.as_mut().expect("checked active gesture");
            if drag.pointer.is_some() || moved(drag.start, event.position) {
                let copy = copy_modifier(event.modifiers);
                if drag.pointer != Some(event.position) || drag.copy != copy {
                    drag.pointer = Some(event.position);
                    drag.copy = copy;
                    cx.notify();
                }
            }
            cx.stop_propagation();
        });
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
            return;
        }
        let Some(view) = owner.upgrade() else { return };
        if view.read(cx).text_drag.is_some() {
            view.update(cx, |view, cx| view.finish_text_drag(event, window, cx));
            cx.stop_propagation();
        }
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext,
        point, px,
    };

    use super::{LineEndingEdit, Rope, drop_edit};
    use crate::{Side, workspace_tests::Harness};

    #[test]
    fn plan_moves_a_selection_toward_the_start_or_copies_it_in_place() {
        let text = Rope::from("one\n二\n🧪 tail");
        let start = "one\n二\n".len();
        let end = start + "🧪".len();
        let left = drop_edit(&text, start..end, 0, true, true).unwrap();
        assert_eq!(left.selection, 0.."🧪".len());
        assert_eq!(left.edit.from..left.edit.to, 0..end);
        assert_eq!(left.edit.insert, "🧪one\n二\n");
        assert!(drop_edit(&text, start..end, end, true, true).is_none());
        let copied = drop_edit(&text, 0..start, end, false, true).unwrap();
        assert_eq!(copied.edit.from..copied.edit.to, end..end);
        assert_eq!(copied.edit.insert, "one\n二\n");
        assert!(
            matches!(copied.endings, Some(LineEndingEdit::Copy { source, insert_at: 0 }) if source == (0..2))
        );
    }

    #[gpui_test_core::test]
    fn text_drag_copies_with_modifier_or_across_panes_and_respects_locks(cx: &mut TestAppContext) {
        let left = "text 源🧪片段 end";
        let right = "target space";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        let range = left.find('源').unwrap()..left.find(" end").unwrap();
        let choose = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(range.clone(), cx);
                });
            });
            h.frame(cx);
        };
        let caret = |cx: &mut TestAppContext, side, byte| {
            h.update(cx, |view, _, cx| {
                let area = view
                    .pane(side)
                    .editor
                    .read(cx)
                    .range_to_bounds(&(byte..byte))
                    .unwrap();
                point(area.left() + px(0.5), area.center().y)
            })
        };
        let mouse = |cx: &mut TestAppContext, from, to, modifier: Modifiers| {
            let mut visual = h.visual(cx);
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                click_count: 1,
                position: from,
                ..Default::default()
            });
            assert!(h.update(cx, |view, _, _| view.text_drag.is_some()));
            visual.simulate_event(MouseMoveEvent {
                pressed_button: Some(MouseButton::Left),
                position: to,
                modifiers: modifier,
                ..Default::default()
            });
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: to,
                modifiers: modifier,
                ..Default::default()
            });
            h.frame(cx);
        };
        let undo = if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        };
        choose(cx);
        let start = caret(cx, Side::Left, range.start + '源'.len_utf8());
        let first = caret(cx, Side::Left, 0);
        mouse(
            cx,
            start,
            first,
            Modifiers {
                control: !cfg!(target_os = "macos"),
                alt: cfg!(target_os = "macos"),
                ..Default::default()
            },
        );
        h.assert_text(cx, Side::Left, "源🧪片段text 源🧪片段 end");
        h.press(cx, undo);
        h.assert_text(cx, Side::Left, left);

        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        choose(cx);
        let start = caret(cx, Side::Left, range.start + '源'.len_utf8());
        let other = caret(cx, Side::Right, "target ".len());
        mouse(cx, start, other, Modifiers::default());
        h.assert_text(cx, Side::Left, left);
        h.assert_text(cx, Side::Right, "target 源🧪片段space");
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, right);
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Right, window, cx));
        choose(cx);
        mouse(cx, start, other, Modifiers::default());
        h.assert_text(cx, Side::Left, left);
        h.assert_text(cx, Side::Right, right);

        h.update(cx, |view, window, cx| view.toggle_lock(Side::Right, window, cx));
        choose(cx);
        let mut visual = h.visual(cx);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            click_count: 1,
            position: start,
            ..Default::default()
        });
        assert!(h.update(cx, |view, _, _| view.text_drag.is_some()));
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
            });
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: other,
            ..Default::default()
        });
        h.assert_text(cx, Side::Left, left);
        h.assert_text(cx, Side::Right, right);
    }
}

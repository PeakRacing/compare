use std::{ops::Range, rc::Rc};

use gpui_kit::{
    component::input::{EditorState, Rope, RopeExt},
    *,
};

use crate::{Side, Workspace, character_delete::pointer_group, delta::same_snapshot, geometry};

#[derive(Clone, Copy)]
pub(super) struct TextHit {
    pub(super) byte: usize,
    // Projected gaps can end a drag at a boundary without selecting a word or line.
    pub(super) row: Option<usize>,
    pub(super) prefer_before: bool,
    pub(super) preceding_wrap_start: Option<usize>,
}

impl TextHit {
    fn mapped(text: &Rope, byte: usize, prefer_before: bool) -> Self {
        Self {
            byte,
            row: Some(text.offset_to_point(byte).row),
            prefer_before,
            preceding_wrap_start: None,
        }
    }

    pub(super) fn wrap_start_at_head(self, range: &Range<usize>, reversed: bool) -> Option<usize> {
        let head = if reversed { range.start } else { range.end };
        self.preceding_wrap_start.filter(|_| self.byte == head)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SelectionUnit {
    Character,
    Word,
    Line,
}

impl SelectionUnit {
    pub(super) fn from_clicks(count: usize) -> Self {
        match count {
            2 => Self::Word,
            3.. => Self::Line,
            _ => Self::Character,
        }
    }

    pub(super) fn range(self, text: &Rope, hit: TextHit, name: &str) -> Range<usize> {
        match (self, hit.row) {
            (Self::Word, Some(_)) => pointer_group(text, hit.byte, hit.prefer_before, name),
            (Self::Line, Some(row)) => text.line_start_offset(row)..text.line_start_offset(row + 1),
            _ => hit.byte..hit.byte,
        }
    }
}

pub(super) enum SelectionAnchor {
    Initial(Range<usize>),
    Extend(usize),
}

impl SelectionAnchor {
    pub(super) fn at_press(editor: &EditorState, target: &Range<usize>, shift: bool) -> Self {
        if shift {
            let range = editor.selected_range();
            Self::Extend(if editor.is_selection_reversed() {
                range.end
            } else {
                range.start
            })
        } else {
            Self::Initial(target.clone())
        }
    }

    pub(super) fn range_to(&self, target: Range<usize>) -> (Range<usize>, bool) {
        match self {
            Self::Initial(start) => (
                start.start.min(target.start)..start.end.max(target.end),
                target.start < start.start,
            ),
            Self::Extend(start) => (
                target.start.min(*start)..target.end.max(*start),
                target.end < *start,
            ),
        }
    }
}

pub(super) struct Gesture {
    pub(super) side: Side,
    editor: EntityId,
    text: Rope,
    name: String,
    unit: SelectionUnit,
    anchor: SelectionAnchor,
    press: Point<Pixels>,
    initial: Range<usize>,
}

// Use the stock editor's painted caret rectangles. Restrict the search to
// visible buffer lines and compare visual rows before x (including soft wraps).
pub(super) fn hit(editor: &EditorState, point: Point<Pixels>) -> Option<(usize, bool)> {
    let area = editor.input_bounds();
    if area.size.width <= px(1.) || area.size.height <= px(1.) {
        return None;
    }
    let x = point.x.clamp(area.left(), area.right() - px(0.5));
    let y = point.y.clamp(area.top(), area.bottom() - px(0.5));
    let rows = editor.visible_row_range()?;
    if rows.is_empty() {
        return None;
    }
    let text = editor.text();
    let last = (rows.end - 1).min(text.lines_len() - 1);
    let start = text.line_start_offset(rows.start.min(last));
    let mut lo = start;
    let mut hi = text.line_end_offset(last);
    while lo < hi {
        let mut mid = lo + (hi - lo) / 2;
        while !text.is_char_boundary(mid) {
            mid -= 1;
        }
        let rect = editor.range_to_bounds(&(mid..mid))?;
        if rect.bottom() <= y || rect.top() <= y && rect.left() <= x {
            lo = mid + text.chars_at(mid).next()?.len_utf8();
        } else {
            hi = mid;
        }
    }
    let right = editor.range_to_bounds(&(lo..lo))?;
    if lo == start {
        return Some((lo, false));
    }
    let left = lo - text.chars_at(lo).reversed().next()?.len_utf8();
    let before = editor.range_to_bounds(&(left..left))?;
    // Crossing a wrap or newline must not select a word on a different row.
    if right.top() > y {
        return Some((if before.bottom() <= y { lo } else { left }, false));
    }
    if before.bottom() <= y {
        return Some((lo, false));
    }
    if x >= right.left() {
        return Some((lo, lo == text.line_end_offset(last)));
    }
    if x - before.left() < right.left() - x {
        Some((left, false))
    } else {
        Some((lo, true))
    }
}

impl Workspace {
    pub(super) fn begin_mapped_selection(
        &mut self,
        side: Side,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unit = SelectionUnit::from_clicks(event.click_count);
        if unit == SelectionUnit::Character
            || event.modifiers.alt
            || event.modifiers.control
            || event.modifiers.platform
        {
            return;
        }
        let pane = self.pane(side);
        let Some(doc) = pane.doc.as_ref() else { return };
        if geometry::composing(&pane.editor, window, cx) {
            return;
        }
        let editor = pane.editor.read(cx);
        if !same_snapshot(editor.text(), &pane.committed) {
            return;
        }
        let Some((at, before)) = hit(editor, event.position) else {
            return;
        };
        let text = editor.text();
        let initial = unit.range(text, TextHit::mapped(text, at, before), &doc.name);
        let anchor = SelectionAnchor::at_press(editor, &initial, event.modifiers.shift);
        let gesture = Rc::new(Gesture {
            side,
            editor: pane.editor.entity_id(),
            text: text.clone(),
            name: doc.name.clone(),
            unit,
            anchor,
            press: event.position,
            initial,
        });
        self.mapped_selection = Some(gesture.clone());
        // Let GPUI initiate its normal selection, focus and autoscroll first.
        cx.defer_in(window, move |view, window, cx| {
            view.apply_mapped_selection(&gesture, gesture.press, window, cx)
        });
    }

    fn apply_mapped_selection(
        &mut self,
        gesture: &Rc<Gesture>,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .mapped_selection
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, gesture))
        {
            return;
        }
        let pane = self.pane(gesture.side);
        let editor = pane.editor.clone();
        if !self.visible
            || self.active != gesture.side
            || editor.entity_id() != gesture.editor
            || !editor.read(cx).focus_handle(cx).is_focused(window)
            || pane.doc.as_ref().is_none_or(|d| d.name != gesture.name)
            || !same_snapshot(editor.read(cx).text(), &gesture.text)
            || geometry::composing(&editor, window, cx)
        {
            self.mapped_selection = None;
            return;
        }
        let target = if pos == gesture.press {
            gesture.initial.clone()
        } else {
            let Some((at, before)) = hit(editor.read(cx), pos) else {
                return;
            };
            gesture.unit.range(
                &gesture.text,
                TextHit::mapped(&gesture.text, at, before),
                &gesture.name,
            )
        };
        let (range, reversed) = gesture.anchor.range_to(target);
        editor.update(cx, |editor, cx| {
            if editor.selected_range() != range
                || (!range.is_empty() && editor.is_selection_reversed() != reversed)
            {
                let scroll = editor.scroll_offset();
                editor.set_selected_range_with_direction(range, reversed, cx);
                editor.set_scroll_offset(scroll, cx);
            }
        });
    }

    pub(super) fn finish_mapped_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(gesture) = self.mapped_selection.take() {
            self.observe_selection(gesture.side, window, cx);
        }
    }
}

// Register on the window so crossing a divider or releasing outside the
// original editor still finishes the gesture on its original document.
pub(super) fn register(owner: WeakEntity<Workspace>, window: &mut Window) {
    let moving = owner.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let Some(view) = moving.upgrade() else { return };
        let Some(gesture) = view.read(cx).mapped_selection.clone() else {
            return;
        };
        let pos = event.position;
        view.update(cx, |view, cx| {
            if event.dragging() {
                cx.defer_in(window, move |view, window, cx| {
                    view.apply_mapped_selection(&gesture, pos, window, cx)
                });
            } else {
                view.finish_mapped_selection(window, cx);
            }
        });
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
            return;
        }
        let Some(view) = owner.upgrade() else { return };
        let Some(gesture) = view.read(cx).mapped_selection.clone() else {
            return;
        };
        view.update(cx, |view, cx| {
            view.apply_mapped_selection(&gesture, event.position, window, cx);
            view.finish_mapped_selection(window, cx);
        });
    });
}

#[cfg(test)]
mod tests {
    use crate::{Side, workspace_tests::Harness};
    use gpui_kit::{
        MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext, point, px,
    };

    #[gpui_test_core::test]
    fn mapped_double_click_selects_language_groups_and_drags_from_the_original_pane(
        cx: &mut TestAppContext,
    ) {
        let left = "<custom-panel>中文👩‍💻</custom-panel>\n<script>let $value = $other</script>\nEOF";
        let right = "alpha-beta\n";
        let h = Harness::open_named(
            cx,
            ["left.html", "right.txt"],
            [left.as_bytes(), right.as_bytes()],
        );
        let pos = |cx: &mut TestAppContext, side: Side, offset| {
            h.update(cx, |v, _, cx| {
                let state = v.pane(side).editor.read(cx);
                let caret = state.range_to_bounds(&(offset..offset)).unwrap();
                point(caret.left() + px(0.5), caret.center().y)
            })
        };
        let selected = |cx: &mut TestAppContext, side: Side| {
            h.update(cx, |v, _, cx| {
                let editor = v.pane(side).editor.read(cx);
                let range = editor.selected_range();
                (
                    editor.text().slice(range).to_string(),
                    editor.is_selection_reversed(),
                )
            })
        };
        let mut mouse = h.visual(cx);
        let down = |m: &mut gpui_kit::VisualTestContext, position| {
            m.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 2,
                ..Default::default()
            })
        };
        let up = |m: &mut gpui_kit::VisualTestContext, position| {
            m.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position,
                ..Default::default()
            })
        };
        for (side, text, needle, expected) in [
            (Side::Left, left, "panel", "custom-panel"),
            (Side::Left, left, "文", "中文"),
            (Side::Left, left, "value", "$value"),
            (Side::Right, right, "beta", "beta"),
            (Side::Left, left, "👩", "👩‍💻</"),
        ] {
            let at = pos(cx, side, text.find(needle).unwrap());
            down(&mut mouse, at);
            up(&mut mouse, at);
            assert_eq!(selected(cx, side).0, expected, "{needle}");
        }
        let start = pos(cx, Side::Left, left.find("other").unwrap());
        let end = pos(cx, Side::Left, left.find("value").unwrap() + 2);
        down(&mut mouse, start);
        mouse.simulate_event(MouseMoveEvent {
            pressed_button: Some(MouseButton::Left),
            position: end,
            ..Default::default()
        });
        up(&mut mouse, end);
        assert_eq!(
            selected(cx, Side::Left),
            ("$value = $other".to_owned(), true)
        );
        let start = pos(cx, Side::Left, left.find("panel").unwrap());
        let across = pos(cx, Side::Right, 2);
        down(&mut mouse, start);
        mouse.simulate_event(MouseMoveEvent {
            pressed_button: Some(MouseButton::Left),
            position: across,
            ..Default::default()
        });
        up(&mut mouse, across);
        assert_eq!(
            selected(cx, Side::Left).0,
            &left[1..left.find('\n').unwrap()]
        );
        assert_eq!(selected(cx, Side::Right).0, "beta");
        h.assert_text(cx, Side::Left, left);
    }
    #[gpui_test_core::test]
    fn mapped_word_selection_uses_wrapped_scrolled_caret_geometry(cx: &mut TestAppContext) {
        let intro = "first\n".repeat(65);
        let line = format!("{}custom-tag=ok", "中 word ".repeat(30));
        let source = format!("{intro}<{line}>\n");
        let h = Harness::open_named(
            cx,
            ["wrapped.html", "right.html"],
            [source.as_bytes(), b"other"],
        );
        h.resize(cx, 630., 600.);
        let byte = source.rfind("tag").unwrap() + 1;
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.wrap = true;
            view.apply_display(display, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                crate::geometry::center_selection(editor, byte..byte, cx)
            });
        });
        for _ in 0..3 {
            h.frame(cx);
        }
        let at = h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            let caret = editor.range_to_bounds(&(byte..byte)).unwrap();
            assert!(editor.input_bounds().contains(&caret.center()));
            let pos = point(caret.left() + px(0.5), caret.center().y);
            assert_eq!(
                super::hit(editor, pos),
                Some((byte, false)),
                "wrapped hit in {:?}",
                editor.visible_row_range()
            );
            pos
        });
        let mut mouse = h.visual(cx);
        mouse.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            click_count: 2,
            ..Default::default()
        });
        mouse.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            ..Default::default()
        });
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(
                editor.text().slice(editor.selected_range()).to_string(),
                "custom-tag"
            );
        });
    }
}

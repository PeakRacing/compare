use ccmp_service::DocumentVersion;
use gpui_kit::{
    base::input::{BufferPoint, MovePageDown, MovePageUp},
    component::input::{EditorState, RopeExt},
    *,
};

use super::{Workspace, geometry};

#[derive(Clone, Copy, PartialEq, Eq, Action)]
#[action(namespace = ccmp_native, no_json)]
pub(super) enum PageMotion {
    Up,
    Down,
    ExtendUp,
    ExtendDown,
}

pub(super) fn bind_keys(cx: &mut App) {
    use PageMotion::*;
    let editor = Some("NativeComparison > (Input && mode == editor)");
    cx.bind_keys([
        KeyBinding::new("pageup", Up, editor),
        KeyBinding::new("pagedown", Down, editor),
        KeyBinding::new("shift-pageup", ExtendUp, editor),
        KeyBinding::new("shift-pagedown", ExtendDown, editor),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("ctrl-up", Up, editor),
        KeyBinding::new("ctrl-down", Down, editor),
        KeyBinding::new("ctrl-shift-up", ExtendUp, editor),
        KeyBinding::new("ctrl-shift-down", ExtendDown, editor),
    ]);
}

impl Workspace {
    pub(super) fn page_motion(
        &mut self,
        motion: PageMotion,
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
        let revision = pane.doc.as_ref().map(DocumentVersion::from);
        let editor = pane.editor.clone();
        let owner = cx.entity().downgrade();
        // The stock move is dispatched to the editor's focus node. Do this
        // after returning from the originating action, so it does not nest
        // another dispatch inside the borrowed workspace's listener.
        window.defer(cx, move |window, cx| {
            let Some(owner) = owner.upgrade() else { return };
            if geometry::composing(&editor, window, cx) {
                return;
            }
            let view = owner.read(cx);
            if view.focused_editor(window, cx) != Some(side)
                || view.pane(side).editor != editor
                || view.pane(side).doc.as_ref().map(DocumentVersion::from) != revision
            {
                return;
            }
            let pane = view.pane(side);
            let multiple = pane.cursors.may_have_more;
            let state = editor.read(cx);
            let forward = matches!(motion, PageMotion::Down | PageMotion::ExtendDown);
            let extend = matches!(motion, PageMotion::ExtendUp | PageMotion::ExtendDown);
            let native: &dyn Action = if forward { &MovePageDown } else { &MovePageUp };
            let focus = state.focus_handle(cx);
            if multiple || !pane.text_is_committed(cx) {
                // Public selection APIs address only the primary selection.
                if !extend {
                    focus.dispatch_action(native, window, cx);
                }
                return;
            }

            let range = state.selected_range();
            if !extend && !range.is_empty() {
                let edge = if forward { range.end } else { range.start };
                editor.update(cx, |state, cx| state.set_selected_range(edge..edge, cx));
                return;
            }

            let previous_head = state.cursor();
            let anchor = if state.is_selection_reversed() {
                range.end
            } else {
                range.start
            };
            let previous_scroll = state.scroll_offset();
            let boundary = page_boundary(state, previous_head, forward);
            // Reuse GPUI's vertical movement for wraps, glyphs and short
            // lines. At the document edge the web editor goes to the actual
            // first or last byte instead of retaining the column.
            if boundary.is_none() {
                focus.dispatch_action(native, window, cx);
                if !extend {
                    return;
                }
            }
            let head = boundary.unwrap_or_else(|| editor.read(cx).cursor());
            if head == previous_head && boundary.is_some() {
                return;
            }
            editor.update(cx, |state, cx| {
                let anchor = if extend { anchor } else { head };
                state.set_selected_range_with_direction(
                    anchor.min(head)..anchor.max(head),
                    head < anchor,
                    cx,
                );
                // Setting a range reveals its anchor in the pinned editor.
                // Reveal the moving head instead, keeping the other pane's
                // normal per-frame scroll synchronization in charge.
                if extend {
                    reveal_head(state, previous_scroll, cx);
                }
            });
        });
    }
}

fn display_row(state: &EditorState, head: usize) -> usize {
    let point = state.text().offset_to_point(head);
    state
        .display_map()
        .buffer_pos_to_display_pos(BufferPoint::new(point.row, point.column))
        .row
}

fn page_boundary(state: &EditorState, head: usize, forward: bool) -> Option<usize> {
    let height = state.line_height().filter(|h| *h > px(0.))?;
    let rows = state.display_map().display_row_count();
    if rows == 0 {
        return None;
    }
    let page = (state.input_bounds().size.height / height).max(1.) as usize;
    let row = display_row(state, head).min(rows - 1);
    if forward && row.saturating_add(page) >= rows {
        Some(state.text().len())
    } else if !forward && row < page {
        Some(0)
    } else {
        None
    }
}

pub(super) fn reveal_head(
    state: &mut EditorState,
    mut scroll: Point<Pixels>,
    cx: &mut Context<EditorState>,
) {
    let Some(height) = state.line_height().filter(|h| *h > px(0.)) else {
        return;
    };
    let row_top = height * display_row(state, state.cursor());
    let viewport = state.input_bounds().size.height;
    let min = -row_top;
    let max = (viewport - row_top - height).max(min);
    scroll.y = scroll.y.clamp(min, max).min(px(0.));
    state.set_scroll_offset(scroll, cx);
}

#[cfg(test)]
mod tests {
    use gpui_kit::{TestAppContext, px};

    use super::display_row;
    use crate::{Side, workspace_tests::Harness};

    #[gpui_test_core::test]
    fn paging_collapses_or_extends_from_the_selection_head_and_scrolls_both_panes(
        cx: &mut TestAppContext,
    ) {
        let line = "az甲🧪bc\n";
        let body = line.repeat(200) + "end🧪";
        let h = Harness::open(cx, body.as_bytes(), body.as_bytes());
        let at = |row: usize| row * line.len() + "az甲".len();
        let anchor = at(70);
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.wrap = false;
            view.apply_display(display, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(at(60)..anchor, cx);
            });
        });
        h.press(cx, "pagedown");
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                anchor..anchor
            );
        });
        h.press(cx, "shift-pageup");
        let (first_head, first_y, second_y) = {
            h.frame(cx);
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                let left = view.pane(Side::Left).editor.read(cx);
                let right = view.pane(Side::Right).editor.read(cx);
                let head = left.cursor();
                assert!(head < anchor);
                assert_eq!(left.selected_range(), head..anchor);
                assert!(left.is_selection_reversed());
                assert!(
                    left.visible_row_range()
                        .unwrap()
                        .contains(&(head / line.len()))
                );
                (head, left.scroll_offset().y, right.scroll_offset().y)
            })
        };
        assert_eq!(first_head % line.len(), "az甲".len());
        assert!(first_y < px(0.) && second_y < px(0.));
        assert!((first_y - second_y).abs() <= px(21.));

        h.press(cx, "shift-pagedown");
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                anchor..anchor
            );
        });
        h.update(cx, |view, window, cx| {
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let end = body.len() - "🧪".len();
                editor.set_selected_range(end..end, cx);
            });
            view.toggle_lock(Side::Right, window, cx);
        });
        h.press(cx, "shift-pagedown");
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Right);
            assert_eq!(
                pane.editor.read(cx).selected_range(),
                body.len() - 4..body.len()
            );
            assert!(!pane.dirty(cx));
        });
        h.assert_text(cx, Side::Left, &body);
        h.assert_text(cx, Side::Right, &body);
    }

    #[gpui_test_core::test]
    fn shift_page_crosses_wrapped_display_rows_inside_one_logical_line(cx: &mut TestAppContext) {
        let line = "ab 甲🧪 word ".repeat(400);
        let h = Harness::open(cx, line.as_bytes(), b"unchanged");
        h.resize(cx, 770., 490.);
        let anchor = "ab ".len();
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.wrap = true;
            view.apply_display(display, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(anchor..anchor, cx);
            });
        });
        h.press(cx, "shift-pagedown");
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            let e = view.pane(Side::Left).editor.read(cx);
            let head = e.cursor();
            assert!(head > anchor && head < line.len());
            assert!(line.is_char_boundary(head));
            assert_eq!(e.selected_range(), anchor..head);
            assert!(display_row(e, head) > 1);
            assert!(e.scroll_offset().y < px(0.));
        });
        h.press(cx, "shift-pageup");
        h.update(cx, |view, _, cx| {
            let e = view.pane(Side::Left).editor.read(cx);
            assert_eq!(display_row(e, e.cursor()), 0);
            assert!(e.selected_range().contains(&anchor) || e.selected_range().end == anchor);
        });
    }
}

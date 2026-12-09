//! Pointer selection uses the displayed geometry and the native editor's
//! selection API. A drag owns one pane and one committed document snapshot.

use std::{ops::Range, sync::Arc};

use gpui_kit::{
    base::{
        GlobalState,
        input::{DisplayPoint, MoveEnd, SelectToEndOfLine},
    },
    component::input::{EditorState, Rope, RopeExt},
    *,
};

use crate::{
    ComparisonRevision, Side, Workspace, delta,
    geometry::ProjectedViewport,
    mapped_pointer::{SelectionAnchor, SelectionUnit, TextHit},
};

use super::{Frame, PaneCoordinates, Rows};

#[derive(Default)]
pub(super) struct Pointer {
    drag: Option<Drag>,
    // Releasing the button can move the caret to the boundary of a gap that
    // is still off-screen. Leave the viewport where the pointer put it.
    suppress_follow: bool,
}

impl Pointer {
    pub(super) fn owns(&self, side: Side) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.side == side)
    }
}

struct Drag {
    side: Side,
    editor: EntityId,
    revision: ComparisonRevision,
    text: Rope,
    anchor: SelectionAnchor,
    unit: SelectionUnit,
    position: Point<Pixels>,
    ends_at_wrap: bool,
    pending: bool,
}

fn valid_point(at: Point<Pixels>) -> bool {
    at.x.as_f32().is_finite() && at.y.as_f32().is_finite()
}

impl Frame {
    pub(super) fn text_hit(&self, side: Side, at: Point<Pixels>) -> Option<TextHit> {
        self.hit_at(side, at, false)
    }

    fn hit_at(&self, side: Side, at: Point<Pixels>, remember_affinity: bool) -> Option<TextHit> {
        if !valid_point(at) || !self.view.bounds.contains(&at) || at.y >= self.view.bounds.bottom()
        {
            return None;
        }
        let visual = self.view.row_at(at.y);
        let native = self.rows.logical(side.index(), visual)?;
        let part = self.fragment(native)?;
        let geometry = self.text_geometry(part)?;
        #[cfg(windows)]
        let index = if remember_affinity && let Some(row) = self.bidi.get(&native) {
            row.pointer_index(at)?
        } else {
            geometry.index(at)
        };
        #[cfg(not(windows))]
        let index = {
            let _ = remember_affinity;
            geometry.index(at)
        };
        let local = index.min(part.bytes.len());
        let byte = part.bytes.start + local;
        self.text.is_char_boundary(byte).then(|| TextHit {
            byte,
            row: Some(part.logical_line),
            prefer_before: local == part.bytes.len() || at.x < geometry.position(local).x,
            // Interior wraps share their text end with the next display row.
            // The final fragment instead selects through the line separator.
            preceding_wrap_start: (self.wrapped
                && byte == part.bytes.end
                && byte == part.select_to
                && part.bytes.start < byte
                && byte < self.text.len())
            .then_some(part.bytes.start),
        })
    }

    fn drag_hit(
        &self,
        side: Side,
        editor: &EditorState,
        position: Point<Pixels>,
    ) -> Option<TextHit> {
        if !valid_point(position) {
            return None;
        }
        let bounds = self.view.bounds;
        let point = point(
            position.x.clamp(
                bounds.left(),
                bounds.right() - px(0.5).min(bounds.size.width / 2.),
            ),
            position.y.clamp(
                bounds.top(),
                bounds.bottom() - px(0.5).min(bounds.size.height / 2.),
            ),
        );
        if let Some(hit) = self.hit_at(side, point, true) {
            return Some(hit);
        }
        let visual = self.view.row_at(point.y);
        if self.rows.logical(side.index(), visual).is_some() {
            // A real row with missing geometry has no trustworthy position.
            return None;
        }
        let byte = self
            .rows
            .following_line(side.index(), visual)
            .map_or(self.text.len(), |next| {
                if self.wrapped {
                    let at = editor
                        .display_map()
                        .display_pos_to_buffer_pos(DisplayPoint::new(next, 0));
                    self.text.line_start_offset(at.line) + at.col
                } else {
                    self.text.line_start_offset(next)
                }
            });
        self.text.is_char_boundary(byte).then_some(TextHit {
            byte,
            row: None,
            prefer_before: false,
            preceding_wrap_start: None,
        })
    }
}

fn set_selection(
    editor: &Entity<EditorState>,
    range: Range<usize>,
    reversed: bool,
    wrap_start: Option<usize>,
    force: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let matches = |state: &EditorState| {
        state.selected_range() == range
            && (range.is_empty() || state.is_selection_reversed() == reversed)
    };
    let state = editor.read(cx);
    if !force && matches(state) {
        return false;
    }
    let scroll = state.scroll_offset();
    if let Some(start) = wrap_start {
        // Byte ranges place a boundary at the start of the continuation.
        // The editor's End actions retain the row when approaching it from
        // within the preceding fragment. Keep the original selection anchor.
        let focus = state.focus_handle(cx);
        let anchor = if range.is_empty() {
            start
        } else if reversed {
            range.end
        } else {
            range.start
        };
        editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(
                anchor.min(start)..anchor.max(start),
                start < anchor,
                cx,
            );
        });
        let action: &dyn Action = if range.is_empty() {
            &MoveEnd
        } else {
            &SelectToEndOfLine
        };
        focus.dispatch_action(action, window, cx);
    }
    editor.update(cx, |state, cx| {
        if wrap_start.is_none() || !matches(state) {
            // A layout transition can make the native navigation unavailable.
            // Keep the exact clicked range even in that case.
            state.set_selected_range_with_direction(range.clone(), reversed, cx);
        }
        // The native editor stays in sync with the projection's scroll.
        // A pointer just outside its viewport must not scroll its anchor back into view.
        state.set_scroll_offset(scroll, cx);
    });
    true
}

impl Workspace {
    fn projected_pointer_target(
        &self,
        coordinates: &PaneCoordinates,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(ComparisonRevision, Entity<EditorState>, TextHit)> {
        let side = coordinates.side;
        let revision = self.comparison_revision()?;
        let rows = self
            .projected_rows(cx)
            .filter(|rows| Arc::ptr_eq(rows, &coordinates.rows))?;
        let editor = self.pane(side).editor.clone();
        if crate::geometry::composing(&editor, window, cx) {
            return None;
        }
        let state = editor.read(cx);
        if !delta::same_snapshot(state.text(), &self.pane(side).committed) {
            return None;
        }
        let hit = coordinates.read(state, window, |frame| {
            // The display may have moved between the rendered target and this callback.
            let top = self.projected_tops(&rows, cx)[side.index()];
            (frame.view.top
                == ProjectedViewport::new(
                    frame.view.bounds,
                    top,
                    frame.view.line_height,
                    rows.display_len(side.index()),
                )
                .top)
                .then(|| frame.hit_at(side, position, true))
                .flatten()
        })??;
        Some((revision, editor, hit))
    }

    pub(super) fn begin_projected_pointer(
        &mut self,
        coordinates: &PaneCoordinates,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        GlobalState::suppress_text_selection(cx);
        let side = coordinates.side;
        let Some((revision, editor, hit)) =
            self.projected_pointer_target(coordinates, event.position, window, cx)
        else {
            return;
        };
        if self.begin_text_drag(side, hit.byte, hit.prefer_before, event, window, cx) {
            return;
        }
        let state = editor.read(cx);
        let unit = SelectionUnit::from_clicks(event.click_count);
        let text = state.text().clone();
        let name = self
            .pane(side)
            .doc
            .as_ref()
            .map_or("", |doc| doc.name.as_str());
        let target = unit.range(&text, hit, name);
        let anchor = SelectionAnchor::at_press(state, &target, event.modifiers.shift);
        self.reset_occurrences(Some(side));
        self.active = side;
        editor.update(cx, |state, cx| state.focus(window, cx));
        if event.modifiers.alt {
            self.add_editor_selection(side, hit.byte..hit.byte, cx);
        } else {
            let (range, reversed) = anchor.range_to(target);
            let wrap_start = hit.wrap_start_at_head(&range, reversed);
            self.alignment.pointer.drag = Some(Drag {
                side,
                editor: editor.entity_id(),
                revision,
                text,
                anchor,
                unit,
                position: event.position,
                ends_at_wrap: wrap_start.is_some(),
                pending: false,
            });
            self.panes[side.index()].cursors.mark(false);
            self.alignment.pointer.suppress_follow |=
                set_selection(&editor, range, reversed, wrap_start, true, window, cx);
        }
        cx.stop_propagation();
        self.queue_frame(window, cx);
        cx.notify();
    }

    pub(super) fn open_projected_pointer_menu(
        &mut self,
        coordinates: &PaneCoordinates,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        GlobalState::suppress_text_selection(cx);
        if self.alignment.scroll_pending() {
            return;
        }
        let Some((_, editor, hit)) =
            self.projected_pointer_target(coordinates, event.position, window, cx)
        else {
            return;
        };
        let side = coordinates.side;
        let within_selection = editor.read(cx).selected_range().contains(&hit.byte);
        self.reset_occurrences(Some(side));
        editor.update(cx, |state, cx| state.focus(window, cx));
        if !within_selection {
            self.panes[side.index()].cursors.mark(false);
            self.alignment.pointer.suppress_follow |= set_selection(
                &editor,
                hit.byte..hit.byte,
                false,
                hit.preceding_wrap_start,
                true,
                window,
                cx,
            );
        }
        cx.stop_propagation();
        self.show_editor_menu(side, event.position, window, cx);
        self.queue_frame(window, cx);
    }

    /// Finish the selection history entry when a gesture ends. Only the final
    /// selection, rather than every mouse sample, belongs in that history.
    pub(crate) fn finish_projected_pointer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(drag) = self.alignment.pointer.drag.take() {
            self.observe_selection(drag.side, window, cx);
        }
    }

    fn extend_projected_pointer(
        &mut self,
        drag: &mut Drag,
        rows: &Arc<Rows>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ProjectedViewport> {
        let editor = self.pane(drag.side).editor.clone();
        let state = editor.read(cx);
        if self.active != drag.side
            || editor.entity_id() != drag.editor
            || self.comparison_revision() != Some(drag.revision)
            || !delta::same_snapshot(&drag.text, state.text())
            || !state.focus_handle(cx).is_focused(window)
        {
            return None;
        }
        let coordinates = self.pane_coordinates(drag.side, rows.clone());
        let (hit, viewport) = coordinates.read(state, window, |frame| {
            (frame.drag_hit(drag.side, state, drag.position), frame.view)
        })?;
        if let Some(hit) = hit {
            let name = self
                .pane(drag.side)
                .doc
                .as_ref()
                .map_or("", |doc| doc.name.as_str());
            let (range, reversed) = drag.anchor.range_to(drag.unit.range(&drag.text, hit, name));
            let wrap_start = hit.wrap_start_at_head(&range, reversed);
            let ends_at_wrap = wrap_start.is_some();
            self.alignment.pointer.suppress_follow |= set_selection(
                &editor,
                range,
                reversed,
                wrap_start,
                ends_at_wrap != drag.ends_at_wrap,
                window,
                cx,
            );
            drag.ends_at_wrap = ends_at_wrap;
        }
        Some(viewport)
    }

    pub(crate) fn advance_projected_pointer(
        &mut self,
        rows: &Arc<Rows>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let suppress = std::mem::take(&mut self.alignment.pointer.suppress_follow);
        let Some(drag) = self.alignment.pointer.drag.as_ref() else {
            return suppress;
        };
        if !drag.pending {
            return true;
        }
        let mut drag = self.alignment.pointer.drag.take().unwrap();
        if let Some(view) = self.extend_projected_pointer(&mut drag, rows, window, cx) {
            let over = if drag.position.y < view.bounds.top() {
                view.bounds.top() - drag.position.y
            } else {
                (view.bounds.bottom() - drag.position.y).min(px(0.))
            };
            let sync_scroll = self.sync_scroll();
            let end = if sync_scroll && !rows.independent {
                self.sides()
                    .iter()
                    .map(|&side| self.projected_viewport(side, f64::MAX, rows, cx).top)
                    .fold(f64::INFINITY, f64::min)
            } else {
                (rows.display_len(drag.side.index()) as f64 - view.page()).max(0.)
            };
            let can_scroll = (over > px(0.) && view.top > 0.) || (over < px(0.) && view.top < end);
            drag.pending = can_scroll;
            if can_scroll {
                let lines = (over / view.line_height).abs().clamp(0.25, 3.);
                let queue = &self.alignment.scroll.queue;
                let mut next = queue.get();
                next.add_wheel(
                    drag.side,
                    sync_scroll,
                    point(px(0.), view.line_height * lines * over.as_f32().signum()),
                );
                queue.set(next);
                self.queue_frame(window, cx);
            }
            self.alignment.pointer.drag = Some(drag);
        } else {
            self.observe_selection(drag.side, window, cx);
        }
        true
    }
}

/// The capture listeners keep a drag bound to its original pane even after
/// it leaves that pane. Idle moves only check whether a gesture exists.
pub(super) fn register(owner: WeakEntity<Workspace>, window: &mut Window) {
    let moving = owner.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let Some(view) = moving
            .upgrade()
            .filter(|view| view.read(cx).alignment.pointer.drag.is_some())
        else {
            return;
        };
        view.update(cx, |view, cx| {
            if !event.dragging() || !valid_point(event.position) {
                view.finish_projected_pointer(window, cx);
            } else {
                let drag = view.alignment.pointer.drag.as_mut().unwrap();
                drag.position = event.position;
                drag.pending = true;
                view.queue_frame(window, cx);
                cx.stop_propagation();
            }
        });
    });
    let release = owner.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
            return;
        }
        let Some(view) = release
            .upgrade()
            .filter(|view| view.read(cx).alignment.pointer.drag.is_some())
        else {
            return;
        };
        view.update(cx, |view, cx| {
            let mut drag = view.alignment.pointer.drag.take().unwrap();
            if (drag.pending || drag.position != event.position)
                && let Some(rows) = view.projected_rows(cx)
            {
                drag.position = event.position;
                view.extend_projected_pointer(&mut drag, &rows, window, cx);
            }
            view.observe_selection(drag.side, window, cx);
            view.queue_frame(window, cx);
            cx.notify();
        });
        cx.stop_propagation();
    });
    window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && let Some(view) = owner
                .upgrade()
                .filter(|view| view.read(cx).alignment.pointer.drag.is_some())
        {
            view.update(cx, |view, cx| view.finish_projected_pointer(window, cx));
        }
    });
}

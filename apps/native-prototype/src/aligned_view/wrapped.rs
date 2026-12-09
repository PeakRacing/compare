//! Build a display-row alignment from the native editor's cached wrap maps.
//! No glyph layout or document traversal is needed for runs of short lines.

use std::sync::Arc;

use gpui_kit::{
    Context, Pixels, Window,
    base::input::BufferPoint,
    component::input::{EditorState, Rope},
    px,
};

use super::{Rows, Side, Workspace, delta};
use crate::alignment_rows::WrapExpansion;

const SPAN_CHECKS_PER_FRAME: usize = 128;

#[derive(Clone)]
pub(super) struct PaneWrap {
    text: Rope,
    width: Pixels,
    text_width: Pixels,
    pub(super) rows: usize,
}

impl PaneWrap {
    fn capture(editor: &EditorState) -> Option<Self> {
        let map = editor.display_map();
        let text_width = editor.text_bounds()?.size.width;
        let width = editor.input_bounds().size.width;
        let rows = map.display_row_count();
        (width > px(0.)
            && text_width > px(0.)
            && rows > 0
            && map.folded_ranges().is_empty()
            && delta::same_snapshot(map.text(), editor.text()))
        .then(|| Self {
            text: editor.text().clone(),
            width,
            text_width,
            rows,
        })
    }

    pub(super) fn matches(&self, editor: &EditorState) -> bool {
        let map = editor.display_map();
        self.width == editor.input_bounds().size.width
            && editor
                .text_bounds()
                .is_some_and(|b| b.size.width == self.text_width)
            && self.rows == map.display_row_count()
            && map.folded_ranges().is_empty()
            && delta::same_snapshot(&self.text, editor.text())
            && delta::same_snapshot(&self.text, map.text())
    }
}

pub(super) struct WrapPlan {
    source: Arc<Rows>,
    panes: [Option<PaneWrap>; 3],
    scale: f32,
    state: PlanState,
}

enum PlanState {
    Building(WrapExpansion<3>),
    Ready(Arc<Rows>),
    Unavailable,
}

impl WrapPlan {
    pub(super) fn ready(&self, source: &Arc<Rows>) -> Option<&Arc<Rows>> {
        if !Arc::ptr_eq(&self.source, source) {
            return None;
        }
        match &self.state {
            PlanState::Ready(rows) => Some(rows),
            _ => None,
        }
    }

    pub(super) fn pane(&self, side: Side) -> Option<(&PaneWrap, f32)> {
        self.panes[side.index()]
            .as_ref()
            .map(|shape| (shape, self.scale))
    }

    fn capture(source: Arc<Rows>, editors: &[Option<&EditorState>; 3], scale: f32) -> Option<Self> {
        let panes = editors.map(|editor| editor.and_then(PaneWrap::capture));
        if editors
            .iter()
            .zip(&panes)
            .any(|(editor, pane)| editor.is_some() != pane.is_some())
        {
            return None;
        }
        let counts = panes
            .each_ref()
            .map(|shape| shape.as_ref().map_or(0, |shape| shape.rows));
        let state = if (0..3).all(|i| counts[i] == source.line_count(i)) {
            PlanState::Ready(source.clone())
        } else {
            PlanState::Building(WrapExpansion::new(source.clone(), counts))
        };
        Some(Self {
            source,
            panes,
            scale,
            state,
        })
    }

    fn matches(&self, source: &Arc<Rows>, editors: &[Option<&EditorState>; 3], scale: f32) -> bool {
        Arc::ptr_eq(&self.source, source)
            && scale == self.scale
            && editors
                .iter()
                .zip(&self.panes)
                .all(|(editor, pane)| match (editor, pane) {
                    (Some(editor), Some(pane)) => pane.matches(editor),
                    (None, None) => true,
                    _ => false,
                })
    }

    fn advance(&mut self, editors: &[Option<&EditorState>; 3]) -> bool {
        let PlanState::Building(builder) = &mut self.state else {
            return false;
        };
        let done = builder.advance(SPAN_CHECKS_PER_FRAME, |lane, line| {
            let Some(editor) = editors[lane] else {
                return (line == 0).then_some(0);
            };
            let map = editor.display_map();
            let line_count = self.source.line_count(lane);
            if line == line_count {
                return Some(map.display_row_count());
            }
            // Column zero uses the cached wrap prefix. Querying a line's
            // entire display range would walk all its continuation rows.
            (line < line_count)
                .then(|| map.buffer_pos_to_display_pos(BufferPoint::new(line, 0)).row)
        });
        if done == Some(false) {
            return true;
        }
        let pending = std::mem::replace(&mut self.state, PlanState::Unavailable);
        if done == Some(true)
            && let PlanState::Building(builder) = pending
        {
            self.state = PlanState::Ready(Arc::new(builder.finish()));
        }
        false
    }
}

impl Workspace {
    pub(crate) fn prepare_alignment_wrapping(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.display.wrap {
            return;
        }
        let Some(source) = self.logical_projection(cx) else {
            return;
        };
        let editors =
            Side::STORAGE.map(|side| self.panes.get(side.index()).map(|p| p.editor.read(cx)));
        let scale = window.scale_factor();
        let old = self.alignment.wrapped.as_ref();
        let had_plan = old.is_some();
        let changed = old.is_none_or(|plan| !plan.matches(&source, &editors, scale));
        if changed {
            self.alignment.wrapped = WrapPlan::capture(source, &editors, scale);
            self.alignment.invalidate_frames();
        }
        if let Some(plan) = &mut self.alignment.wrapped {
            let building = matches!(plan.state, PlanState::Building(_));
            if plan.advance(&editors) {
                self.queue_frame(window, cx);
            } else if changed || building {
                cx.notify();
            }
        } else if had_plan {
            cx.notify();
        }
    }
}

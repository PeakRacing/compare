//! GPUI scrollbars over the comparison's display rows. The scrollbar handle
//! queues positions and the workspace still applies scroll once per frame.

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::{
    base::{Scrollbar, ScrollbarAxis, ScrollbarHandle, ScrollbarMode},
    *,
};

use super::{PaneCoordinates, Rows, Side, Workspace, geometry::ProjectedViewport};
use crate::ui::Palette;

const TRACK: Pixels = px(12.);
const MIN_THUMB: Pixels = px(26.);

pub(crate) type MeasuredScrollWidth = Rc<Cell<Pixels>>;

#[derive(Clone, Copy)]
struct BarStamp {
    rows: usize,
    window: Size<Pixels>,
    scale: f32,
}

impl BarStamp {
    fn new(rows: &Arc<Rows>, window: &Window) -> Self {
        Self {
            rows: Arc::as_ptr(rows) as usize,
            window: window.viewport_size(),
            scale: window.scale_factor(),
        }
    }

    fn current(self, rows: &Rows, window: &Window) -> bool {
        std::ptr::from_ref(rows) as usize == self.rows
            && window.viewport_size() == self.window
            && window.scale_factor() == self.scale
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Request {
    pub(super) delta: Point<Pixels>,
    // An absolute axis replaces earlier wheel input on that axis. Wheel
    // events that arrive afterward continue from the requested position.
    x: Option<(Pixels, BarStamp)>,
    y: Option<(f64, BarStamp)>,
}

impl Request {
    pub(super) fn vertical(self, rows: &Rows, window: &Window, view: ProjectedViewport) -> f64 {
        let top = self
            .y
            .filter(|(_, stamp)| stamp.current(rows, window))
            .map_or(view.top, |(top, _)| top);
        top - f64::from(self.delta.y / view.line_height)
    }

    pub(super) fn horizontal(self, rows: &Rows, window: &Window, before: Pixels) -> Pixels {
        let x = self
            .x
            .filter(|(_, stamp)| stamp.current(rows, window))
            .map_or(before, |(x, _)| x);
        (x + self.delta.x).min(px(0.))
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct ScrollQueue {
    pub(super) lanes: [Request; 3],
    pub(super) driver: Option<Side>,
}

impl ScrollQueue {
    pub(super) fn index(side: Side, sync: bool) -> usize {
        if sync { 0 } else { side.index() }
    }

    pub(super) fn add_wheel(&mut self, side: Side, sync: bool, delta: Point<Pixels>) {
        let lane = &mut self.lanes[Self::index(side, sync)];
        lane.delta = lane.delta + delta;
        self.driver = Some(side);
    }

    pub(super) fn reveal(
        &mut self,
        side: Side,
        sync: bool,
        top: f64,
        rows: &Arc<Rows>,
        window: &Window,
    ) {
        let lane = &mut self.lanes[Self::index(side, sync)];
        lane.y = Some((top, BarStamp::new(rows, window)));
        lane.delta.y = px(0.);
        self.driver = Some(side);
    }
}

#[derive(Clone)]
struct BarHandle {
    side: Side,
    sync: bool,
    view: ProjectedViewport,
    content: Size<Pixels>,
    actual_x: Pixels,
    last_row: f64,
    stamp: BarStamp,
    queue: Rc<Cell<ScrollQueue>>,
}

impl BarHandle {
    fn vertical_extent(&self) -> Pixels {
        (self.content.height - self.view.bounds.size.height).max(px(0.))
    }

    fn horizontal_extent(&self) -> Pixels {
        (self.content.width - self.view.bounds.size.width).max(px(0.))
    }
}

impl ScrollbarHandle for BarHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.view.bounds
    }

    fn content_size(&self) -> Size<Pixels> {
        self.content
    }

    fn offset(&self) -> Point<Pixels> {
        let q = self.queue.get();
        let entry = q.lanes[ScrollQueue::index(self.side, self.sync)];
        let row = entry.y.map_or(self.view.top, |(row, _)| row);
        let frac = if self.last_row > 0. {
            (row / self.last_row).clamp(0., 1.)
        } else {
            0.
        };
        let x = entry.x.map_or(self.actual_x, |(x, _)| x);
        point(
            x.clamp(-self.horizontal_extent(), px(0.)),
            self.vertical_extent() * -(frac as f32),
        )
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let before = self.offset();
        let mut q = self.queue.get();
        let entry = &mut q.lanes[ScrollQueue::index(self.side, self.sync)];
        let mut moved = false;
        if offset.y != before.y && offset.y.as_f32().is_finite() && self.vertical_extent() > px(0.)
        {
            let ratio = f64::from((-offset.y / self.vertical_extent()).clamp(0., 1.));
            entry.y = Some((self.last_row * ratio, self.stamp));
            entry.delta.y = px(0.);
            moved = true;
        }
        if offset.x != before.x
            && offset.x.as_f32().is_finite()
            && self.horizontal_extent() > px(0.)
        {
            entry.x = Some((
                offset.x.clamp(-self.horizontal_extent(), px(0.)),
                self.stamp,
            ));
            entry.delta.x = px(0.);
            moved = true;
        }
        if moved {
            q.driver = Some(self.side);
            self.queue.set(q);
        }
    }
}

impl Workspace {
    pub(crate) fn prepare_projected_scroll_measuring(&mut self, cx: &mut Context<Self>) {
        // Keep the measurement through a pending comparison. Once the new
        // layout is known to have no gaps, leave the normal scrollbar alone.
        let projected = self
            .alignment
            .result
            .as_ref()
            .map_or(self.alignment.measuring_scroll, |(_, rows)| {
                rows.as_ref().is_some_and(|rows| self.render_rows(rows))
            });
        let measure = self.wants_text_projection() && !self.display.wrap && projected;
        if self.alignment.measuring_scroll == measure {
            return;
        }
        self.alignment.measuring_scroll = measure;
        if !measure {
            for pane in &mut self.panes {
                if pane.measured_scroll_width.take().is_some() {
                    pane.editor.update(cx, |state, cx| {
                        state.set_scrollbar_renderer(None);
                        cx.notify();
                    });
                }
            }
            return;
        }
        for pane in &mut self.panes {
            if pane.measured_scroll_width.is_some() {
                continue;
            }
            let width = Rc::new(Cell::new(px(0.)));
            pane.measured_scroll_width = Some(width.clone());
            pane.editor.update(cx, |state, cx| {
                state.set_scrollbar_renderer(Some(Rc::new(move |context, _, _| {
                    let measurable =
                        context.content_size().width - context.viewport_bounds().size.width;
                    width.set(measurable.max(px(0.)));
                    Scrollbar::new(&context)
                        .axis(context.axis())
                        .into_any_element()
                })));
                cx.notify();
            });
        }
    }

    pub(super) fn render_projected_scrollbar(
        &self,
        coords: PaneCoordinates,
        p: Palette,
    ) -> Canvas<Option<AnyElement>> {
        let side = coords.side;
        let queue = self.alignment.scroll.queue.clone();
        let measured_width = self.pane(side).measured_scroll_width.clone();
        let sync = self.sync_scroll();
        canvas(
            move |_, window, cx| {
                let (view, x) = {
                    let slot = coords.slot.borrow();
                    let frame = slot
                        .as_ref()
                        .filter(|f| Arc::ptr_eq(&f.rows, &coords.rows))?;
                    (frame.view, frame.native_x)
                };
                let width = if coords.wrap.is_some() {
                    px(0.)
                } else {
                    measured_width.as_ref().map_or(px(0.), |width| width.get())
                };
                let all_rows = coords.rows.display_len(coords.side.index()) as f64;
                let last_row = (all_rows - view.page()).max(0.);
                let bar = BarHandle {
                    side,
                    sync,
                    view,
                    content: size(
                        view.bounds.size.width + width,
                        px((all_rows * f64::from(view.line_height.as_f32())) as f32),
                    ),
                    actual_x: x,
                    last_row,
                    stamp: BarStamp::new(&coords.rows, window),
                    queue,
                };
                let axis = if coords.wrap.is_some() {
                    ScrollbarAxis::Vertical
                } else {
                    ScrollbarAxis::Both
                };
                let mut element = Scrollbar::new(&bar)
                    .id(("aligned-scrollbar", side.index()))
                    .mode(ScrollbarMode::Always)
                    .axis(axis)
                    .styles(|s| {
                        s.track(|s| s.width(TRACK).bg(p.inset.opacity(0.65).into()))
                            .thumb(|s| {
                                s.width(px(7.))
                                    .radius(px(4.))
                                    .min_length(MIN_THUMB)
                                    .inset(px(2.))
                                    .bg(p.muted.opacity(0.58))
                            })
                            .thumb_hover(|s| s.bg(p.teal.opacity(0.75)))
                            .thumb_active(|s| s.bg(p.teal))
                    })
                    .into_any_element();
                element.prepaint_as_root(view.bounds.origin, view.bounds.size.into(), window, cx);
                Some(element)
            },
            |_, bar, window, cx| {
                if let Some(mut bar) = bar {
                    bar.paint(window, cx);
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

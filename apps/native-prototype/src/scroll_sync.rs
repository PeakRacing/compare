use std::{cell::Cell, rc::Rc};

use ccmp_service::map_triple_line;
use gpui_kit::*;

use crate::{Side, Workspace, geometry};

const MOTION: Pixels = px(0.25);

#[derive(Clone, Copy, Default)]
enum Echo {
    #[default]
    None,
    PendingLayout,
    Painted(Point<Pixels>),
}

#[derive(Default)]
pub(super) struct ScrollSync {
    previous: [Point<Pixels>; 3],
    echoes: Rc<Cell<[Echo; 3]>>,
    mute_frames: u8,
}

impl ScrollSync {
    pub(super) fn rebase_after_layout(&mut self) {
        self.mute_frames = 2;
        self.echoes.set([Echo::None; 3]);
    }

    fn sample(
        &mut self,
        offsets: [Point<Pixels>; 3],
        panes: [bool; 3],
        active: Side,
        enabled: bool,
    ) -> Option<(Side, bool)> {
        let muted = self.mute_frames > 0;
        self.mute_frames = self.mute_frames.saturating_sub(1);
        let echoes = self.echoes.take();
        let motion = Side::STORAGE.map(|side| {
            let i = side.index();
            let now = offsets[i];
            if muted || !enabled || !panes[i] {
                self.previous[i] = now;
                return None;
            }
            let before = match echoes[i] {
                Echo::None => self.previous[i],
                // A missing paint (e.g. when changing tabs) is not an input.
                Echo::PendingLayout => now,
                Echo::Painted(at) => at,
            };
            let horizontal = (now.x - before.x).abs() > MOTION;
            let vertical = (now.y - before.y).abs() > MOTION;
            self.previous[i] = point(
                if horizontal { now.x } else { before.x },
                if vertical { now.y } else { before.y },
            );
            (horizontal || vertical).then_some((side, vertical))
        });
        motion[active.index()].or_else(|| motion.into_iter().flatten().next())
    }

    fn expect_layout(&self, side: Side) {
        let mut echoes = self.echoes.get();
        echoes[side.index()] = Echo::PendingLayout;
        self.echoes.set(echoes);
    }
}

impl Workspace {
    fn scroll_offsets(&self, cx: &App) -> [Point<Pixels>; 3] {
        std::array::from_fn(|i| {
            self.panes.get(i).map_or(Point::default(), |pane| {
                pane.editor.read(cx).scroll_offset()
            })
        })
    }

    pub(super) fn toggle_scroll_sync(&mut self, cx: &mut Context<Self>) {
        self.window_text_options
            .sync_scroll
            .set(!self.sync_scroll());
        self.alignment.cancel_scroll_input();
        self.align_sync_enabled(cx);
        self.scroll_sync.previous = self.scroll_offsets(cx);
        cx.notify();
    }

    /// Observe the actual result of GPUI's deferred, clamped scroll after the
    /// editors have laid out. A later wheel event can drive from that pane even
    /// before the next frame. This element has no size or hitbox.
    pub(super) fn scroll_feedback(&self) -> Canvas<()> {
        let echoes = self.scroll_sync.echoes.clone();
        let editors: [_; 3] =
            std::array::from_fn(|i| self.panes.get(i).map(|pane| pane.editor.clone()));
        canvas(
            move |_, _, cx| {
                let mut updated = echoes.get();
                let mut changed = false;
                for (echo, editor) in updated.iter_mut().zip(editors) {
                    if let (Echo::PendingLayout, Some(editor)) = (*echo, editor) {
                        *echo = Echo::Painted(editor.read(cx).scroll_offset());
                        changed = true;
                    }
                }
                if changed {
                    echoes.set(updated);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    pub(super) fn sync_viewports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(all(windows, feature = "windows-qa", not(test)))]
        let timestamp = self
            .scroll_cpu_sample
            .is_some_and(|sample| sample.is_zero())
            .then(std::time::Instant::now);
        let offsets = self.scroll_offsets(cx);
        let panes =
            std::array::from_fn(|i| self.panes.get(i).is_some_and(|pane| pane.doc.is_some()));
        let enabled = self.sync_scroll() && self.visible;
        let Some((source, vertical)) =
            self.scroll_sync
                .sample(offsets, panes, self.active, enabled)
        else {
            return;
        };
        let source_editor = self.pane(source).editor.read(cx);
        let anchor = vertical
            .then(|| geometry::line_at_anchor(source_editor))
            .flatten();
        let pair = self
            .diff
            .as_ref()
            .filter(|(stamp, _)| self.revision() == Some(*stamp));
        let merge = self
            .merge
            .as_ref()
            .and_then(|m| m.diff.as_ref())
            .filter(|(stamp, _)| self.merge_revision() == Some(*stamp));
        let moves: [_; 3] = Side::STORAGE.map(|target| {
            let i = target.index();
            if target == source || !panes[i] {
                return None;
            }
            let current = offsets[i];
            let x = if self.display.wrap {
                current.x
            } else {
                offsets[source.index()].x.min(px(0.))
            };
            let mapped = anchor.and_then(|line| {
                if let Some((_, diff)) = pair {
                    Some(diff.map_display_line(source.pair_side(), line))
                } else {
                    merge.map(|(_, diff)| {
                        map_triple_line(
                            &diff.chunks,
                            source.merge_pane(),
                            target.merge_pane(),
                            line,
                        )
                    })
                }
            });
            let y = mapped
                .and_then(|line| {
                    geometry::offset_for_anchor(self.pane(target).editor.read(cx), line)
                })
                .unwrap_or(current.y);
            ((x - current.x).abs() > MOTION || (y - current.y).abs() > MOTION)
                .then_some(point(x, y))
        });
        let mut requested = false;
        for (target, offset) in Side::STORAGE.into_iter().zip(moves) {
            if let Some(offset) = offset {
                requested = true;
                self.scroll_sync.expect_layout(target);
                self.pane(target)
                    .editor
                    .update(cx, |editor, cx| editor.set_scroll_offset(offset, cx));
            }
        }
        if requested {
            self.queue_frame(window, cx);
            #[cfg(all(windows, feature = "windows-qa", not(test)))]
            if let Some(started) = timestamp {
                self.scroll_cpu_sample = Some(started.elapsed());
            }
        }
    }
}

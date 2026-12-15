//! Navigate by text groups without copying the text before or after the caret.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use ccmp_service::DocumentVersion;
use gpui_kit::{component::input::Rope, *};

use super::{Side, Workspace, character_delete::movement_target, delta::same_snapshot, geometry};

// One iteration examines a grapheme, or advances to another Rope chunk when
// a grapheme crosses a boundary. Longer runs do not block the input thread.
const INLINE_STEPS: usize = 512;
const QUEUED_STEPS: usize = 32;

#[derive(Clone, Copy)]
struct Motion {
    forward: bool,
    extend: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    side: Side,
    editor: EntityId,
    revision: DocumentVersion,
    anchor: usize,
    head: usize,
}

impl Target {
    fn destination(
        self,
        text: &Rope,
        name: &str,
        motion: Motion,
        stop: impl FnMut() -> bool,
    ) -> Option<(usize, usize)> {
        if self.anchor != self.head && !motion.extend {
            let edge = if motion.forward {
                self.anchor.max(self.head)
            } else {
                self.anchor.min(self.head)
            };
            return Some((edge, edge));
        }
        let head = movement_target(text, self.head, motion.forward, name, stop)?;
        Some((if motion.extend { self.anchor } else { head }, head))
    }
}

pub(super) struct Pending {
    target: Target,
    name: String,
    cancel: Arc<AtomicBool>,
    steps: Vec<Motion>,
    _task: Task<()>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

impl Workspace {
    fn group_target(&self, side: Side, cx: &App) -> Option<Target> {
        let pane = self.pane(side);
        let revision = DocumentVersion::from(pane.doc.as_ref()?);
        let editor = pane.editor.read(cx);
        if pane.cursors.may_have_more || !same_snapshot(editor.text(), &pane.committed) {
            return None;
        }
        let range = editor.selected_range();
        let (anchor, head) = if editor.is_selection_reversed() {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        Some(Target {
            side,
            editor: pane.editor.entity_id(),
            revision,
            anchor,
            head,
        })
    }

    pub(super) fn cancel_group_motion(&mut self, editor: EntityId) {
        if self
            .group_motion
            .as_ref()
            .is_some_and(|job| job.target.editor == editor)
        {
            self.group_motion = None;
        }
    }

    pub(super) fn observe_group_motion(&mut self, side: Side, cx: &App) {
        if let Some(job) = &self.group_motion
            && job.target.side == side
            && (self.group_target(side, cx) != Some(job.target)
                || self
                    .pane(side)
                    .doc
                    .as_ref()
                    .is_none_or(|doc| doc.name != job.name))
        {
            self.group_motion = None;
        }
    }

    pub(super) fn capture_group_motion(
        &mut self,
        forward: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.move_group(Motion { forward, extend }, window, cx) {
            cx.stop_propagation();
        } else {
            cx.propagate();
        }
    }

    fn move_group(&mut self, motion: Motion, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        if geometry::composing(&self.pane(side).editor, window, cx) {
            return true;
        }
        let Some(target) = self.group_target(side, cx) else {
            // GPUI still owns movement for cursors we cannot inspect or
            // for a buffer whose latest input event is still being committed.
            return false;
        };
        let pane = &self.panes[side.index()];
        let name = pane
            .doc
            .as_ref()
            .expect("group target document")
            .name
            .as_str();
        if let Some(job) = &mut self.group_motion
            && job.target == target
            && job.name == name
        {
            if job.steps.len() < QUEUED_STEPS {
                job.steps.push(motion);
            }
            return true;
        }
        self.group_motion = None;
        let pane = &self.panes[side.index()];
        let name = &pane.doc.as_ref().expect("group target document").name;
        let mut count = 0;
        if !super::structure::word_context::needs_worker(&pane.committed, name, target.head)
            && let Some(next) = target.destination(&pane.committed, name, motion, || {
                count += 1;
                count > INLINE_STEPS
            })
        {
            self.set_group_selection(target, next, cx);
            return true;
        }
        let snapshot = pane.committed.clone();
        let filename = name.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let work = cx.background_spawn({
            let cancel = cancel.clone();
            async move { target.destination(&snapshot, &filename, motion, || cancel.load(Relaxed)) }
        });
        let task = cx.spawn_in(window, {
            let token = cancel.clone();
            async move |this, cx| {
                let result = work.await;
                let _ = this.update_in(cx, |view, window, cx| {
                    if view
                        .group_motion
                        .as_ref()
                        .is_none_or(|job| !Arc::ptr_eq(&job.cancel, &token))
                    {
                        return;
                    }
                    let mut job = view.group_motion.take().expect("matching group request");
                    if view.focused_editor(window, cx) != Some(side)
                        || view.group_target(side, cx) != Some(target)
                        || view
                            .pane(side)
                            .doc
                            .as_ref()
                            .is_none_or(|doc| doc.name != job.name)
                        || geometry::composing(&view.pane(side).editor, window, cx)
                    {
                        return;
                    }
                    if let Some(next) = result {
                        view.set_group_selection(target, next, cx);
                        for motion in job.steps.drain(..) {
                            view.move_group(motion, window, cx);
                        }
                    }
                });
            }
        });
        self.group_motion = Some(Pending {
            target,
            name: name.clone(),
            cancel,
            steps: Vec::new(),
            _task: task,
        });
        true
    }

    fn set_group_selection(
        &mut self,
        target: Target,
        (anchor, head): (usize, usize),
        cx: &mut Context<Self>,
    ) {
        if (target.anchor, target.head) == (anchor, head) {
            return;
        }
        let pane = &mut self.panes[target.side.index()];
        pane.cursors.mark(false);
        pane.editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(
                anchor.min(head)..anchor.max(head),
                head < anchor,
                cx,
            );
        });
        self.reset_occurrences(Some(target.side));
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::Motion;
    use crate::{Side, workspace_tests::Harness};

    const RIGHT: &str = if cfg!(target_os = "macos") {
        "alt-right"
    } else {
        "ctrl-right"
    };
    const LEFT: &str = if cfg!(target_os = "macos") {
        "alt-left"
    } else {
        "ctrl-left"
    };
    const EXTEND: &str = if cfg!(target_os = "macos") {
        "alt-shift-right"
    } else {
        "ctrl-shift-right"
    };

    #[gpui_test_core::test]
    fn group_shortcuts_follow_tokens_across_lines_and_collapse_selection(cx: &mut TestAppContext) {
        let text = "value::  \n  文👩‍💻:: 尾";
        let h = Harness::open_named(cx, ["left.rs", "right.txt"], [text.as_bytes(), b""]);
        let focus = |h: &Harness, cx: &mut TestAppContext, at: usize| {
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(at..at, cx);
                })
            });
        };
        let selected = |h: &Harness, cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.read(cx).selected_range()
            })
        };
        focus(&h, cx, "value".len());
        h.press(cx, RIGHT);
        let punct = "value::".len();
        assert_eq!(selected(&h, cx), punct..punct);
        h.press(cx, EXTEND);
        assert_eq!(selected(&h, cx), punct.."value::  \n  文".len());
        h.press(cx, EXTEND);
        assert_eq!(selected(&h, cx), punct..text.find(" 尾").unwrap());
        h.press(cx, LEFT);
        assert_eq!(selected(&h, cx), punct..punct);
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.press(cx, LEFT);
        assert_eq!(selected(&h, cx), "value".len().."value".len());
        h.assert_text(cx, Side::Left, text);
    }

    #[gpui_test_core::test]
    fn long_motion_queues_repeats_and_drops_results_after_the_caret_changes(
        cx: &mut TestAppContext,
    ) {
        let text = format!("{}甲::  尾\n", " \t".repeat(32_768));
        let h = Harness::open_named(cx, ["left.txt", "right.txt"], [text.as_bytes(), b""]);
        let motion = Motion {
            forward: true,
            extend: false,
        };
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(0..0, cx);
            });
            assert!(view.move_group(motion, window, cx));
            assert!(view.group_motion.is_some());
            assert!(view.move_group(motion, window, cx));
        });
        h.frame(cx);
        let expected = text.find("  尾").unwrap();
        h.update(cx, |view, window, cx| {
            assert!(view.group_motion.is_none());
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                assert_eq!(editor.cursor(), expected);
                editor.set_selected_range(0..0, cx);
            });
            assert!(view.move_group(motion, window, cx));
            assert!(view.group_motion.is_some());
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(2..2, cx);
            });
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), 2);
            assert!(view.group_motion.is_none());
        });
        h.assert_text(cx, Side::Left, &text);
    }
}

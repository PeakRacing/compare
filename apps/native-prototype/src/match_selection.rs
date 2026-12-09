use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use ccmp_service::{
    DocumentVersion,
    text_tools::{OccurrenceSearch, SearchControl, SearchError},
};
use gpui_kit::{component::input::RopeExt, *};

use crate::{
    Notice, Side, Workspace, geometry,
    search_workspace::search_error,
    ui::{NextOccurrenceOrChange, SelectAllOccurrences},
};

pub(super) const SELECTION_LIMIT: usize = 1000;
const REPEAT_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    All,
    Next,
}

#[derive(Clone, PartialEq, Eq)]
struct SelectionStamp {
    side: Side,
    editor: EntityId,
    version: DocumentVersion,
    primary: Range<usize>,
}

#[derive(Clone)]
struct Cycle {
    stamp: SelectionStamp,
    search: Arc<OccurrenceSearch>,
    from: usize,
    wrapped: bool,
    count: usize,
    finished: bool,
}

enum SelectionResult {
    None,
    All(Option<Vec<Range<usize>>>),
    Next(Cycle, Option<Range<usize>>),
}

#[derive(Default)]
pub(super) struct MatchSelection {
    owner: Option<Side>,
    worker: Option<Arc<AtomicBool>>,
    queued: Option<(Command, usize)>,
    cycle: Option<Cycle>,
    keys: Option<Subscription>,
}

impl MatchSelection {
    fn reset(&mut self, side: Option<Side>) {
        if side.is_some() && self.owner != side {
            return;
        }
        if let Some(cancel) = &self.worker {
            cancel.store(true, Ordering::Relaxed);
        }
        self.owner = None;
        self.queued = None;
        self.cycle = None;
        self.keys = None;
    }
}

impl Drop for MatchSelection {
    fn drop(&mut self) {
        self.reset(None);
    }
}

impl Workspace {
    pub(super) fn reset_occurrences(&mut self, side: Option<Side>) {
        self.occurrences.reset(side);
    }

    pub(super) fn next_occurrence_or_change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .pane(self.active)
            .editor
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            self.request_occurrences(Command::Next, window, cx);
        } else {
            self.navigate(true, window, cx);
        }
    }

    pub(super) fn select_all_occurrences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_occurrences(None);
        self.request_occurrences(Command::All, window, cx);
    }

    fn selection_stamp(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SelectionStamp> {
        let side = self.active;
        let pane = self.pane(side);
        let editor = pane.editor.read(cx);
        let version = DocumentVersion::from(pane.doc.as_ref()?);
        let primary = editor.selected_range();
        (self.visible
            && self.busy.is_none()
            && !pane.desynced
            && editor.focus_handle(cx).is_focused(window)
            && pane.text_is_committed(cx)
            && !geometry::composing(&pane.editor, window, cx))
        .then_some(SelectionStamp {
            side,
            editor: pane.editor.entity_id(),
            version,
            primary,
        })
    }

    fn request_occurrences(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.selection_stamp(window, cx) else {
            return;
        };
        if command == Command::All && stamp.primary.is_empty() {
            return;
        }
        self.cancel_search_navigation(cx);
        if self.occurrences.owner != Some(stamp.side) {
            self.reset_occurrences(None);
            self.occurrences.owner = Some(stamp.side);
        }
        if let Some((queued, count)) = &mut self.occurrences.queued {
            if *queued == command {
                *count = (*count + 1).min(REPEAT_LIMIT);
            } else {
                self.occurrences.queued = Some((command, 1));
            }
        } else {
            self.occurrences.queued = Some((command, 1));
        }
        if self.occurrences.keys.is_none() {
            // The active byte range may stay the same when Escape collapses
            // the secondary selections. Observe handled keys as well.
            self.occurrences.keys = Some(cx.observe_keystrokes(|this, event, _, _| {
                if !event.keystroke.is_modifier_key()
                    && !event.action.as_deref().is_some_and(|action| {
                        action.as_any().is::<NextOccurrenceOrChange>()
                            || action.as_any().is::<SelectAllOccurrences>()
                    })
                {
                    this.reset_occurrences(None);
                }
            }));
        }
        self.drive_occurrences(window, cx);
    }

    fn drive_occurrences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.occurrences.worker.is_some() || self.occurrences.queued.is_none() {
            return;
        }
        let Some(stamp) = self.selection_stamp(window, cx) else {
            self.reset_occurrences(None);
            return;
        };
        let (command, count) = self.occurrences.queued.take().unwrap();
        let cycle = self
            .occurrences
            .cycle
            .take()
            .filter(|cycle| cycle.stamp == stamp);
        if command == Command::Next && cycle.as_ref().is_some_and(|cycle| cycle.finished) {
            self.occurrences.cycle = cycle;
            return;
        }
        if count > 1 {
            self.occurrences.queued = Some((command, count - 1));
        }
        let token = Arc::new(AtomicBool::new(false));
        self.occurrences.worker = Some(token.clone());
        let cancel = token.clone();
        let state = self.state.clone();
        let request = stamp.clone();
        let work = cx.background_spawn(async move {
            let control = SearchControl::new(&cancel, Duration::from_secs(1));
            let mut cycle = if let Some(cycle) = cycle {
                cycle
            } else {
                let Some(search) = OccurrenceSearch::snapshot(
                    &state,
                    request.version,
                    request.primary.clone(),
                    &control,
                )?
                else {
                    return Ok(SelectionResult::None);
                };
                if command == Command::All {
                    return Ok(SelectionResult::All(search.all(SELECTION_LIMIT, &control)?));
                }
                let origin = search.origin();
                let cycle = Cycle {
                    from: origin.end,
                    stamp: request,
                    search: Arc::new(search),
                    wrapped: false,
                    count: 1,
                    finished: false,
                };
                if cycle.stamp.primary.is_empty() {
                    return Ok(SelectionResult::Next(cycle, Some(origin)));
                }
                cycle
            };
            let range = cycle.search.next(cycle.from, cycle.wrapped, &control)?;
            let range = range.map(|(range, wrapped)| {
                cycle.from = range.end;
                cycle.wrapped = wrapped;
                cycle.count += 1;
                range
            });
            cycle.finished = range.is_none() || cycle.count == SELECTION_LIMIT;
            Ok(SelectionResult::Next(cycle, range))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.occurrences.worker = None;
                if !token.load(Ordering::Relaxed) {
                    if this.selection_stamp(window, cx) == Some(stamp.clone()) {
                        this.publish_occurrences(stamp, result, window, cx);
                    } else {
                        this.reset_occurrences(None);
                    }
                }
                this.drive_occurrences(window, cx);
            });
        })
        .detach();
    }

    fn publish_occurrences(
        &mut self,
        stamp: SelectionStamp,
        result: Result<SelectionResult, SearchError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(SelectionResult::Next(mut cycle, range)) => {
                if let Some(range) = range {
                    self.clear_search_selection(cx);
                    let limit = cycle.count == SELECTION_LIMIT;
                    cycle.stamp.primary = if stamp.primary.is_empty() {
                        let pane = &mut self.panes[stamp.side.index()];
                        pane.cursors.mark(false);
                        pane.editor.update(cx, |editor, cx| {
                            editor.set_selected_range(range, cx);
                            editor.selected_range()
                        })
                    } else {
                        self.add_editor_selection(stamp.side, range, cx)
                    };
                    if limit {
                        self.selection_limit_notice(cx);
                    }
                    self.queue_frame(window, cx);
                    cx.notify();
                }
                self.occurrences.cycle = Some(cycle);
            }
            other => {
                self.reset_occurrences(None);
                match other {
                    Ok(SelectionResult::All(Some(ranges))) => {
                        self.install_match_selections(stamp.side, ranges, window, cx);
                    }
                    Ok(SelectionResult::All(None)) => self.selection_limit_notice(cx),
                    Err(error) if error != SearchError::Cancelled => {
                        self.selection_notice(search_error(error), cx);
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn selection_limit_notice(&mut self, cx: &mut Context<Self>) {
        self.selection_notice(trf!(
            "多选最多支持 {SELECTION_LIMIT} 个匹配。请缩小查找范围，或使用全部替换。",
            "Selection supports up to {SELECTION_LIMIT} matches. Narrow the search or use Replace all."
        ), cx);
    }

    fn selection_notice(&mut self, message: String, cx: &mut Context<Self>) {
        if self.notice.is_none() || matches!(self.notice, Some(Notice::Info(_))) {
            self.set_notice(Notice::Info(message), cx);
        }
    }

    pub(super) fn install_match_selections(
        &mut self,
        side: Side,
        sorted: Vec<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sorted.is_empty() {
            return;
        }
        // GPUI merges touching selections. Combine them once here to avoid
        // a per-selection layout request for a long contiguous run.
        let mut ranges: Vec<Range<usize>> = Vec::with_capacity(sorted.len());
        for range in sorted {
            if let Some(last) = ranges.last_mut().filter(|last| range.start <= last.end) {
                last.end = last.end.max(range.end);
            } else {
                ranges.push(range);
            }
        }
        self.reset_occurrences(None);
        self.clear_search_selection(cx);
        self.panes[side.index()].cursors.mark(ranges.len() > 1);
        let (primary, others) = self.pane(side).editor.update(cx, |editor, cx| {
            let previous = editor.selected_range();
            let index = ranges.partition_point(|range| range.end < previous.start) % ranges.len();
            let primary = ranges[index].clone();
            let row = editor.text().offset_to_point(primary.start).row;
            let mut scroll = editor.scroll_offset();
            if editor
                .visible_row_range()
                .is_none_or(|visible| !visible.contains(&row))
            {
                if let Some(y) = geometry::scroll_to_line(editor, row as f64) {
                    scroll.y = (y + editor.input_bounds().size.height / 2.).min(px(0.));
                }
            }
            let reversed = primary == previous && editor.is_selection_reversed();
            editor.set_selected_range_with_direction(primary.clone(), reversed, cx);
            ranges.remove(index);
            for range in &ranges {
                editor.add_selection(range.clone(), cx);
            }
            editor.set_scroll_offset(scroll, cx);
            editor.focus(window, cx);
            (primary, ranges)
        });
        self.remember_projected_selections(side, primary, others, None, cx);
        self.active = side;
        self.queue_frame(window, cx);
        cx.notify();
    }
}

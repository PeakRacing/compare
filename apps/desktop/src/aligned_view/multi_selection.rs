//! Draw complete selection sets that the application explicitly installed.
//! Unobservable editor commands leave the native editor in charge of paint.

use std::ops::Range;

use gpui_kit::{
    base::input::{AddCursorAbove, AddCursorBelow, Copy},
    component::input::{EditorState, RopeExt},
    *,
};

use crate::{
    Side, Workspace,
    line_motion::LogicalLineMotion,
    match_selection::SELECTION_LIMIT,
    ui::{ComparisonShortcut, NextOccurrenceOrChange, Recompare, SelectAllOccurrences},
};

impl Workspace {
    pub(crate) fn add_projected_vertical_cursor(
        &mut self,
        below: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        use crate::structure::{Selection, coalesce};
        let side = self.focused_editor(window, cx)?;
        let pane = self.pane(side);
        let editor = pane.editor.clone();
        if crate::geometry::composing(&editor, window, cx) {
            return Some(());
        }
        let state = editor.read(cx);
        let mut ranges = if pane.cursors.may_have_more {
            pane.cursors.structure_others(state)?.to_vec()
        } else {
            Vec::new()
        };
        let range = state.selected_range();
        ranges.push(Selection {
            anchor: if state.is_selection_reversed() {
                range.end
            } else {
                range.start
            },
            head: state.cursor(),
        });
        ranges.sort_unstable_by_key(|s| s.range().start);
        let coords = self.pane_coordinates(side, self.projected_rows(cx)?);
        let added = coords.read(state, window, |frame| {
            let mut heads: std::collections::HashSet<_> = ranges.iter().map(|s| s.head).collect();
            let mut added = Vec::new();
            for selection in &ranges {
                let line = state.text().offset_to_point(selection.head).row;
                if (!below && line == 0) || (below && line + 1 >= state.text().lines_len()) {
                    continue;
                }
                // Move past wrapped continuations of the source logical line.
                let first = state
                    .text()
                    .line_start_offset(if below { line + 1 } else { line });
                let row = super::native_row(state, first, frame.wrapped);
                let fragment = frame.fragment(if below { row } else { row.checked_sub(1)? })?;
                let x = frame.caret_rect(state, selection.head)?.left();
                let y = frame.view.bounds.top()
                    + frame.view.position(fragment.visual_row)
                    + frame.view.line_height / 2.;
                let local = frame.text_geometry(fragment)?.index(point(x, y));
                let byte = fragment.bytes.start + local.min(fragment.bytes.len());
                if heads.insert(byte) {
                    added.push(Selection::forward(byte..byte));
                }
            }
            Some(added)
        })??;
        let mut added = added;
        if let Some(primary) = added.pop() {
            ranges.extend(added);
            let primary = coalesce(primary, &mut ranges);
            self.install_editor_selections(side, primary, Some(ranges.into()), cx);
            self.reset_occurrences(Some(side));
            cx.notify();
        }
        Some(())
    }

    pub(super) fn projected_selections_known(&self, cx: &App) -> bool {
        self.sides().iter().all(|&side| {
            let pane = self.pane(side);
            pane.cursors
                .projected_others(pane.editor.read(cx))
                .is_some()
        })
    }

    pub(crate) fn remember_projected_selections(
        &mut self,
        side: Side,
        active: Range<usize>,
        others: Vec<Range<usize>>,
        directed: Option<std::sync::Arc<[crate::structure::Selection]>>,
        cx: &mut Context<Self>,
    ) {
        #[cfg(windows)]
        if !self.alignment.multi_motion.handled {
            self.alignment.multi_motion = Default::default();
        }
        let pane = &mut self.panes[side.index()];
        pane.cursors
            .describe(pane.editor.read(cx), active, others, directed);
        if !pane.cursors.may_have_more || self.alignment.selection_keys.is_some() {
            return;
        }
        self.alignment.selection_keys = Some(cx.observe_keystrokes(|view, event, window, cx| {
            #[cfg(windows)]
            if view.alignment.multi_motion.consume_arrow(event.action.as_deref()) { return; }
            if event.keystroke.is_modifier_key()
                || event.action.as_deref().is_some_and(|action| {
                    let action = action.as_any();
                    action.is::<NextOccurrenceOrChange>()
                        || action.is::<SelectAllOccurrences>()
                        || action.is::<Copy>()
                        || action.is::<AddCursorAbove>()
                        || action.is::<AddCursorBelow>()
                        || action.is::<Recompare>()
                        || action.downcast_ref::<ComparisonShortcut>() == Some(&ComparisonShortcut::Save)
                        || action.is::<crate::structure::Command>()
                        || action.is::<LogicalLineMotion>()
                        || action
                            .downcast_ref::<crate::line_commands::LineCommand>()
                            .is_some_and(|cmd| {
                                cmd.edits_blocks()
                                    || matches!(
                                        cmd,
                                        crate::line_commands::LineCommand::Select
                                            | crate::line_commands::LineCommand::MatchingBracket
                                            | crate::line_commands::LineCommand::BlockCommentOrExtendToLineStart
                                    )
                            })
                })
            {
                return;
            }
            #[cfg(windows)]
            { view.alignment.multi_motion = Default::default(); }
            if let Some(side) = view.focused_editor(window, cx)
                && view.panes[side.index()].cursors.forget_projection()
            {
                view.alignment.invalidate_frames();
                cx.notify();
            }
        }));
    }

    /// Add a UTF-8 byte range through the native editor. No extra display
    /// selections are invented from a primary cursor returned by GPUI.
    pub(crate) fn add_editor_selection(
        &mut self,
        side: Side,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let pane = self.pane(side);
        let editor = pane.editor.clone();
        let state = editor.read(cx);
        let expected = pane
            .cursors
            .projected_others(state)
            .and_then(|others| added_set(state, others, range.clone()));
        let selected = editor.update(cx, |state, cx| {
            state.add_selection(range, cx);
            state.selected_range()
        });
        if let Some((active, others)) = expected {
            self.remember_projected_selections(side, active, others, None, cx);
        } else {
            self.panes[side.index()].cursors.mark(true);
        }
        selected
    }
}

fn added_set(
    state: &EditorState,
    others: &[Range<usize>],
    new: Range<usize>,
) -> Option<(Range<usize>, Vec<Range<usize>>)> {
    if others.len() + 1 >= SELECTION_LIMIT
        || new.end > state.text().len()
        || !state.text().is_char_boundary(new.start)
        || !state.text().is_char_boundary(new.end)
    {
        return None;
    }
    let active = state.selected_range();
    let mut ranges = Vec::with_capacity(others.len() + 2);
    ranges.extend_from_slice(others);
    ranges.extend([active.clone(), new]);
    ranges.sort_unstable_by_key(|range| range.start);
    let mut cursor = 0;
    for index in 1..ranges.len() {
        if ranges[index].start <= ranges[cursor].end {
            ranges[cursor].end = ranges[cursor].end.max(ranges[index].end);
        } else {
            cursor += 1;
            ranges.swap(cursor, index);
        }
    }
    ranges.truncate(cursor + 1);
    let index = ranges
        .iter()
        .position(|range| range.start <= active.start && range.end >= active.end)?;
    Some((ranges.remove(index), ranges))
}

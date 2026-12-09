//! Visual movement for the complete selection set owned by the workbench.
use gpui_kit::{
    component::input::{Rope, RopeExt},
    *,
};
use std::{collections::HashMap, rc::Rc};

use super::{
    Frame,
    bidi_motion::{Cursor, Motion},
};
use crate::{
    Side, Workspace,
    character_delete::cluster_boundary,
    delta,
    structure::{Selection, coalesce},
};

#[derive(Default)]
pub(super) struct State {
    text: Option<Rope>,
    side: Option<Side>,
    lines: HashMap<usize, Option<Rc<Motion>>>,
    cursors: HashMap<usize, Cursor>,
    pub handled: bool,
}

impl State {
    fn line(
        &mut self,
        text: &Rope,
        line: usize,
        previous: &mut HashMap<usize, Option<Rc<Motion>>>,
        frame: &Frame,
    ) -> Option<Rc<Motion>> {
        self.lines
            .entry(line)
            .or_insert_with(|| {
                if let Some(found) = previous.remove(&line) {
                    return found;
                }
                let first = frame.fragments.partition_point(|f| f.logical_line < line);
                if let Some(f) = frame
                    .fragments
                    .get(first)
                    .filter(|f| f.logical_line == line)
                    && let Some(row) = frame.bidi.get(&f.native_row)
                {
                    return Some(row.motion());
                }
                let part = text.slice(text.line_start_offset(line)..text.line_end_offset(line));
                part.chunks()
                    .any(super::bidi_row::contains_rtl)
                    .then(|| Rc::new(Motion::new(&part.to_string())))
            })
            .clone()
    }

    fn move_one(
        &self,
        text: &Rope,
        sel: Selection,
        right: bool,
        extend: bool,
        motion: Option<&Motion>,
        next: &mut HashMap<usize, Cursor>,
        hit: Option<Cursor>,
    ) -> Selection {
        let head = if !extend && sel.anchor != sel.head {
            if right {
                sel.range().end
            } else {
                sel.range().start
            }
        } else {
            let line = text.offset_to_point(sel.head).row;
            let start = text.line_start_offset(line);
            let end = text.line_end_offset(line);
            let previous = self
                .cursors
                .get(&sel.head)
                .copied()
                .or(hit)
                .unwrap_or_else(|| Cursor::at(sel.head - start, end - start));
            if let Some(cursor) = motion.and_then(|m| m.step(previous, right)) {
                let head = start + cursor.byte;
                next.insert(head, cursor);
                head
            } else if motion.is_some() {
                if right {
                    (end + 1).min(text.len())
                } else {
                    start.saturating_sub(1)
                }
            } else {
                cluster_boundary(text, sel.head, right).unwrap_or(sel.head)
            }
        };
        Selection {
            anchor: if extend { sel.anchor } else { head },
            head,
        }
    }

    pub fn consume_arrow(&mut self, action: Option<&dyn Action>) -> bool {
        use gpui_kit::base::{
            actions::{SelectLeft, SelectRight},
            input::{MoveLeft, MoveRight},
        };
        std::mem::take(&mut self.handled)
            && action.is_some_and(|a| {
                let a = a.as_any();
                a.is::<SelectLeft>()
                    || a.is::<SelectRight>()
                    || a.is::<MoveLeft>()
                    || a.is::<MoveRight>()
            })
    }

    pub fn caret(&self, side: Side, frame: &Frame, byte: usize) -> Option<Bounds<Pixels>> {
        if self.side != Some(side) || !delta::same_snapshot(self.text.as_ref()?, &frame.text) {
            return None;
        }
        let cursor = *self.cursors.get(&byte)?;
        let line = frame.text.offset_to_point(byte).row;
        let motion = self.lines.get(&line)?.as_ref()?;
        let (logical, assoc) = if cursor.level.is_some() {
            (cursor.byte, cursor.assoc)
        } else {
            motion.visual_edge(cursor)?
        };
        let offset = frame.text.line_start_offset(line) + logical;
        let i = frame.fragments.partition_point(|f| {
            f.bytes.end < offset || (f.bytes.end == offset && assoc > 0 && f.select_to == offset)
        });
        let f = frame
            .fragments
            .get(i)
            .filter(|f| f.logical_line == line && f.bytes.start <= offset)?;
        Some(Bounds::new(
            frame
                .bidi
                .get(&f.native_row)?
                .position_on_row(offset - f.bytes.start, assoc),
            size(px(1.), frame.view.line_height),
        ))
    }
}

impl Workspace {
    pub(super) fn visual_multi_arrow(
        &mut self,
        side: Side,
        right: bool,
        extend: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let pane = self.pane(side);
        let directional = pane.bidi_byte.is_some();
        let editor = pane.editor.clone();
        let state = editor.read(cx);
        let additional = pane.cursors.structure_others(state)?;
        let text = state.text().clone();
        let primary = Selection {
            head: state.cursor(),
            anchor: if state.is_selection_reversed() {
                state.selected_range().end
            } else {
                state.selected_range().start
            },
        };
        // Logical movement needs only the rope. Directional paragraphs also
        // need the displayed run affinity at the active caret.
        let coords = if directional {
            Some(self.pane_coordinates(side, self.projected_rows(cx)?))
        } else {
            None
        };
        let cache = &mut self.alignment.multi_motion;
        if cache.side != Some(side)
            || cache
                .text
                .as_ref()
                .is_none_or(|old| !delta::same_snapshot(old, &text))
        {
            *cache = State {
                text: Some(text.clone()),
                side: Some(side),
                ..Default::default()
            };
        }
        // Retain indices only for paragraphs touched by the current selection set.
        let mut previous = std::mem::take(&mut cache.lines);
        let mut move_set = |frame: Option<&Frame>| {
            let pointer = frame.and_then(|frame| {
                let f =
                    frame.fragment(super::native_caret_row(state, primary.head, frame.wrapped))?;
                frame
                    .bidi
                    .get(&f.native_row)?
                    .cursor_at(primary.head - f.bytes.start)
            });
            let mut next = HashMap::new();
            let mut move_one = |s: Selection, hit| {
                let motion = frame.and_then(|frame| {
                    cache.line(
                        &text,
                        text.offset_to_point(s.head).row,
                        &mut previous,
                        frame,
                    )
                });
                cache.move_one(&text, s, right, extend, motion.as_deref(), &mut next, hit)
            };
            let primary = move_one(primary, pointer);
            let mut others = additional
                .iter()
                .copied()
                .map(|s| move_one(s, None))
                .collect();
            let primary = coalesce(primary, &mut others);
            if others.is_empty()
                && let Some(frame) = frame
                && let Some(cursor) = next.get(&primary.head)
                && let Some(f) =
                    frame.fragment(super::native_caret_row(state, primary.head, frame.wrapped))
                && let Some(row) = frame.bidi.get(&f.native_row)
            {
                row.set_cursor(*cursor);
            }
            (primary, others, next)
        };
        let (primary, others, next) = match coords {
            Some(coords) => coords.read(state, window, |frame| move_set(Some(frame)))?,
            None => move_set(None),
        };
        cache.cursors = next;
        cache.handled = true;
        self.install_editor_selections(side, primary, Some(others.into()), cx);
        self.reset_occurrences(Some(side));
        cx.notify();
        Some(())
    }
}

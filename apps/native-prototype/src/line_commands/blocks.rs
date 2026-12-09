use super::*;

struct Block {
    rows: Lines,
    selections: Vec<(bool, Selection)>,
}

struct Replacement {
    edit: Utf8Edit,
    changed: bool,
    primary: Selection,
    others: Vec<Selection>,
    endings: Option<LineEndingEdit>,
}

/// Map positions through the ordered blocks in original UTF-8 coordinates.
/// Store the cumulative size change so every lookup takes logarithmic time.
struct Change {
    from: usize,
    to: usize,
    delta: isize,
}

fn map(changes: &[Change], pos: usize, after: bool) -> usize {
    let index =
        changes.partition_point(|c| c.to < pos || (c.to == pos && (after || c.from < c.to)));
    let delta = index.checked_sub(1).map_or(0, |i| changes[i].delta);
    let pos = changes
        .get(index)
        .filter(|c| c.from < pos)
        .map_or(pos, |c| c.from);
    pos.checked_add_signed(delta)
        .expect("position after line edits")
}

fn next_row(text: &Rope, head: usize) -> usize {
    let row = text.offset_to_point(head).row;
    if row + 1 == text.lines_len() {
        return text.len();
    }
    let units = |at| text.byte_to_utf16_idx(at);
    let column = units(head) - units(text.line_start_offset(row));
    let goal = units(text.line_start_offset(row + 1)) + column;
    text.utf16_to_byte_idx(goal.min(units(text.line_end_offset(row + 1))))
}

fn plan(
    text: &Rope,
    primary: Selection,
    others: &[Selection],
    command: LineCommand,
    mixed: bool,
) -> Option<Replacement> {
    let mut selected = vec![(true, primary)];
    selected.extend(others.iter().copied().map(|s| (false, s)));
    selected.sort_unstable_by_key(|(_, s)| s.range().start);
    let mut blocks: Vec<Block> = Vec::new();
    for (active, s) in selected {
        let rows = Lines::at(text, &s.range());
        if let Some(last) = blocks.last_mut()
            && rows.first <= last.rows.last + 1
        {
            last.rows.last = last.rows.last.max(rows.last);
            last.rows.end = last.rows.end.max(rows.end);
            last.selections.push((active, s));
        } else {
            blocks.push(Block {
                rows,
                selections: vec![(active, s)],
            });
        }
    }
    let mut result = Utf8Edit {
        from: 0,
        to: 0,
        insert: String::new(),
    };
    let mut changes = Vec::new();
    let mut cursors = Vec::new();
    let mut runs = Vec::new();
    let mut inserted_rows = 0;
    let mut previous_row = 0;
    let mut delta = 0;
    let mut changed = false;
    for block in blocks {
        let start = block.rows.start;
        let end = block.rows.end;
        let Some(part) = prepare_block(text, start..start, &block.rows, command) else {
            continue;
        };
        let e = part.edit;
        let block_changed =
            e.insert.len() != e.to - e.from || text.slice(e.from..e.to) != e.insert.as_str();
        changed |= block_changed;
        let from_row = text.offset_to_point(e.from).row;
        let to_row = text.offset_to_point(e.to).row;
        if changes.is_empty() {
            result.from = e.from;
            result.to = e.from;
            previous_row = from_row;
        }
        result.insert.extend(text.slice(result.to..e.from).chunks());
        result.insert.push_str(&e.insert);
        result.to = e.to;
        if mixed {
            if previous_row < from_row {
                runs.push((inserted_rows, previous_row..from_row));
                inserted_rows += from_row - previous_row;
            }
            let count = e.insert.bytes().filter(|&b| b == b'\n').count();
            let layout = part.endings.filter(|_| block_changed);
            match layout {
                Some(LineEndingEdit::Copy { source, insert_at }) => {
                    runs.push((inserted_rows + insert_at, source))
                }
                Some(LineEndingEdit::RotateLeft(n)) => {
                    runs.push((inserted_rows, from_row + n..to_row));
                    runs.push((
                        inserted_rows + to_row - from_row - n,
                        from_row..from_row + n,
                    ));
                }
                None if count != 0 && count == to_row - from_row => {
                    runs.push((inserted_rows, from_row..to_row))
                }
                None => {}
                Some(LineEndingEdit::Copies(_)) => {
                    unreachable!("one block produces at most one rotation or copy")
                }
            }
            inserted_rows += count;
            previous_row = to_row;
        }
        delta += e.insert.len() as isize - (e.to - e.from) as isize;
        changes.push(Change {
            from: e.from,
            to: e.to,
            delta,
        });
        for (active, mut s) in block.selections {
            match command {
                LineCommand::MoveUp | LineCommand::MoveDown => {
                    let shift = if command == LineCommand::MoveUp {
                        e.from as isize - start as isize
                    } else {
                        e.to as isize - end as isize
                    };
                    let moved = |pos: usize| pos.saturating_add_signed(shift).min(text.len());
                    s = Selection {
                        anchor: moved(s.anchor),
                        head: moved(s.head),
                    };
                }
                LineCommand::Delete => {
                    let at = next_row(text, s.head);
                    s = Selection::forward(at..at);
                }
                _ => {}
            }
            cursors.push((active, s));
        }
    }
    if changes.is_empty() {
        return None;
    }
    if !matches!(command, LineCommand::MoveUp | LineCommand::MoveDown) {
        for (_, s) in &mut cursors {
            let forward = command == LineCommand::DuplicateDown;
            let empty = s.anchor == s.head;
            let both = *s;
            s.anchor = map(
                &changes,
                both.anchor,
                if empty {
                    forward
                } else {
                    both.anchor < both.head
                },
            );
            s.head = map(
                &changes,
                both.head,
                if empty {
                    forward
                } else {
                    both.head < both.anchor
                },
            );
        }
    }
    let active = cursors.iter().position(|(active, _)| *active).unwrap_or(0);
    let (_, primary) = cursors.remove(active);
    let mut others: Vec<_> = cursors.into_iter().map(|(_, s)| s).collect();
    let primary = crate::structure::coalesce(primary, &mut others);
    Some(Replacement {
        edit: result,
        changed,
        primary,
        others,
        endings: mixed.then_some(LineEndingEdit::Copies(runs)),
    })
}

impl Workspace {
    pub(super) fn edit_line_blocks(
        &mut self,
        command: LineCommand,
        target: LineTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let side = target.side;
        let Some(stamp) = self.editor_selection_stamp(side, cx) else {
            return true;
        };
        let Some(others) = stamp.additional.clone() else {
            return true;
        };
        let pane = self.pane(side);
        let text = pane.committed.clone();
        let mixed = pane.doc.as_ref().is_some_and(|d| d.mixed_eol);
        let primary = stamp.selection;
        let state = self.state.clone();
        let version = target.document;
        self.busy = Some(Busy::EditingLines);
        self.bracket_job = None;
        let work = cx.background_spawn(async move {
            let Some(mut plan) = plan(&text, primary, &others, command, mixed) else {
                return Ok(None);
            };
            let endings = if mixed && plan.changed {
                state.plan_line_edit_endings(version, &plan.edit, plan.endings.take())?
            } else {
                None
            };
            Ok::<_, String>(Some((plan, endings)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                cx.notify();
                if this.line_target(side, window, cx).as_ref() != Some(&target)
                    || this.editor_selection_stamp(side, cx).as_ref() != Some(&stamp)
                    || this.pane(side).readonly()
                {
                    return;
                }
                let (plan, endings) = match result {
                    Ok(Some(plan)) => plan,
                    Ok(None) => {
                        if matches!(command, LineCommand::MoveUp | LineCommand::MoveDown) {
                            this.navigate(command == LineCommand::MoveDown, window, cx);
                        }
                        return;
                    }
                    Err(e) => return this.fail(e, cx),
                };
                let pane = &mut this.panes[side.index()];
                let edit = plan.edit;
                if plan.changed {
                    pane.edit_endings.stage(endings);
                    pane.editor.update(cx, |editor, cx| {
                        let from = editor.text().byte_to_utf16_idx(edit.from);
                        let to = editor.text().byte_to_utf16_idx(edit.to);
                        editor.replace_text_in_range(Some(from..to), &edit.insert, window, cx);
                    });
                }
                this.install_editor_selections(side, plan.primary, Some(plan.others.into()), cx);
                this.reset_occurrences(Some(side));
            });
        })
        .detach();
        cx.notify();
        true
    }
}

use std::{collections::VecDeque, sync::Arc};

use super::Selection;
use ccmp_service::EndingEditReceipt;
use gpui_kit::component::input::{InputEditsEvent, Rope};

// GPUI elides equal-text edits. CodeMirror records them, including their
// original and mapped selections, and discards the previous redo branch.
// Order those entries around GPUI's real edits without retaining any text.
#[derive(Default)]
pub(super) struct EqualReplaceHistory {
    undo: VecDeque<Entry>,
    redo: VecDeque<Entry>,
}

enum Entry {
    Selection {
        undo: Selection,
        redo: Selection,
        endings: Option<Arc<EndingEditReceipt>>,
    },
    Text {
        span: Span,
        endings: Option<Arc<EndingEditReceipt>>,
    },
}

pub(super) struct ReplayedSelection {
    pub(super) selection: Selection,
    pub(super) endings: Option<Arc<EndingEditReceipt>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    removed_end: usize,
    inserted_end: usize,
}

fn push(stack: &mut VecDeque<Entry>, entry: Entry) {
    if stack.len() == 4096 {
        stack.pop_front();
    }
    stack.push_back(entry);
}

impl EqualReplaceHistory {
    pub(super) fn attach_copy(&mut self, receipt: Arc<EndingEditReceipt>) {
        if let Some(Entry::Text { endings, .. }) = self.undo.back_mut() {
            *endings = Some(receipt);
        }
    }

    pub(super) fn copy_to_replay(&self, undoing: bool) -> Option<Arc<EndingEditReceipt>> {
        let stack = if undoing { &self.undo } else { &self.redo };
        match stack.back()? {
            Entry::Text { endings, .. } => endings.clone(),
            Entry::Selection { .. } => None,
        }
    }

    pub(super) fn record(
        &mut self,
        undo: Selection,
        redo: Selection,
        endings: Option<EndingEditReceipt>,
    ) {
        self.redo.clear();
        push(
            &mut self.undo,
            Entry::Selection {
                undo,
                redo,
                endings: endings.map(Arc::new),
            },
        );
    }

    // Outer None delegates to GPUI. Inner None consumes redo at the tip of
    // the new branch, where GPUI may still have an obsolete redo transaction.
    pub(super) fn replay(&mut self, undoing: bool) -> Option<Option<ReplayedSelection>> {
        let (from, to) = if undoing {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        match from.back() {
            Some(Entry::Selection {
                undo,
                redo,
                endings,
            }) => {
                let target = ReplayedSelection {
                    selection: if undoing { undo } else { redo }.clone(),
                    endings: endings.clone(),
                };
                push(to, from.pop_back().unwrap());
                Some(Some(target))
            }
            None if !undoing => Some(None),
            _ => None,
        }
    }

    pub(super) fn edits(&mut self, initial: &Rope, event: &InputEditsEvent, undo: Option<bool>) {
        let mut before = initial;
        for (edit, after) in event.edits() {
            let span = Span {
                start: edit.start_byte,
                removed_end: edit.old_end_byte,
                inserted_end: edit.new_end_byte,
            };
            let changed = span.removed_end != span.inserted_end
                || before.slice(span.start..span.removed_end)
                    != after.slice(span.start..span.inserted_end);
            before = after;
            if !changed {
                continue;
            }
            self.change(span, undo);
        }
    }

    pub(super) fn recovered(&mut self, edits: &[ccmp_service::Utf8Edit], undo: Option<bool>) {
        for edit in edits {
            self.change(
                Span {
                    start: edit.from,
                    removed_end: edit.to,
                    inserted_end: edit.from + edit.insert.len(),
                },
                undo,
            );
        }
    }

    fn change(&mut self, span: Span, undo: Option<bool>) {
        let inverse = Span {
            start: span.start,
            removed_end: span.inserted_end,
            inserted_end: span.removed_end,
        };
        let (next, endings) = match undo {
            Some(true) => {
                let endings = consume_text(&mut self.undo, span);
                (&mut self.redo, endings)
            }
            Some(false) => {
                let endings = consume_text(&mut self.redo, span);
                (&mut self.undo, endings)
            }
            None => {
                self.redo.clear();
                (&mut self.undo, None)
            }
        };
        push(
            next,
            Entry::Text {
                span: inverse,
                endings,
            },
        );
    }
}

fn consume_text(stack: &mut VecDeque<Entry>, actual: Span) -> Option<Arc<EndingEditReceipt>> {
    let mut end = actual.removed_end;
    while let Some(Entry::Text { span, endings }) = stack.pop_back() {
        if span.removed_end != end || span.start < actual.start {
            break;
        }
        if span.start == actual.start && span.inserted_end == actual.inserted_end {
            return endings;
        }
        // A run of adjacent typing may replay as one deletion, including a
        // final IME rewrite of its suffix. Follow the recorded byte ranges.
        if actual.inserted_end != actual.start {
            break;
        }
        end = span.inserted_end;
    }
    // An unrecognized transaction or the retention bound ends this branch.
    // Never consume a native text undo on the strength of a stale selection.
    stack.clear();
    None
}

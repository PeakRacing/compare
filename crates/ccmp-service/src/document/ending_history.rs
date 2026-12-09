//! Physical separators live in the document service; editor undo buffers
//! contain only LF. Mirror the separator changes of a true undo or redo.

use std::{collections::VecDeque, ops::Range, sync::Arc};

use super::{AppState, Document, DocumentVersion, EditResult, Eol, Rope, Utf8Edit, utf8_boundary};
use crate::text_tools::{ReplacementEndings, text_digest};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EditorHistory {
    Edit,
    Undo,
    Redo,
}

const MAX_CHANGES: usize = 1_000;
const MAX_RETAINED_ENDINGS: usize = 4_000_000;

/// One separator history per editor buffer.
#[derive(Default)]
pub struct EditorEndings {
    undo: VecDeque<Change>,
    redo: VecDeque<Change>,
    retained: usize,
    reloaded: Option<ReloadedEndings>,
}

struct ReloadedEndings {
    text: Rope,
    map: Arc<Vec<Eol>>,
}

struct Change {
    shape: Shape,
    separators: Separators,
}

enum Separators {
    // Ordinary edits retain only the affected runs, even in large documents.
    Runs {
        before: Box<[Eol]>,
        after: Box<[Eol]>,
    },
    // Structural edits may reorder separators or change a boundary outside
    // the replaced text. These already come with verified full maps.
    Whole(ReplacementEndings),
}

struct Shape {
    from: usize,
    before_len: usize,
    after_len: usize,
    before: [u8; 32],
    after: [u8; 32],
}

impl Shape {
    fn read(rope: &Rope, edit: &Utf8Edit) -> Self {
        Self {
            from: edit.from,
            before_len: edit.to - edit.from,
            after_len: edit.insert.len(),
            before: text_digest(rope.byte_slice(edit.from..edit.to).chunks()),
            after: text_digest([edit.insert.as_str()]),
        }
    }

    fn matches(&self, rope: &Rope, edit: &Utf8Edit, undo: bool) -> bool {
        let ((old_len, old), (new_len, new)) = order(
            (self.before_len, self.before),
            (self.after_len, self.after),
            undo,
        );
        self.from == edit.from
            && edit.to - edit.from == old_len
            && edit.insert.len() == new_len
            && text_digest(rope.byte_slice(edit.from..edit.to).chunks()) == old
            && text_digest([edit.insert.as_str()]) == new
    }
}

fn order<T>(before: T, after: T, undo: bool) -> (T, T) {
    if undo {
        (after, before)
    } else {
        (before, after)
    }
}

impl Change {
    fn cost(&self) -> usize {
        match &self.separators {
            Separators::Runs { before, after } => before.len() + after.len(),
            Separators::Whole(maps) => maps.old.line_break_count() + maps.new.line_break_count(),
        }
    }

    fn replay(
        &self,
        rope: &Rope,
        map: &mut Arc<Vec<Eol>>,
        span: &Span,
        edit: &Utf8Edit,
        undo: bool,
    ) -> bool {
        if !self.shape.matches(rope, edit, undo) {
            return false;
        }
        match &self.separators {
            Separators::Runs { before, after } => {
                let (old, new) = order(before, after, undo);
                if map.get(span.lines.clone()) != Some(old.as_ref()) || new.len() != span.inserted {
                    return false;
                }
                Arc::make_mut(map).splice(span.lines.clone(), new.iter().copied());
            }
            Separators::Whole(maps) => {
                let (old_map, new_map) = order(&maps.old.0, &maps.new.0, undo);
                let (old_text, new_text) = order(maps.before, maps.after, undo);
                if map != old_map
                    || text_digest(rope.chunks()) != old_text
                    || digest_after(rope, edit) != new_text
                {
                    return false;
                }
                *map = new_map.clone();
            }
        }
        true
    }
}

struct Span {
    chars: Range<usize>,
    lines: Range<usize>,
    inserted: usize,
}

impl Span {
    fn read(rope: &Rope, edit: &Utf8Edit) -> Result<Self, String> {
        if edit.from > edit.to || edit.insert.contains('\r') {
            return Err("invalid native edit; text must use LF line separators".into());
        }
        let from = utf8_boundary(rope, edit.from)?;
        let to = utf8_boundary(rope, edit.to)?;
        Ok(Self {
            chars: from..to,
            lines: rope.char_to_line(from)..rope.char_to_line(to),
            inserted: edit.insert.bytes().filter(|&byte| byte == b'\n').count(),
        })
    }

    fn replace(self, rope: &mut Rope, edit: &Utf8Edit) {
        let from = self.chars.start;
        rope.remove(self.chars);
        if !edit.insert.is_empty() {
            rope.insert(from, &edit.insert);
        }
    }
}

fn digest_after(rope: &Rope, edit: &Utf8Edit) -> [u8; 32] {
    text_digest(
        rope.byte_slice(..edit.from)
            .chunks()
            .chain([edit.insert.as_str()])
            .chain(rope.byte_slice(edit.to..).chunks()),
    )
}

impl EditorEndings {
    /// Older editor undo entries still use the newly loaded format. Keep the
    /// exact disk map when an undo or redo returns to the loaded text.
    pub fn after_reload(doc: &Document) -> Self {
        Self {
            reloaded: doc.mixed_endings.as_ref().map(|map| ReloadedEndings {
                text: doc.rope.clone(),
                map: map.clone(),
            }),
            ..Default::default()
        }
    }

    fn replay_stack(&self, history: EditorHistory) -> Option<&VecDeque<Change>> {
        match history {
            EditorHistory::Edit => None,
            EditorHistory::Undo => Some(&self.undo),
            EditorHistory::Redo => Some(&self.redo),
        }
    }

    pub fn discard_redo(&mut self) {
        self.retained -= self
            .redo
            .drain(..)
            .map(|change| change.cost())
            .sum::<usize>();
    }

    fn record(&mut self, changes: Vec<Change>) {
        self.discard_redo();
        for change in changes {
            self.retained += change.cost();
            self.undo.push_back(change);
        }
        while self.undo.len() > 1
            && (self.retained > MAX_RETAINED_ENDINGS || self.undo.len() > MAX_CHANGES)
        {
            self.retained -= self.undo.pop_front().unwrap().cost();
        }
    }

    fn advance(&mut self, history: EditorHistory, consumed: usize) {
        let (from, to) = match history {
            EditorHistory::Undo => (&mut self.undo, &mut self.redo),
            EditorHistory::Redo => (&mut self.redo, &mut self.undo),
            EditorHistory::Edit => return,
        };
        for _ in 0..consumed {
            to.push_back(from.pop_back().expect("verified replay entry"));
        }
    }

    fn apply(
        &mut self,
        doc: &mut Document,
        base_version: u64,
        edits: &[Utf8Edit],
        history: EditorHistory,
        planned: Option<ReplacementEndings>,
    ) -> Result<EditResult, String> {
        if !doc.accepts_edit(base_version)? {
            return Ok(doc.edit_result(false));
        }
        if let Some(maps) = planned {
            let [edit] = edits else {
                return Err("expected one planned line-ending edit".into());
            };
            // Validate the range before hashing its slices.
            let _ = Span::read(&doc.rope, edit)?;
            if history != EditorHistory::Edit
                || doc.mixed_endings.as_ref() != Some(&maps.old.0)
                || text_digest(doc.rope.chunks()) != maps.before
                || digest_after(&doc.rope, edit) != maps.after
            {
                return Err("planned line endings no longer match this edit".into());
            }
            let shape = Shape::read(&doc.rope, edit);
            let applied = doc.apply_native_edits(base_version, edits, Some(maps.new.clone()))?;
            self.record(vec![Change {
                shape,
                separators: Separators::Whole(maps),
            }]);
            return Ok(applied);
        }
        if edits.is_empty() {
            return Ok(doc.edit_result(true));
        }
        let Some(mut map) = doc.mixed_endings.clone() else {
            return doc.apply_native_edits(base_version, edits, None);
        };
        let mut rope = doc.rope.clone();
        let stack = self.replay_stack(history);
        let mut pending = Vec::new();
        let mut consumed = 0;
        let mut unmatched = false;
        let mut changed = false;
        // Text, separators and history advance together only after the last
        // range has been checked. Each range sees the preceding delta.
        for edit in edits {
            let span = Span::read(&rope, edit)?;
            if edit.to - edit.from == edit.insert.len()
                && rope
                    .byte_slice(edit.from..edit.to)
                    .bytes()
                    .eq(edit.insert.bytes())
            {
                // A same-text replacement does not create a GPUI undo
                // entry and leaves the editor's redo branch available.
                continue;
            }
            changed = true;
            let saved = stack.filter(|_| !unmatched).and_then(|stack| {
                stack
                    .len()
                    .checked_sub(consumed + 1)
                    .and_then(|i| stack.get(i))
            });
            let replayed = saved.is_some_and(|saved| {
                saved.replay(&rope, &mut map, &span, edit, history == EditorHistory::Undo)
            });
            if replayed {
                consumed += 1;
            } else if span.lines.len() != span.inserted {
                let original = &map[span.lines.clone()];
                let replacement: Vec<_> = (0..span.inserted)
                    .map(|i| original.get(i).copied().unwrap_or(doc.eol))
                    .collect();
                if history == EditorHistory::Edit {
                    pending.push(Change {
                        shape: Shape::read(&rope, edit),
                        separators: Separators::Runs {
                            before: original.into(),
                            after: replacement.as_slice().into(),
                        },
                    });
                } else {
                    // A replay outside the retained range gets the normal
                    // insertion policy. Do not associate older metadata
                    // with a later, merely similar edit.
                    unmatched = true;
                }
                Arc::make_mut(&mut map).splice(span.lines.clone(), replacement);
            }
            span.replace(&mut rope, edit);
        }
        if !changed {
            return Ok(doc.edit_result(true));
        }
        if history != EditorHistory::Edit
            && let Some(reloaded) = &self.reloaded
            && rope == reloaded.text
        {
            map = reloaded.map.clone();
        }
        doc.rope = rope;
        doc.mixed_endings = Some(map);
        if history == EditorHistory::Edit {
            self.record(pending);
        } else if unmatched {
            self.undo.clear();
            self.redo.clear();
            self.retained = 0;
        } else {
            self.advance(history, consumed);
        }
        Ok(doc.finish_edit(true))
    }
}

impl AppState {
    /// Apply versioned native editor deltas and retain the physical endings
    /// that the editor's LF-only undo transaction cannot carry.
    pub fn apply_editor_edits(
        &self,
        revision: DocumentVersion,
        edits: &[Utf8Edit],
        endings: &mut EditorEndings,
        history: EditorHistory,
        planned: Option<ReplacementEndings>,
    ) -> Result<EditResult, String> {
        self.with_doc(revision.id, |doc| {
            endings.apply(doc, revision.version, edits, history, planned)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixed_document() -> Document {
        Document::from_loaded(
            1,
            "mixed.txt".into(),
            ccmp_io::load_bytes_as(b"a\r\nb\rc\nd\r\n", "UTF-8").unwrap(),
        )
    }

    fn edit(from: usize, to: usize, insert: &str) -> Utf8Edit {
        Utf8Edit {
            from,
            to,
            insert: insert.into(),
        }
    }

    fn apply(
        history: &mut EditorEndings,
        doc: &mut Document,
        action: EditorHistory,
        edits: &[Utf8Edit],
    ) {
        assert!(
            history
                .apply(doc, doc.version, edits, action, None)
                .unwrap()
                .applied
        );
    }

    #[test]
    fn grouped_replay_restores_each_original_separator_in_event_order() {
        let mut doc = mixed_document();
        let original = doc.mixed_endings.clone().unwrap();
        let mut history = EditorEndings::default();
        let removal = [edit(3, 4, ""), edit(4, 5, "")];
        let inverse = [edit(4, 4, "\n"), edit(3, 3, "\n")];
        apply(&mut history, &mut doc, EditorHistory::Edit, &removal);
        assert_eq!(doc.text(), "a\nbcd\n");
        assert_eq!(history.retained, 2);
        apply(&mut history, &mut doc, EditorHistory::Undo, &inverse);
        assert_eq!(doc.text(), "a\nb\nc\nd\n");
        assert_eq!(doc.mixed_endings.as_deref(), Some(original.as_ref()));
        apply(&mut history, &mut doc, EditorHistory::Redo, &removal);
        assert_eq!(
            doc.mixed_endings.unwrap().as_slice(),
            &[Eol::CrLf, Eol::CrLf]
        );
    }

    #[test]
    fn independent_edits_do_not_use_undo_metadata_and_no_ops_keep_redo() {
        let mut doc = mixed_document();
        let mut history = EditorEndings::default();
        let cut = [edit(3, 4, "")];
        let join = [edit(3, 3, "\n")];
        apply(&mut history, &mut doc, EditorHistory::Edit, &cut);
        apply(&mut history, &mut doc, EditorHistory::Undo, &join);
        apply(
            &mut history,
            &mut doc,
            EditorHistory::Edit,
            &[edit(0, 1, "a")],
        );
        assert_eq!(history.redo.len(), 1);
        apply(&mut history, &mut doc, EditorHistory::Redo, &cut);
        apply(&mut history, &mut doc, EditorHistory::Edit, &join);
        assert_eq!(doc.text(), "a\nb\nc\nd\n");
        assert_ne!(doc.eol, Eol::Cr);
        assert_eq!(doc.mixed_endings.as_ref().unwrap()[1], doc.eol);
    }

    #[test]
    fn invalid_batches_leave_text_endings_and_replay_state_untouched() {
        let mut doc = mixed_document();
        let map = doc.mixed_endings.clone().unwrap();
        let mut history = EditorEndings::default();
        apply(
            &mut history,
            &mut doc,
            EditorHistory::Edit,
            &[edit(3, 4, "")],
        );
        let result = history.apply(
            &mut doc,
            2,
            &[edit(3, 3, "\n"), edit(100, 100, "invalid")],
            EditorHistory::Undo,
            None,
        );
        assert!(result.is_err());
        assert_eq!(doc.version, 2);
        assert_eq!(doc.text(), "a\nbc\nd\n");
        assert_eq!(history.undo.len(), 1);
        assert!(history.redo.is_empty());
        apply(
            &mut history,
            &mut doc,
            EditorHistory::Undo,
            &[edit(3, 3, "\n")],
        );
        assert_eq!(doc.mixed_endings.as_deref(), Some(map.as_ref()));
    }
}

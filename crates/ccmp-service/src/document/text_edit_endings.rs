use serde::{Deserialize, Serialize};

use std::{borrow::Cow, ops::Range};

use crate::{MergeRevision, text_tools::text_digest};

use super::{
    AppState, DocMeta, DocView, Document, DocumentVersion, EditResult, Eol, Rope, Utf8Edit,
};

/// Optional metadata carried alongside CodeMirror's UTF-16 text changes.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TextEditEndings {
    Capture,
    Replay { edits: Vec<EndingEditReplay> },
    Copy { receipt: EndingEditReceipt },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndingEditReplay {
    receipt: EndingEditReceipt,
    undo: bool,
}

/// Only the changed suffix of each separator run is retained by the editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndingEditReceipt {
    doc_id: u64,
    format_version: u64,
    changes: Vec<EndingSplice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy: Option<EndingCopy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndingFormat {
    pub eol: Eol,
    pub mixed_eol: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EndingCopy {
    version: u64,
    start: usize,
    before: Vec<Eol>,
    after: Vec<Eol>,
    original: EndingFormat,
    result: EndingFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<CopyText>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CopyText {
    start: usize,
    before_bytes: usize,
    after_bytes: usize,
    before: [u8; 32],
    after: [u8; 32],
}

impl CopyText {
    fn new(rope: &Rope, edit: &Utf8Edit) -> Self {
        Self {
            start: edit.from,
            before_bytes: edit.to - edit.from,
            after_bytes: edit.insert.len(),
            before: text_digest(rope.byte_slice(edit.from..edit.to).chunks()),
            after: text_digest([edit.insert.as_str()]),
        }
    }

    fn matches(&self, rope: &Rope, edit: (usize, usize, &str), undo: bool) -> bool {
        let ((old_len, old), (new_len, new)) = if undo {
            (
                (self.after_bytes, self.after),
                (self.before_bytes, self.before),
            )
        } else {
            (
                (self.before_bytes, self.before),
                (self.after_bytes, self.after),
            )
        };
        let Some(end) = self.start.checked_add(old_len) else {
            return false;
        };
        let (from, to, insert) = edit;
        let (from, to) = (rope.char_to_byte(from), rope.char_to_byte(to));
        // GPUI can trim common text from a whole-buffer delta. The resulting
        // splice still has to produce exactly the planned bytes in this range.
        if self.start > from
            || to > end
            || (old_len - (to - from)).checked_add(insert.len()) != Some(new_len)
            || insert.contains('\r')
            || super::utf8_boundary(rope, self.start).is_err()
            || super::utf8_boundary(rope, end).is_err()
        {
            return false;
        }
        text_digest(rope.byte_slice(self.start..end).chunks()) == old
            && text_digest(
                rope.byte_slice(self.start..from)
                    .chunks()
                    .chain([insert])
                    .chain(rope.byte_slice(to..end).chunks()),
            ) == new
    }
}

pub struct PreparedStrictCopy {
    pub edit: Option<Utf8Edit>,
    pub receipt: Option<EndingEditReceipt>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndingCopyInput {
    doc_id: u64,
    version: u64,
    start: u32,
    end: u32,
}

impl EndingCopyInput {
    pub fn new(version: DocumentVersion, lines: Range<u32>) -> Self {
        Self {
            doc_id: version.id,
            version: version.version,
            start: lines.start,
            end: lines.end,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EndingSplice {
    pub(super) start: usize,
    pub(super) removed: Vec<Eol>,
    pub(super) added: usize,
}

impl EndingEditReceipt {
    pub(super) fn new(doc: &Document, changes: Vec<EndingSplice>) -> Option<Self> {
        (!changes.is_empty()).then_some(Self {
            doc_id: doc.id,
            format_version: doc.ending_format_version,
            changes,
            copy: None,
        })
    }
}

impl EndingEditReplay {
    pub(super) fn matches_format(&self, doc: &Document) -> bool {
        self.receipt.doc_id == doc.id && self.receipt.format_version == doc.ending_format_version
    }

    pub(super) fn copy(receipt: EndingEditReceipt, version: u64) -> Result<Self, String> {
        if receipt
            .copy
            .as_ref()
            .is_none_or(|copy| copy.version != version)
        {
            return Err("the line ending copy is out of date".into());
        }
        Ok(Self {
            receipt,
            undo: false,
        })
    }

    pub(super) fn is_copy(&self) -> bool {
        self.receipt.copy.is_some()
    }

    pub(super) fn matches_text_edit(&self, rope: &Rope, edit: (usize, usize, &str)) -> bool {
        self.receipt
            .copy
            .as_ref()
            .and_then(|copy| copy.text.as_ref())
            .is_some_and(|text| text.matches(rope, edit, self.undo))
    }

    pub(super) fn matches_copy_text(&self, rope: &Rope, edits: &[(usize, usize, &str)]) -> bool {
        match (
            self.receipt
                .copy
                .as_ref()
                .and_then(|copy| copy.text.as_ref()),
            edits,
        ) {
            (Some(text), [edit]) => text.matches(rope, *edit, self.undo),
            (None, []) => true,
            _ => false,
        }
    }

    pub(super) fn apply(
        &self,
        map: &mut Vec<Eol>,
        format: &mut EndingFormat,
    ) -> Result<(), String> {
        if let Some(copy) = &self.receipt.copy {
            let (old, new, before, after) = if self.undo {
                (&copy.after, &copy.before, copy.result, copy.original)
            } else {
                (&copy.before, &copy.after, copy.original, copy.result)
            };
            let range = separator_range(map, copy.start, old.len())?;
            if !self.receipt.changes.is_empty() || before != *format || &map[range.clone()] != old {
                return Err("copied line endings do not match the current document".into());
            }
            reserve_endings(map, new.len().saturating_sub(range.len()))?;
            map.splice(range, new.iter().copied());
            *format = after;
            return Ok(());
        }
        let preferred = format.eol;
        if self.undo {
            for splice in self.receipt.changes.iter().rev() {
                let range = separator_range(map, splice.start, splice.added)?;
                if map[range.clone()].iter().any(|eol| *eol != preferred) {
                    return Err("undo line endings do not match the current document".into());
                }
                reserve_endings(map, splice.removed.len().saturating_sub(range.len()))?;
                map.splice(range, splice.removed.iter().copied());
            }
        } else {
            for splice in &self.receipt.changes {
                let range = separator_range(map, splice.start, splice.removed.len())?;
                if map[range.clone()] != splice.removed {
                    return Err("redo line endings do not match the current document".into());
                }
                reserve_endings(map, splice.added.saturating_sub(range.len()))?;
                map.splice(range, std::iter::repeat_n(preferred, splice.added));
            }
        }
        Ok(())
    }
}

struct EndingSource {
    rope: Rope,
    endings: Option<super::EndingSnapshot>,
    format: EndingFormat,
    format_version: u64,
}

impl EndingSource {
    fn read(doc: &Document) -> Self {
        Self {
            rope: doc.rope.clone(),
            endings: doc.mixed_endings.clone().map(super::EndingSnapshot),
            format: doc.ending_format(),
            format_version: doc.ending_format_version,
        }
    }

    fn separator(&self, line: usize) -> Eol {
        self.endings
            .as_ref()
            .map_or(self.format.eol, |map| map.0[line])
    }

    fn separator_count(&self) -> usize {
        self.rope.len_lines().saturating_sub(1)
    }
}

impl AppState {
    pub(crate) fn prepare_merge_ending_copy(
        &self,
        revision: MergeRevision,
        before: &str,
        after: &str,
        new: Vec<Eol>,
    ) -> Result<Option<EndingEditReceipt>, String> {
        let (original, format_version, old, count) = {
            let docs = self
                .docs
                .lock()
                .map_err(|_| "document registry is poisoned")?;
            let result = Self::checked_merge_target(&docs, revision.ids, revision.versions)?;
            (
                result.ending_format(),
                result.ending_format_version,
                result.mixed_endings.clone(),
                result.line_count.saturating_sub(1) as usize,
            )
        };
        let old = old.as_deref().map_or_else(
            || Cow::Owned(vec![original.eol; count]),
            |styles| Cow::Borrowed(styles.as_slice()),
        );
        let changed_text = before != after;
        if !changed_text && old.as_ref() == new.as_slice() {
            return Ok(None);
        }
        let first = new.first().copied().unwrap_or(original.eol);
        let mixed_eol = new.iter().any(|&ending| ending != first);
        let result = EndingFormat {
            eol: if mixed_eol { original.eol } else { first },
            mixed_eol,
        };
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        Ok(Some(EndingEditReceipt {
            doc_id: revision.ids[1],
            format_version,
            changes: Vec::new(),
            copy: Some(EndingCopy {
                version: revision.versions[1],
                start: prefix,
                before: old[prefix..old.len() - suffix].to_vec(),
                after: new[prefix..new.len() - suffix].to_vec(),
                original,
                result,
                // The web editor resynchronizes the full buffer. GPUI may
                // submit a smaller edit, but both must produce these bytes.
                text: changed_text.then(|| CopyText {
                    start: 0,
                    before_bytes: before.len(),
                    after_bytes: after.len(),
                    before: text_digest([before]),
                    after: text_digest([after]),
                }),
            }),
        }))
    }

    pub(crate) fn apply_merged_ending_copy(
        &self,
        revision: MergeRevision,
        text: String,
        receipt: EndingEditReceipt,
    ) -> Result<(DocView, EndingEditReceipt), String> {
        let mut docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        Self::checked_merge_target(&docs, revision.ids, revision.versions)?;
        let result = docs
            .get_mut(&revision.ids[1])
            .expect("validated merge document");
        let changed = receipt
            .copy
            .as_ref()
            .is_some_and(|copy| copy.text.is_some());
        let replay = EndingEditReplay::copy(receipt, revision.versions[1])?;
        let edit = changed.then(|| (0, result.rope.len_chars(), text.as_str()));
        result.apply_ending_replays(edit.as_slice(), std::slice::from_ref(&replay))?;
        Ok((
            DocView {
                meta: result.meta(),
                text,
            },
            replay.receipt,
        ))
    }

    pub fn prepare_ending_copy(
        &self,
        source: EndingCopyInput,
        target: EndingCopyInput,
    ) -> Result<Option<EndingEditReceipt>, String> {
        Ok(self.prepare_strict_copy(source, target)?.receipt)
    }

    /// Splice normalized text and the associated physical separators as one
    /// versioned edit. Either part may be unchanged.
    pub fn prepare_strict_copy(
        &self,
        source: EndingCopyInput,
        target: EndingCopyInput,
    ) -> Result<PreparedStrictCopy, String> {
        let (incoming, destination) = {
            let docs = self
                .docs
                .lock()
                .map_err(|_| "document registry is poisoned")?;
            let source_doc = docs.get(&source.doc_id).ok_or("unknown source document")?;
            let target_doc = docs
                .get(&target.doc_id)
                .ok_or("unknown destination document")?;
            if source.version != source_doc.version || !target_doc.accepts_edit(target.version)? {
                return Err("the line ending copy is out of date".into());
            }
            (
                EndingSource::read(source_doc),
                EndingSource::read(target_doc),
            )
        };
        let from = source.start as usize..source.end as usize;
        let to = target.start as usize..target.end as usize;
        let (edit, first, end, added) = if from == (0..incoming.rope.len_lines())
            && to == (0..destination.rope.len_lines())
        {
            // The whole-document path compares ropes before allocating
            // text. A separator-only copy never needs a flat string.
            let edit = crate::line_edit::line_block_edit(
                &incoming.rope,
                from.clone(),
                &destination.rope,
                to.clone(),
            )?;
            (
                edit,
                0,
                destination.separator_count(),
                incoming.separator_count(),
            )
        } else {
            let edit = crate::line_edit::line_block_replacement(
                &incoming.rope,
                from.clone(),
                &destination.rope,
                to.clone(),
            )?;
            let first = destination.rope.byte_to_line(edit.from);
            let end = destination.rope.byte_to_line(edit.to);
            let added = edit.insert.bytes().filter(|&byte| byte == b'\n').count();
            let changed = destination.rope.byte_slice(edit.from..edit.to) != edit.insert.as_str();
            (changed.then_some(edit), first, end, added)
        };
        let before: Vec<_> = (first..end)
            .map(|line| destination.separator(line))
            .collect();
        let preferred = destination.format.eol;
        // A splice that adds just the final display row adds a physical
        // separator after the preceding source line.
        let trailing_only = incoming.separator_count() > 0
            && from.start == incoming.separator_count()
            && from.end == incoming.rope.len_lines()
            && to.is_empty()
            && to.start == destination.rope.len_lines();
        let leading = usize::from(to.start == destination.rope.len_lines() && !trailing_only);
        let copy_start = from.start - usize::from(trailing_only);
        let copied = copy_start..from.end.min(incoming.separator_count());
        let after: Vec<_> = std::iter::repeat_n(preferred, leading)
            .chain(copied.map(|line| incoming.separator(line)))
            .chain(std::iter::repeat(preferred))
            .take(added)
            .collect();
        let count = destination.separator_count() - before.len() + after.len();
        let after_at = |row| match row {
            row if row < first => destination.separator(row),
            row if row < first + after.len() => after[row - first],
            _ => destination.separator(row - after.len() + before.len()),
        };
        // Bare CR followed immediately by LF would decode as one separator.
        // Check the replacement and either boundary in the resulting text.
        let affected = first.max(1)..(first + after.len() + 1).min(count);
        let mut ambiguous =
            affected.filter(|&row| after_at(row - 1) == Eol::Cr && after_at(row) == Eol::Lf);
        if let Some(row) = ambiguous.next() {
            let mut staged = destination.rope.clone();
            if let Some(edit) = &edit {
                let from = staged.byte_to_char(edit.from);
                let to = staged.byte_to_char(edit.to);
                staged.remove(from..to);
                staged.insert(from, &edit.insert);
            }
            if std::iter::once(row)
                .chain(ambiguous)
                .any(|row| staged.line(row).len_bytes() == 1)
            {
                return Err("these line endings would merge an adjacent empty line".into());
            }
        }
        let first_style = if count == 0 { preferred } else { after_at(0) };
        let uniform = if let Some(endings) = &destination.endings {
            // Check the three contiguous runs in the resulting separator map.
            // An odd separator at EOF is common in otherwise uniform files.
            let runs = [&endings.0[..first], &after[..], &endings.0[end..]];
            runs.iter()
                .all(|run| run.last().is_none_or(|&e| e == first_style))
                && runs.iter().all(|run| run.iter().all(|&e| e == first_style))
        } else {
            (count == after.len() || first_style == preferred)
                && after.iter().all(|&ending| ending == first_style)
        };
        let result = if uniform {
            EndingFormat {
                eol: first_style,
                mixed_eol: false,
            }
        } else {
            EndingFormat {
                mixed_eol: true,
                ..destination.format
            }
        };
        let changes_style = result != destination.format
            || after
                .iter()
                .enumerate()
                .any(|(index, ending)| *ending != before.get(index).copied().unwrap_or(preferred));
        let receipt = changes_style.then(|| EndingEditReceipt {
            doc_id: target.doc_id,
            format_version: destination.format_version,
            changes: Vec::new(),
            copy: Some(EndingCopy {
                version: target.version,
                start: first,
                before,
                after,
                original: destination.format,
                result,
                text: edit
                    .as_ref()
                    .map(|edit| CopyText::new(&destination.rope, edit)),
            }),
        });
        Ok(PreparedStrictCopy { edit, receipt })
    }

    pub fn edit_ending_copy(
        &self,
        revision: DocumentVersion,
        receipt: EndingEditReceipt,
        undo: Option<bool>,
    ) -> Result<DocMeta, String> {
        self.with_doc(revision.id, |doc| {
            let request = match undo {
                None => TextEditEndings::Copy { receipt },
                Some(undo) => TextEditEndings::Replay {
                    edits: vec![EndingEditReplay { receipt, undo }],
                },
            };
            if !doc
                .apply_text_edits(revision.version, &[], Some(request))?
                .applied
            {
                return Err("the line ending copy is out of date".into());
            }
            Ok(doc.meta())
        })
    }

    pub fn apply_native_ending_copy(
        &self,
        revision: DocumentVersion,
        edits: &[Utf8Edit],
        receipt: &EndingEditReceipt,
        undo: Option<bool>,
    ) -> Result<Option<EditResult>, String> {
        self.with_doc(revision.id, |doc| {
            if !doc.accepts_edit(revision.version)? {
                return Ok(Some(doc.edit_result(false)));
            }
            let replay = match undo {
                None => EndingEditReplay::copy(receipt.clone(), revision.version)?,
                Some(undo) => EndingEditReplay {
                    receipt: receipt.clone(),
                    undo,
                },
            };
            if undo.is_some() && !replay.matches_format(doc) {
                // An explicit format conversion supersedes older separator
                // history. The editor can still undo or redo the text.
                return Ok(None);
            }
            let [edit] = edits else {
                return Err("expected one copied text edit".into());
            };
            if edit.from > edit.to {
                return Err("invalid edit range".into());
            }
            let from = super::utf8_boundary(&doc.rope, edit.from)?;
            let to = super::utf8_boundary(&doc.rope, edit.to)?;
            if undo.is_some()
                && !replay.matches_text_edit(&doc.rope, (from, to, edit.insert.as_str()))
            {
                // Undo can first replay a normal edit before reaching the
                // copied block. A different range cannot consume its receipt.
                return Ok(None);
            }
            doc.apply_ending_replays(&[(from, to, edit.insert.as_str())], &[replay])
                .map(Some)
        })
    }
}

fn reserve_endings(map: &mut Vec<Eol>, growth: usize) -> Result<(), String> {
    map.try_reserve(growth)
        .map_err(|_| "line ending replay exceeds available capacity".into())
}

fn separator_range(
    map: &[Eol],
    start: usize,
    count: usize,
) -> Result<std::ops::Range<usize>, String> {
    let end = start
        .checked_add(count)
        .filter(|end| *end <= map.len())
        .ok_or("line ending replay is outside the current document")?;
    Ok(start..end)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{AppState, LoadTextOptions, TextEdit, register_files};

    fn edit(from: usize, to: usize, insert: &str) -> TextEdit {
        TextEdit {
            from,
            to,
            insert: insert.into(),
        }
    }

    fn replay(receipts: &[EndingEditReceipt], undo: bool) -> TextEditEndings {
        TextEditEndings::Replay {
            edits: receipts
                .iter()
                .cloned()
                .map(|receipt| EndingEditReplay { receipt, undo })
                .collect(),
        }
    }

    #[test]
    fn strict_copy_applies_and_replays_only_the_selected_separators() {
        let directory = tempfile::tempdir().unwrap();
        let left = directory.path().join("来源.txt");
        let right = directory.path().join("目标.txt");
        let source = "首行\r\n甲🧪\n尾\r\n";
        let original = "\u{feff}首行\r\n甲🧪\r\n尾\r\n";
        fs::write(&left, source).unwrap();
        fs::write(&right, original).unwrap();
        let state = AppState::new();
        let [left_doc, right_doc] =
            register_files(&state, [&left, &right], LoadTextOptions::default(), None).unwrap();
        let ids = [left_doc.meta.doc_id, right_doc.meta.doc_id];
        let compare = || {
            crate::compare_pair(
                &state,
                ids,
                None,
                crate::PairOptions {
                    compare_eol: true,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let diff = compare();
        assert_eq!(diff.chunks.len(), 1);
        let chunk = &diff.chunks[0];
        let from = EndingCopyInput::new((&left_doc.meta).into(), chunk.base_start..chunk.base_end);
        let to = EndingCopyInput::new(
            (&right_doc.meta).into(),
            chunk.target_start..chunk.target_end,
        );
        assert_eq!(from.start, 1);
        assert!(
            state
                .prepare_copy(
                    ids,
                    [from.version, to.version],
                    chunk,
                    crate::CopyDirection::LeftToRight
                )
                .unwrap()
                .is_none()
        );
        let receipt = state.prepare_ending_copy(from, to).unwrap().unwrap();
        state.set_readonly(ids[1], true).unwrap();
        assert!(state.prepare_ending_copy(from, to).is_err());
        assert!(
            state
                .edit_ending_copy((&right_doc.meta).into(), receipt.clone(), None)
                .is_err()
        );
        state.set_readonly(ids[1], false).unwrap();

        let after = state
            .edit_ending_copy((&right_doc.meta).into(), receipt.clone(), None)
            .unwrap();
        assert!(after.mixed_eol && after.dirty);
        assert_eq!(state.text(ids[1]).unwrap(), right_doc.text);
        assert!(compare().chunks.is_empty());
        assert!(
            state
                .edit_ending_copy((&after).into(), receipt.clone(), None)
                .is_err()
        );
        state.save(ids[1], None, false).unwrap();
        assert_eq!(
            fs::read(&right).unwrap(),
            format!("\u{feff}{source}").as_bytes()
        );

        let undo = state
            .edit_ending_copy((&after).into(), receipt.clone(), Some(true))
            .unwrap();
        assert!(!undo.mixed_eol && undo.eol == "crlf");
        assert_eq!(compare().chunks.len(), 1);
        state.save(ids[1], None, false).unwrap();
        assert_eq!(fs::read(&right).unwrap(), original.as_bytes());
        state
            .edit_ending_copy((&undo).into(), receipt, Some(false))
            .unwrap();
        assert!(compare().chunks.is_empty());
    }

    #[test]
    fn strict_copy_counts_separators_in_the_prefix_replacement_and_suffix() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ["source.txt", "target.txt"].map(|name| directory.path().join(name));
        let content = |odd: &[usize]| {
            (0..12)
                .map(|line| if odd.contains(&line) { "x\n" } else { "x\r\n" })
                .chain(["end"])
                .collect::<String>()
        };
        for (source, target, expected) in [
            (vec![], vec![2, 5], vec![2]),
            (vec![5], vec![6], vec![5]),
            (vec![], vec![5, 9], vec![9]),
            (vec![], vec![5], vec![]),
        ] {
            fs::write(&paths[0], content(&source)).unwrap();
            fs::write(&paths[1], content(&target)).unwrap();
            let state = AppState::new();
            let [left, right] = register_files(
                &state,
                paths.each_ref().map(|p| p.as_path()),
                LoadTextOptions::default(),
                None,
            )
            .unwrap();
            let copy = state
                .prepare_strict_copy(
                    EndingCopyInput::new((&left.meta).into(), 4..8),
                    EndingCopyInput::new((&right.meta).into(), 4..8),
                )
                .unwrap();
            assert!(copy.edit.is_none());
            let meta = state
                .edit_ending_copy((&right.meta).into(), copy.receipt.unwrap(), None)
                .unwrap();
            assert_eq!(meta.mixed_eol, !expected.is_empty());
            state.save(meta.doc_id, None, false).unwrap();
            assert_eq!(fs::read(&paths[1]).unwrap(), content(&expected).as_bytes());
        }
    }

    #[test]
    fn strict_copy_moves_text_and_separators_in_each_direction() {
        let a = "头\r\n新🧪\n新增\r锚\r\n尾";
        let b = "头\r\n旧🙂\r\n锚\r\n尾";
        for (source, target) in [(a, b), (b, a), ("新🧪\n", "旧🙂\r\n")] {
            let directory = tempfile::tempdir().unwrap();
            let left = directory.path().join("来源.txt");
            let right = directory.path().join("结果.txt");
            let original = format!("\u{feff}{target}");
            fs::write(&left, source).unwrap();
            fs::write(&right, &original).unwrap();
            let state = AppState::new();
            let [left_doc, right_doc] =
                register_files(&state, [&left, &right], LoadTextOptions::default(), None).unwrap();
            let ids = [left_doc.meta.doc_id, right_doc.meta.doc_id];
            let compare = || {
                crate::compare_pair(
                    &state,
                    ids,
                    None,
                    crate::PairOptions {
                        compare_eol: true,
                        ..Default::default()
                    },
                )
                .unwrap()
            };
            let diff = compare();
            let [chunk] = diff.chunks.as_slice() else {
                panic!("expected one changed block")
            };
            let from =
                EndingCopyInput::new((&left_doc.meta).into(), chunk.base_start..chunk.base_end);
            let to = EndingCopyInput::new(
                (&right_doc.meta).into(),
                chunk.target_start..chunk.target_end,
            );
            let plan = state.prepare_strict_copy(from, to).unwrap();
            let patch = plan.edit.unwrap();
            let receipt = plan.receipt.unwrap();
            let begin = right_doc.text[..patch.from].encode_utf16().count();
            let removed = &right_doc.text[patch.from..patch.to];
            let forward = edit(begin, begin + removed.encode_utf16().count(), &patch.insert);
            let inverse = edit(begin, begin + patch.insert.encode_utf16().count(), removed);
            let copy = || TextEditEndings::Copy {
                receipt: receipt.clone(),
            };
            state
                .with_doc(ids[1], |doc| {
                    assert!(
                        doc.apply_text_edits(
                            to.version,
                            &[edit(
                                forward.from,
                                forward.to,
                                &format!("偏{}", patch.insert)
                            )],
                            Some(copy()),
                        )
                        .is_err()
                    );
                    assert_eq!(doc.text(), right_doc.text);
                    assert_eq!(doc.version, to.version);
                    Ok(())
                })
                .unwrap();
            for (index, expected) in [
                format!("\u{feff}{source}"),
                original,
                format!("\u{feff}{source}"),
            ]
            .into_iter()
            .enumerate()
            {
                let request = match index {
                    0 => copy(),
                    1 => replay(std::slice::from_ref(&receipt), true),
                    _ => replay(std::slice::from_ref(&receipt), false),
                };
                let delta = if index == 1 { &inverse } else { &forward };
                let version = to.version + index as u64;
                assert!(
                    state
                        .with_doc(ids[1], |doc| {
                            doc.apply_text_edits(
                                version,
                                std::slice::from_ref(delta),
                                Some(request),
                            )
                        })
                        .unwrap()
                        .applied
                );
                state.save(ids[1], None, false).unwrap();
                assert_eq!(compare().chunks.is_empty(), index != 1);
                assert_eq!(fs::read(&right).unwrap(), expected.as_bytes());
            }
            assert_eq!(fs::read(&left).unwrap(), source.as_bytes());
        }
    }

    #[test]
    fn strict_final_ending_splices_once_in_pairs_and_merges() {
        let directory = tempfile::tempdir().unwrap();
        let paths =
            ["source.txt", "result.txt", "remote.txt"].map(|name| directory.path().join(name));
        for (source, original, pinned) in [
            ("头\r\n尾🧪\r", "头\r\n尾🧪", false),
            ("头\r\n新🧪\n", "头\r\n旧🙂", false),
            ("头\r\n尾🧪", "头\r\n尾🧪\r", false),
            ("\r", "", false),
            ("", "\r", false),
            ("头\r\n尾🧪\r", "头\r\n尾🧪", true),
        ] {
            let original_with_bom = format!("\u{feff}{original}");
            let copied_with_bom = format!("\u{feff}{source}");
            for (path, contents) in paths.iter().zip([source, &original_with_bom, source]) {
                fs::write(path, contents).unwrap();
            }
            let state = AppState::new();
            let docs = register_files(
                &state,
                paths.each_ref().map(|path| path.as_path()),
                LoadTextOptions::default(),
                None,
            )
            .unwrap();
            let ids = docs.each_ref().map(|doc| doc.meta.doc_id);
            let [source_doc, destination, _] = &docs;
            let sync = [ccmp_core::SyncPoint { base: 1, target: 1 }];
            let options = crate::PairOptions {
                compare_eol: true,
                sync_points: if pinned { &sync } else { &[] },
                ..Default::default()
            };
            let pair = || crate::compare_pair(&state, [ids[0], ids[1]], None, options).unwrap();
            let ignore_blank = || {
                crate::compare_pair(
                    &state,
                    [ids[0], ids[1]],
                    None,
                    crate::PairOptions {
                        ignore_blank_lines: true,
                        ..options
                    },
                )
                .unwrap()
            };
            let triple = || crate::compare_triple(&state, ids, None, true).unwrap();
            let before = pair();
            let [chunk] = before.chunks.as_slice() else {
                panic!("{source:?} {original:?}: {:?}", before.chunks)
            };
            let merge = triple();
            let changes: Vec<_> = merge
                .chunks
                .iter()
                .filter(|chunk| chunk.kind != "equal")
                .collect();
            let [adopt] = changes.as_slice() else {
                panic!("{source:?} {original:?}: {:?}", merge.chunks)
            };
            let source_lines = chunk.base_start..chunk.base_end;
            let target_lines = chunk.target_start..chunk.target_end;
            assert_eq!(source_lines, adopt.lines(crate::MergePane::Local));
            assert_eq!(target_lines, adopt.lines(crate::MergePane::Result));
            if source.contains("头") {
                let ignored = ignore_blank();
                assert_eq!(ignored.chunks, before.chunks);
                assert_eq!(
                    (ignored.added, ignored.removed),
                    (before.added, before.removed)
                );
            }
            let source_version = DocumentVersion::from(&source_doc.meta);
            let target_version = DocumentVersion::from(&destination.meta);
            let plan = state
                .prepare_strict_copy(
                    EndingCopyInput::new(source_version, source_lines),
                    EndingCopyInput::new(target_version, target_lines),
                )
                .unwrap();
            let change = plan.edit.unwrap();
            let inverse = Utf8Edit {
                from: change.from,
                to: change.from + change.insert.len(),
                insert: destination.text[change.from..change.to].into(),
            };
            for (index, expected) in [&copied_with_bom, &original_with_bom, &copied_with_bom]
                .into_iter()
                .enumerate()
            {
                let version = DocumentVersion {
                    version: target_version.version + index as u64,
                    ..target_version
                };
                let delta = if index == 1 { &inverse } else { &change };
                let edits = std::slice::from_ref(delta);
                let undo = [None, Some(true), Some(false)][index];
                let updated = match &plan.receipt {
                    Some(receipt) => state
                        .apply_native_ending_copy(version, edits, receipt, undo)
                        .unwrap()
                        .unwrap(),
                    None => state
                        .apply_utf8_edits(version.id, version.version, edits)
                        .unwrap(),
                };
                assert!(updated.applied);
                state.save(version.id, None, false).unwrap();
                assert_eq!(fs::read(&paths[1]).unwrap(), expected.as_bytes());
                assert_eq!(pair().chunks.is_empty(), index != 1);
                if source.contains("头") {
                    assert_eq!(ignore_blank().chunks.is_empty(), index != 1);
                }
                assert_eq!(
                    triple().chunks.iter().all(|chunk| chunk.kind == "equal"),
                    index != 1
                );
            }
            assert_eq!(fs::read(&paths[0]).unwrap(), source.as_bytes());
            assert_eq!(fs::read(&paths[2]).unwrap(), source.as_bytes());
        }
    }

    #[test]
    fn native_copy_receipt_ignores_unrelated_history_and_explicit_format_changes() {
        let state = AppState::new();
        let files = tempfile::tempdir().unwrap();
        let path = |name| files.path().join(name);
        let [source, target] = [path("source.txt"), path("target.txt")];
        fs::write(&source, b"head\r\nnew\nend").unwrap();
        fs::write(&target, b"head\r\nold\r\nend").unwrap();
        let [source, target] =
            register_files(&state, [&source, &target], LoadTextOptions::default(), None).unwrap();
        let version = DocumentVersion::from(&target.meta);
        let plan = state
            .prepare_strict_copy(
                EndingCopyInput::new((&source.meta).into(), 1..2),
                EndingCopyInput::new(version, 1..2),
            )
            .unwrap();
        let receipt = plan.receipt.unwrap();
        let patch = plan.edit.unwrap();
        let inverse = Utf8Edit {
            from: patch.from,
            to: patch.from + patch.insert.len(),
            insert: "old\n".into(),
        };
        let applied = state
            .apply_native_ending_copy(version, &[patch], &receipt, None)
            .unwrap()
            .unwrap();
        let current = DocumentVersion {
            version: applied.version,
            ..version
        };
        let unrelated = Utf8Edit {
            from: 0,
            to: 0,
            insert: "prefix".into(),
        };
        assert!(
            state
                .apply_native_ending_copy(current, &[unrelated], &receipt, Some(true))
                .unwrap()
                .is_none()
        );
        assert_eq!(state.text(current.id).unwrap(), "head\nnew\nend");
        let changed = state
            .with_doc(current.id, |doc| doc.set_endings(Eol::Cr, current.version))
            .unwrap();
        let current = DocumentVersion::from(&changed);
        assert!(
            state
                .apply_native_ending_copy(
                    current,
                    std::slice::from_ref(&inverse),
                    &receipt,
                    Some(true)
                )
                .unwrap()
                .is_none()
        );
        let updated = state
            .apply_utf8_edits(current.id, current.version, &[inverse])
            .unwrap();
        assert!(updated.applied);
        state.save(current.id, None, false).unwrap();
        assert_eq!(fs::read(path("target.txt")).unwrap(), b"head\rold\rend");
    }

    #[test]
    fn exact_copy_rejects_a_boundary_that_would_absorb_an_empty_line() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let target = directory.path().join("target.txt");
        fs::write(&source, b"head\r\r\ntail\r\n").unwrap();
        fs::write(&target, b"head\n\ntail\n").unwrap();
        let state = AppState::new();
        let [source, target] =
            register_files(&state, [&source, &target], LoadTextOptions::default(), None).unwrap();
        let prepare = |end| {
            state.prepare_ending_copy(
                EndingCopyInput::new((&source.meta).into(), 0..end),
                EndingCopyInput::new((&target.meta).into(), 0..end),
            )
        };
        assert!(prepare(1).unwrap_err().contains("empty line"));
        let receipt = prepare(3).unwrap().unwrap();
        let after = state
            .edit_ending_copy((&target.meta).into(), receipt.clone(), None)
            .unwrap();
        assert!(after.mixed_eol);
        let restored = state
            .edit_ending_copy((&after).into(), receipt, Some(true))
            .unwrap();
        assert!(!restored.mixed_eol && restored.eol == "lf");
    }

    #[test]
    fn grouped_utf16_undo_and_redo_save_the_same_mixed_endings_and_bom() {
        let original = "\u{feff}头🧪\r\n甲\n\r乙\r\n";
        let updated = "\u{feff}头🧪\r\n甲乙\r\n";
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("混合换行.txt");
        fs::write(&path, original).unwrap();
        let state = AppState::new();
        let [view] = register_files(&state, [&path], LoadTextOptions::default(), None).unwrap();
        let id = view.meta.doc_id;
        let mut version = view.meta.version;
        let from = "头🧪\n甲".encode_utf16().count();
        let mut receipts = Vec::new();
        for _ in 0..2 {
            let result = state
                .with_doc(id, |doc| {
                    doc.apply_text_edits(
                        version,
                        &[edit(from, from + 1, "")],
                        Some(TextEditEndings::Capture),
                    )
                })
                .unwrap();
            version = result.version;
            receipts.push(result.ending_receipt.unwrap());
        }
        state.save(id, None, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), updated.as_bytes());

        receipts.reverse();
        let undo = state
            .with_doc(id, |doc| {
                doc.apply_text_edits(
                    version,
                    &[edit(from, from, "\n\n")],
                    Some(replay(&receipts, true)),
                )
            })
            .unwrap();
        state.save(id, None, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());

        receipts.reverse();
        state
            .with_doc(id, |doc| {
                doc.apply_text_edits(
                    undo.version,
                    &[edit(from, from + 2, "")],
                    Some(replay(&receipts, false)),
                )
            })
            .unwrap();
        state.save(id, None, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), updated.as_bytes());
    }

    #[test]
    fn ending_receipts_are_versioned_and_an_invalid_group_is_atomic() {
        let mut doc = Document::from_loaded(
            1,
            "mixed.txt".into(),
            ccmp_io::load_bytes_as(b"a\r\nb\rc\nd\r\n", "UTF-8").unwrap(),
        );
        let receipt = doc
            .apply_text_edits(1, &[edit(3, 4, "")], Some(TextEditEndings::Capture))
            .unwrap()
            .ending_receipt
            .unwrap();
        let original_map = doc.mixed_endings.clone();
        let original_text = doc.text();
        let insert = [edit(3, 3, "\n")];
        assert!(
            !doc.apply_text_edits(
                1,
                &insert,
                Some(replay(std::slice::from_ref(&receipt), true))
            )
            .unwrap()
            .applied
        );

        let mut corrupt = receipt.clone();
        corrupt.changes[0].start = usize::MAX;
        assert!(
            doc.apply_text_edits(2, &insert, Some(replay(&[receipt.clone(), corrupt], true)))
                .is_err()
        );
        assert_eq!(doc.version, 2);
        assert_eq!(doc.text(), original_text);
        assert_eq!(doc.mixed_endings, original_map);

        let format = doc.set_endings(Eol::Lf, 2).unwrap();
        doc.apply_text_edits(format.version, &insert, Some(replay(&[receipt], true)))
            .unwrap();
        assert_eq!(doc.text(), "a\nb\nc\nd\n");
        assert_eq!(doc.eol, Eol::Lf);
        assert!(doc.mixed_endings.is_none());
    }
}

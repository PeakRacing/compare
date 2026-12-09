//! In-memory document registry.
//!
//! Owns the authoritative text independently of the desktop editor. The
//! web editor sends UTF-16 deltas; native editors can send UTF-8 byte deltas.
//! Save and diff operations use versioned snapshots of these buffers.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::{borrow::Cow, collections::HashMap};

use ccmp_core::DiffSide;
use ccmp_io::{Bom, Eol, FileFingerprint, IoError, LoadedText};
use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::text_tools::{ReplacementEndings, text_digest};

mod ending_history;
mod text_edit_endings;
#[cfg(feature = "trash")]
mod trash_confirmation;
#[cfg(all(test, feature = "trash", any(unix, windows)))]
mod trash_confirmation_tests;
#[cfg(feature = "trash")]
use trash_confirmation::PendingDocumentTrash;

pub use ending_history::{EditorEndings, EditorHistory};
pub use text_edit_endings::{
    EndingCopyInput, EndingEditReceipt, EndingFormat, PreparedStrictCopy, TextEditEndings,
};
use text_edit_endings::{EndingEditReplay, EndingSplice};

/// One CodeMirror change: replace `from..to` (UTF-16 code units) with `insert`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEdit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

/// A native edit in UTF-8 bytes. Each range is relative to the document
/// produced by the preceding edit in the same batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Utf8Edit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentVersion {
    pub id: u64,
    pub version: u64,
}

impl From<&DocMeta> for DocumentVersion {
    fn from(meta: &DocMeta) -> Self {
        Self {
            id: meta.doc_id,
            version: meta.version,
        }
    }
}

/// Immutable, cheap to take while the registry is locked. A worker can borrow
/// the indexed text when present or flatten the edited Rope outside the lock.
pub struct TextSnapshot {
    source: SnapshotText,
    pub(crate) endings: Option<EndingSnapshot>,
    pub(crate) preferred: Eol,
}

enum SnapshotText {
    Indexed(Arc<DiffSide>),
    Rope(Rope),
}

enum DiffSnapshot {
    Cached(Arc<DiffSide>),
    Build {
        version: u64,
        previous: Option<Arc<DiffSide>>,
        edited: Option<Rope>,
        eol: Eol,
        endings: Option<Arc<Vec<Eol>>>,
    },
}

impl TextSnapshot {
    pub(crate) fn as_str(&self) -> Option<&str> {
        match &self.source {
            SnapshotText::Indexed(index) => Some(index.text()),
            SnapshotText::Rope(rope) => rope.slice(..).as_str(),
        }
    }

    pub fn text(&self) -> Cow<'_, str> {
        if let Some(text) = self.as_str() {
            return Cow::Borrowed(text);
        }
        match &self.source {
            SnapshotText::Rope(rope) => Cow::Owned(rope.to_string()),
            SnapshotText::Indexed(index) => Cow::Borrowed(index.text()),
        }
    }
}

/// A line-ending map captured or produced for a known version of a mixed file.
#[derive(Clone)]
pub struct EndingSnapshot(pub(crate) Arc<Vec<Eol>>);

impl EndingSnapshot {
    pub fn line_break_count(&self) -> usize {
        self.0.len()
    }
}

/// How a structural edit rearranges the separators of a mixed-ending file.
pub enum LineEndingEdit {
    /// Copy these separators into the insertion. The remaining new
    /// separators use the document's preferred ending.
    Copy {
        source: Range<usize>,
        insert_at: usize,
    },
    /// Place runs of original separators at offsets inside a replacement
    /// spanning several line blocks. Gaps receive the preferred ending.
    Copies(Vec<(usize, Range<usize>)>),
    /// Rotate the separators inside a span when moving a block past a row.
    RotateLeft(usize),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocMeta {
    pub doc_id: u64,
    pub path: String,
    pub name: String,
    pub encoding: String,
    pub encoding_override: Option<String>,
    pub eol: String,
    pub bom: String,
    pub readonly: bool,
    pub dirty: bool,
    pub version: u64,
    pub line_count: u32,
    pub byte_length: usize,
    pub mixed_eol: bool,
    pub lossy: bool,
    pub protected: bool,
    pub has_backing_file: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocView {
    #[serde(flatten)]
    pub meta: DocMeta,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditResult {
    pub version: u64,
    pub dirty: bool,
    pub line_count: u32,
    pub byte_length: usize,
    /// False when `base_version` was stale; the caller should resync its text.
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ending_receipt: Option<EndingEditReceipt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ending_format: Option<EndingFormat>,
}

pub struct Document {
    pub id: u64,
    pub path: PathBuf,
    pub rope: Rope,
    pub encoding: String,
    pub eol: Eol,
    pub bom: Bom,
    pub readonly: bool,
    pub version: u64,
    pub saved_version: u64,
    pub line_count: u32,
    pub mixed_eol: bool,
    pub lossy: bool,
    pub protected: bool,
    pub origin: Option<(PathBuf, FileFingerprint)>,
    pub encoding_override: Option<String>,
    pub archive_lease: Option<Arc<dyn Send + Sync>>,
    pub(crate) force_text: bool,
    mixed_endings: Option<Arc<Vec<Eol>>>,
    ending_format_version: u64,
    io_gate: Arc<Mutex<()>>,
    #[cfg(feature = "trash")]
    pending_trash: Option<PendingDocumentTrash>,
    // Keep one previous version as a reindexing seed. Readers that
    // need the current text must use current_index or the Rope.
    indexed: Option<(u64, Arc<DiffSide>)>,
    indexed_endings: Option<Arc<DiffSide>>,
}

impl Document {
    pub fn from_loaded(id: u64, path: PathBuf, loaded: LoadedText) -> Self {
        let line_count = loaded.line_count;
        let rope = Rope::from_str(&loaded.text);
        let indexed = Some((1, Arc::new(DiffSide::new(loaded.text))));
        Self {
            id,
            path,
            rope,
            encoding: loaded.encoding,
            eol: loaded.eol,
            bom: loaded.bom,
            readonly: false,
            version: 1,
            saved_version: 1,
            line_count,
            mixed_eol: loaded.mixed_eol,
            lossy: loaded.lossy,
            protected: false,
            origin: None,
            encoding_override: None,
            archive_lease: None,
            force_text: false,
            mixed_endings: loaded.mixed_endings.map(Arc::new),
            ending_format_version: 1,
            io_gate: Arc::new(Mutex::new(())),
            #[cfg(feature = "trash")]
            pending_trash: None,
            indexed,
            indexed_endings: None,
        }
    }

    pub fn text(&self) -> String {
        self.current_index()
            .map_or_else(|| self.rope.to_string(), |side| side.text().to_owned())
    }

    fn current_index(&self) -> Option<&Arc<DiffSide>> {
        self.indexed
            .as_ref()
            .filter(|(version, _)| *version == self.version)
            .map(|(_, index)| index)
    }

    pub fn dirty(&self) -> bool {
        self.version != self.saved_version
    }

    fn ending_format(&self) -> EndingFormat {
        EndingFormat {
            eol: self.eol,
            mixed_eol: self.mixed_eol,
        }
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }

    pub fn meta(&self) -> DocMeta {
        DocMeta {
            doc_id: self.id,
            path: self.path.to_string_lossy().into_owned(),
            name: self.name(),
            encoding: self.encoding.clone(),
            encoding_override: self.encoding_override.clone(),
            eol: self.eol.as_str().to_owned(),
            bom: bom_label(self.bom).to_owned(),
            readonly: self.readonly,
            dirty: self.dirty(),
            version: self.version,
            line_count: self.line_count,
            byte_length: self.rope.len_bytes(),
            mixed_eol: self.mixed_eol,
            lossy: self.lossy,
            protected: self.protected,
            has_backing_file: self.origin.is_some(),
        }
    }

    pub fn view(&self) -> DocView {
        DocView {
            meta: self.meta(),
            text: self.text(),
        }
    }

    /// Apply CodeMirror changes. Ranges refer to the pre-edit document and are
    /// therefore applied back-to-front so earlier offsets stay valid.
    pub fn apply_edits(
        &mut self,
        base_version: u64,
        edits: &[TextEdit],
    ) -> Result<EditResult, String> {
        self.apply_text_edits(base_version, edits, None)
    }

    pub fn apply_text_edits(
        &mut self,
        base_version: u64,
        edits: &[TextEdit],
        ending_history: Option<TextEditEndings>,
    ) -> Result<EditResult, String> {
        if !self.accepts_edit(base_version)? {
            return Ok(self.edit_result(false));
        }

        let mut converted = Vec::with_capacity(edits.len());
        for edit in edits {
            if edit.from > edit.to {
                return Err("invalid edit range".to_owned());
            }
            let from = self
                .rope
                .try_utf16_cu_to_char(edit.from)
                .map_err(|_| "edit start is not a character boundary".to_owned())?;
            let to = self
                .rope
                .try_utf16_cu_to_char(edit.to)
                .map_err(|_| "edit end is not a character boundary".to_owned())?;
            if self.rope.char_to_utf16_cu(from) != edit.from
                || self.rope.char_to_utf16_cu(to) != edit.to
            {
                return Err("edit range splits a surrogate pair".to_owned());
            }
            converted.push((from, to, edit.insert.as_str()));
        }
        converted.sort_by_key(|right| std::cmp::Reverse(right.0));
        let mut last_from = usize::MAX;
        for &(from, to, _) in &converted {
            if to > last_from {
                return Err("overlapping edits".to_owned());
            }
            last_from = from;
        }
        let capture = matches!(ending_history, Some(TextEditEndings::Capture));
        let replay = match ending_history {
            Some(TextEditEndings::Copy { receipt }) => {
                vec![EndingEditReplay::copy(receipt, base_version)?]
            }
            Some(TextEditEndings::Replay { edits })
                if edits.iter().all(|edit| edit.matches_format(self)) =>
            {
                edits
            }
            Some(TextEditEndings::Replay { .. }) if edits.is_empty() => {
                return Ok(self.edit_result(true));
            }
            _ => Vec::new(),
        };
        if !replay.is_empty() {
            return self.apply_ending_replays(&converted, &replay);
        }

        let mut capture = capture.then(Vec::new);
        for (from, to, insert) in converted {
            replace_chars(
                &mut self.rope,
                &mut self.mixed_endings,
                self.eol,
                from..to,
                insert,
                capture.as_mut(),
            );
        }
        let mut result = self.finish_edit(!edits.is_empty());
        result.ending_receipt = capture.and_then(|changes| EndingEditReceipt::new(self, changes));
        Ok(result)
    }

    fn apply_ending_replays(
        &mut self,
        converted: &[(usize, usize, &str)],
        replay: &[EndingEditReplay],
    ) -> Result<EditResult, String> {
        if replay.iter().any(|step| !step.matches_format(self)) {
            return Err("the line ending copy is out of date".into());
        }
        if let Some(copy) = replay.iter().find(|step| step.is_copy())
            && (replay.len() != 1 || !copy.matches_copy_text(&self.rope, converted))
        {
            return Err("copied line endings do not match the text edit".into());
        }
        // Stage both parts so a bad or stale history event leaves the current
        // text and separator map intact.
        let original_format = self.ending_format();
        let mut format = original_format;
        let mut map = self.mixed_endings.as_ref().map_or_else(
            || vec![self.eol; self.rope.len_lines().saturating_sub(1)],
            |existing| existing.as_ref().clone(),
        );
        for step in replay {
            step.apply(&mut map, &mut format)?;
        }
        let mut rope = self.rope.clone();
        for &(from, to, insert) in converted {
            replace_chars(&mut rope, &mut None, self.eol, from..to, insert, None);
        }
        if map.len() != rope.len_lines().saturating_sub(1)
            || (!format.mixed_eol && map.iter().any(|&ending| ending != format.eol))
        {
            return Err("replayed line endings do not match the edited document".into());
        }
        self.rope = rope;
        self.mixed_endings = format.mixed_eol.then(|| Arc::new(map));
        self.eol = format.eol;
        self.mixed_eol = format.mixed_eol;
        let mut result = self.finish_edit(!converted.is_empty());
        result.ending_format = (format != original_format).then_some(format);
        Ok(result)
    }

    /// Apply native editor transactions atomically, without converting or
    /// serializing the whole document. Rope clones share their unchanged text.
    pub fn apply_utf8_edits(
        &mut self,
        base_version: u64,
        edits: &[Utf8Edit],
    ) -> Result<EditResult, String> {
        self.apply_native_edits(base_version, edits, None)
    }

    fn apply_native_edits(
        &mut self,
        base_version: u64,
        edits: &[Utf8Edit],
        preserved: Option<EndingSnapshot>,
    ) -> Result<EditResult, String> {
        if !self.accepts_edit(base_version)? {
            return Ok(self.edit_result(false));
        }
        if edits.is_empty() {
            return Ok(self.edit_result(true));
        }
        let mut rope = self.rope.clone();
        let mut endings = if preserved.is_some() {
            None
        } else {
            self.mixed_endings.clone()
        };
        for edit in edits {
            if edit.from > edit.to || edit.insert.contains('\r') {
                return Err("invalid native edit; text must use LF line separators".into());
            }
            let from = utf8_boundary(&rope, edit.from)?;
            let to = utf8_boundary(&rope, edit.to)?;
            replace_chars(
                &mut rope,
                &mut endings,
                self.eol,
                from..to,
                &edit.insert,
                None,
            );
        }
        if let Some(preserved) = preserved {
            if !self.mixed_eol || preserved.0.len() != rope.len_lines().saturating_sub(1) {
                return Err("line endings do not match the edited document".into());
            }
            endings = Some(preserved.0);
        }
        self.rope = rope;
        self.mixed_endings = endings;
        Ok(self.finish_edit(true))
    }

    fn accepts_edit(&self, base_version: u64) -> Result<bool, String> {
        if self.readonly {
            return Err("document is read-only".into());
        }
        Ok(base_version == self.version)
    }

    fn finish_edit(&mut self, text_changed: bool) -> EditResult {
        self.advance_edit_version(text_changed);
        self.line_count = self.rope.len_lines() as u32;
        self.edit_result(true)
    }

    fn advance_edit_version(&mut self, text_changed: bool) {
        if !text_changed
            && let Some((version, _)) = &mut self.indexed
            && *version == self.version
        {
            *version += 1;
        }
        self.version += 1;
        self.indexed_endings = None;
    }

    fn edit_result(&self, applied: bool) -> EditResult {
        EditResult {
            version: self.version,
            dirty: self.dirty(),
            line_count: self.line_count,
            byte_length: self.rope.len_bytes(),
            applied,
            ending_receipt: None,
            ending_format: None,
        }
    }

    /// Replace the whole document (used by auto-merge). Bumps the version so
    /// the editor resynchronises from the returned view.
    pub fn replace_text(&mut self, text: &str) -> Result<(), String> {
        if self.readonly {
            return Err("document is read-only".to_owned());
        }
        let endings =
            Self::replacement_endings(&self.rope, self.mixed_endings.as_ref(), self.eol, text);
        self.install_replacement(Rope::from_str(text), endings);
        Ok(())
    }

    fn replacement_endings(
        rope: &Rope,
        mixed_endings: Option<&Arc<Vec<Eol>>>,
        eol: Eol,
        text: &str,
    ) -> Option<Arc<Vec<Eol>>> {
        mixed_endings.map(|previous| {
            let old = rope.to_string();
            let old_lines = old.split_inclusive('\n');
            let new_lines = text.split_inclusive('\n');
            let before = old_lines
                .clone()
                .zip(new_lines.clone())
                .take_while(|(a, b)| a == b && a.ends_with('\n'))
                .count();
            let count = text.bytes().filter(|byte| *byte == b'\n').count();
            let tail = old_lines
                .rev()
                .zip(new_lines.rev())
                .take_while(|(a, b)| a == b)
                .count();
            let final_unterminated = usize::from(!text.ends_with('\n'));
            let after = tail
                .saturating_sub(final_unterminated)
                .min(count - before)
                .min(previous.len() - before);
            let mut endings = vec![eol; count];
            endings[..before].copy_from_slice(&previous[..before]);
            endings[count - after..].copy_from_slice(&previous[previous.len() - after..]);
            Arc::new(endings)
        })
    }

    fn install_replacement(&mut self, rope: Rope, endings: Option<Arc<Vec<Eol>>>) {
        self.rope = rope;
        self.mixed_endings = endings;
        self.line_count = self.rope.len_lines() as u32;
        self.version += 1;
        self.ending_format_version = self.version;
        self.indexed = None;
        self.indexed_endings = None;
    }

    pub fn set_endings(&mut self, eol: Eol, version: u64) -> Result<DocMeta, String> {
        if self.readonly || self.version != version {
            return Err("document is read-only or changed; try again".into());
        }
        if self.mixed_eol || self.eol != eol {
            self.eol = eol;
            self.mixed_eol = false;
            self.mixed_endings = None;
            self.advance_edit_version(false);
            self.ending_format_version = self.version;
        }
        Ok(self.meta())
    }

    fn snapshot(&self) -> SaveSnapshot {
        SaveSnapshot {
            doc_id: self.id,
            version: self.version,
            saved_version: self.saved_version,
            path: self.path.clone(),
            origin: self.origin.clone(),
            rope: self.rope.clone(),
            encoding: self.encoding.clone(),
            eol: self.eol,
            bom: self.bom,
            mixed_endings: self.mixed_endings.clone(),
            readonly: self.readonly,
            lossy: self.lossy,
            _archive_lease: self.archive_lease.clone(),
        }
    }

    fn mark_saved(&mut self, snapshot: &SaveSnapshot, written: SavedFile) -> DocMeta {
        self.path = written.path;
        self.origin = Some((written.target, written.fingerprint));
        self.encoding = written.encoding;
        self.bom = written.bom;
        self.lossy = false;
        if written.force_utf8 {
            self.encoding_override = Some(self.encoding.clone());
        }
        self.saved_version = snapshot.version;
        if written.detached {
            self.readonly = false;
            self.protected = false;
            self.archive_lease = None;
        }
        self.meta()
    }

    fn replace_from_disk(
        &mut self,
        loaded: LoadedText,
        path: PathBuf,
        stamp: FileFingerprint,
        encoding_override: Option<String>,
    ) -> Result<DocView, String> {
        if loaded.is_binary && !self.force_text {
            return Err(format!("{} looks like a binary file", self.path.display()));
        }
        self.rope = Rope::from_str(&loaded.text);
        self.encoding_override = encoding_override;
        self.encoding = loaded.encoding;
        self.eol = loaded.eol;
        self.bom = loaded.bom;
        self.line_count = loaded.line_count;
        self.mixed_eol = loaded.mixed_eol;
        self.mixed_endings = loaded.mixed_endings.map(Arc::new);
        self.lossy = loaded.lossy;
        self.origin = Some((path, stamp));
        self.indexed = None;
        self.indexed_endings = None;
        self.version += 1;
        self.saved_version = self.version;
        self.ending_format_version = self.version;
        Ok(self.view())
    }
}

fn utf8_boundary(rope: &Rope, byte: usize) -> Result<usize, String> {
    let ch = rope
        .try_byte_to_char(byte)
        .map_err(|_| "edit is outside the document")?;
    if rope.char_to_byte(ch) != byte {
        return Err("edit splits a UTF-8 character".into());
    }
    Ok(ch)
}

fn replace_chars(
    rope: &mut Rope,
    mixed_endings: &mut Option<Arc<Vec<Eol>>>,
    eol: Eol,
    range: Range<usize>,
    insert: &str,
    capture: Option<&mut Vec<EndingSplice>>,
) {
    if let Some(endings) = mixed_endings {
        let first = rope.char_to_line(range.start);
        let last = rope.char_to_line(range.end);
        let inserted = insert.bytes().filter(|byte| *byte == b'\n').count();
        // The default policy keeps the existing separators in order. If
        // their count is unchanged, the map is already correct. Avoid a
        // copy-on-write of the whole map on ordinary typing.
        let removed = last - first;
        if inserted != removed {
            let kept = inserted.min(removed);
            let start = first + kept;
            let added = inserted - kept;
            if let Some(changes) = capture {
                changes.push(EndingSplice {
                    start,
                    removed: endings[start..last].to_vec(),
                    added,
                });
            }
            Arc::make_mut(endings).splice(start..last, std::iter::repeat_n(eol, added));
        }
    }
    let from = range.start;
    rope.remove(range);
    if !insert.is_empty() {
        rope.insert(from, insert);
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SaveError {
    ExternalChange { path: String },
    DestinationChange { path: String, utf8: bool },
    TemporaryDestination { path: String, utf8: bool },
    EncodingLoss { encoding: String },
    LossySource,
    ReadOnly,
    Io { message: String },
}

impl SaveError {
    pub fn io(message: impl ToString) -> Self {
        Self::Io {
            message: message.to_string(),
        }
    }

    fn changed(path: &Path) -> Self {
        Self::ExternalChange {
            path: path.display().to_string(),
        }
    }
}

/// Immutable document contents captured before scheduling a save.
pub struct SaveSnapshot {
    doc_id: u64,
    version: u64,
    saved_version: u64,
    path: PathBuf,
    origin: Option<(PathBuf, FileFingerprint)>,
    rope: Rope,
    encoding: String,
    eol: Eol,
    bom: Bom,
    mixed_endings: Option<Arc<Vec<Eol>>>,
    readonly: bool,
    lossy: bool,
    // Save As may release the document's last reference during mark_saved.
    // Keep the extraction alive until the worker has left the registry lock.
    _archive_lease: Option<Arc<dyn Send + Sync>>,
}

struct SavedFile {
    path: PathBuf,
    target: PathBuf,
    fingerprint: FileFingerprint,
    encoding: String,
    bom: Bom,
    detached: bool,
    force_utf8: bool,
}

struct SaveDestination {
    path: PathBuf,
    target: PathBuf,
    expected: Option<FileFingerprint>,
    detached: bool,
    utf8: bool,
}

fn resolved_target(path: &Path) -> std::io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(target) => Ok(target),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let name = path.file_name().ok_or(error)?;
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            Ok(parent.canonicalize()?.join(name))
        }
        Err(error) => Err(error),
    }
}

fn target_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

fn replace_bound_write(
    requested: &Path,
    write: ccmp_io::StagedWrite<'_>,
    expected: Option<FileFingerprint>,
) -> Result<(), IoError> {
    write.replace_checked(expected, |target| match resolved_target(requested) {
        Ok(current) if current == target => Ok(()),
        Ok(_) => Err(IoError::ExternalChange(requested.to_owned())),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            Err(IoError::ExternalChange(requested.to_owned()))
        }
        Err(source) => Err(IoError::Save {
            path: requested.to_owned(),
            source,
        }),
    })
}

impl SaveSnapshot {
    fn prepare_destination(
        &self,
        state: &AppState,
        as_path: Option<PathBuf>,
        utf8: bool,
    ) -> Result<SaveDestination, SaveError> {
        let path = as_path.unwrap_or_else(|| self.path.clone());
        let target = resolved_target(&path).map_err(SaveError::io)?;
        let same_source = self.path == path
            || self
                .origin
                .as_ref()
                .is_some_and(|(origin, _)| target_key(origin) == target_key(&target));
        if same_source && self.readonly {
            return Err(SaveError::ReadOnly);
        }
        if state.is_temporary_target(&target).map_err(SaveError::io)? {
            return Err(SaveError::TemporaryDestination {
                path: path.display().to_string(),
                utf8,
            });
        }
        if same_source && self.lossy {
            return Err(SaveError::LossySource);
        }
        if same_source && utf8 {
            return Err(SaveError::EncodingLoss {
                encoding: self.encoding.clone(),
            });
        }
        let expected = if same_source {
            match &self.origin {
                Some((origin, stamp)) if target_key(origin) == target_key(&target) => Some(*stamp),
                Some(_) => return Err(SaveError::changed(&path)),
                None => None,
            }
        } else {
            ccmp_io::file_fingerprint(&target).map_err(SaveError::io)?
        };
        Ok(SaveDestination {
            path,
            target,
            expected,
            detached: !same_source,
            utf8,
        })
    }

    fn write(&self, destination: SaveDestination) -> Result<SavedFile, SaveError> {
        let SaveDestination {
            path,
            target,
            expected,
            detached,
            utf8,
        } = destination;
        let changed = || {
            if detached {
                SaveError::DestinationChange {
                    path: path.display().to_string(),
                    utf8,
                }
            } else {
                SaveError::changed(&path)
            }
        };
        let encoding = if utf8 { "UTF-8" } else { &self.encoding };
        let bom = if utf8 { Bom::None } else { self.bom };
        let text = self.rope.to_string();
        let (bytes, had_errors) = ccmp_io::encode_text_with_endings(
            &text,
            self.eol,
            encoding,
            bom,
            self.mixed_endings.as_deref().map(Vec::as_slice),
        )
        .map_err(SaveError::io)?;
        if had_errors {
            return Err(SaveError::EncodingLoss {
                encoding: encoding.to_owned(),
            });
        }
        ccmp_io::stage_atomic_write(&target, &bytes)
            .and_then(|write| replace_bound_write(&path, write, expected))
            .map_err(|error| match error {
                IoError::ExternalChange(_) => changed(),
                other => SaveError::io(other),
            })?;
        Ok(SavedFile {
            path,
            target,
            fingerprint: ccmp_io::fingerprint(&bytes),
            encoding: encoding.to_owned(),
            bom,
            detached,
            force_utf8: utf8,
        })
    }
}

fn bom_label(bom: Bom) -> &'static str {
    match bom {
        Bom::None => "none",
        Bom::Utf8 => "utf8",
        Bom::Utf16Le => "utf16le",
        Bom::Utf16Be => "utf16be",
        Bom::Utf32Le => "utf32le",
        Bom::Utf32Be => "utf32be",
    }
}

#[derive(Default)]
pub struct AppState {
    #[cfg(feature = "folders")]
    pub folders: Arc<crate::FolderStore>,
    docs: Mutex<HashMap<u64, Document>>,
    write_gates: Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>,
    next_id: AtomicU64,
    #[cfg(feature = "trash")]
    next_trash_id: AtomicU64,
}
impl AppState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn insert(
        &self,
        path: PathBuf,
        loaded: LoadedText,
        origin: Option<(PathBuf, FileFingerprint)>,
        protected: bool,
    ) -> Result<u64, String> {
        let id = self.next_id();
        let mut doc = Document::from_loaded(id, path, loaded);
        #[cfg(feature = "folders")]
        if let Some((backing, _)) = &origin {
            doc.archive_lease = self.folders.lease_for_resolved(backing)?;
        }
        let protected = protected || doc.archive_lease.is_some();
        doc.origin = origin;
        doc.protected = protected;
        doc.readonly = protected;
        self.docs
            .lock()
            .map_err(|_| "document registry is poisoned")?
            .insert(id, doc);
        Ok(id)
    }

    pub fn with_doc<T>(
        &self,
        doc_id: u64,
        f: impl FnOnce(&mut Document) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        let doc = docs
            .get_mut(&doc_id)
            .ok_or_else(|| format!("unknown document {doc_id}"))?;
        f(doc)
    }

    pub fn apply_utf8_edits(
        &self,
        doc_id: u64,
        base_version: u64,
        edits: &[Utf8Edit],
    ) -> Result<EditResult, String> {
        self.with_doc(doc_id, |doc| doc.apply_utf8_edits(base_version, edits))
    }

    pub fn apply_utf8_edits_with_endings(
        &self,
        revision: DocumentVersion,
        edits: &[Utf8Edit],
        endings: EndingSnapshot,
    ) -> Result<EditResult, String> {
        self.with_doc(revision.id, |doc| {
            doc.apply_native_edits(revision.version, edits, Some(endings))
        })
    }

    /// Prepare reversible ending maps for one structural edit. Take the
    /// snapshot under the registry lock, then hash borrowed rope chunks.
    pub fn plan_line_edit_endings(
        &self,
        revision: DocumentVersion,
        edit: &Utf8Edit,
        layout: Option<LineEndingEdit>,
    ) -> Result<Option<ReplacementEndings>, String> {
        let snapshot = self.with_doc(revision.id, |doc| {
            if !doc.accepts_edit(revision.version)? {
                return Err("document changed; try again".into());
            }
            Ok(doc
                .mixed_endings
                .as_ref()
                .map(|endings| (doc.rope.clone(), endings.clone(), doc.eol)))
        })?;
        let Some((rope, old, preferred)) = snapshot else {
            return Ok(None);
        };
        let from = utf8_boundary(&rope, edit.from)?;
        let to = utf8_boundary(&rope, edit.to)?;
        if from > to || edit.insert.contains('\r') {
            return Err("invalid line edit".into());
        }
        let first = rope.char_to_line(from);
        let last = rope.char_to_line(to);
        let inserted = edit.insert.bytes().filter(|&byte| byte == b'\n').count();
        if layout.is_none() && last - first == inserted {
            return Ok(None);
        }
        let mut new = Vec::with_capacity(old.len() - (last - first) + inserted);
        new.extend_from_slice(&old[..first]);
        match layout {
            Some(LineEndingEdit::RotateLeft(by)) => {
                if inserted != last - first || by > inserted {
                    return Err("invalid line ending rotation".into());
                }
                new.extend_from_slice(&old[first + by..last]);
                new.extend_from_slice(&old[first..first + by]);
            }
            copied => {
                new.resize(first + inserted, preferred);
                let mut copy = |insert_at: usize, source: Range<usize>| -> Result<(), String> {
                    let source = old.get(source).ok_or("invalid source line endings")?;
                    let end = insert_at
                        .checked_add(source.len())
                        .filter(|&end| end <= inserted)
                        .ok_or("invalid destination line endings")?;
                    new[first + insert_at..first + end].copy_from_slice(source);
                    Ok(())
                };
                match copied {
                    Some(LineEndingEdit::Copy { source, insert_at }) => copy(insert_at, source)?,
                    Some(LineEndingEdit::Copies(runs)) => {
                        for (offset, source) in runs {
                            copy(offset, source)?;
                        }
                    }
                    None => {}
                    Some(LineEndingEdit::RotateLeft(_)) => unreachable!(),
                }
            }
        }
        new.extend_from_slice(&old[last..]);
        // An LF immediately after a bare CR would be read back as part of
        // that same separator. Normalize only touched boundaries while
        // preparing the undo map, off the editor's hot path.
        let start = first.max(1);
        let end = (first + inserted + 1).min(new.len());
        if (start..end).any(|row| new[row - 1] == Eol::Cr && new[row] == Eol::Lf) {
            let mut result = rope.clone();
            result.remove(from..to);
            result.insert(from, &edit.insert);
            for row in start..end {
                if new[row - 1] == Eol::Cr
                    && new[row] == Eol::Lf
                    && result.line(row).len_bytes() == 1
                {
                    new[row] = Eol::CrLf;
                }
            }
        }
        let before = text_digest(rope.chunks());
        let after = text_digest(
            rope.byte_slice(..edit.from)
                .chunks()
                .chain([edit.insert.as_str()])
                .chain(rope.byte_slice(edit.to..).chunks()),
        );
        Ok(Some(ReplacementEndings {
            old: EndingSnapshot(old),
            new: EndingSnapshot(Arc::new(new)),
            before,
            after,
        }))
    }

    pub fn text_snapshots(
        &self,
        ids: &[u64],
        expected: Option<&[u64]>,
    ) -> Result<Vec<TextSnapshot>, String> {
        if expected.is_some_and(|versions| versions.len() != ids.len()) {
            return Err("incorrect document version count".into());
        }
        let docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        ids.iter()
            .enumerate()
            .map(|(i, id)| {
                let doc = docs
                    .get(id)
                    .ok_or_else(|| format!("unknown document {id}"))?;
                if expected.is_some_and(|versions| versions[i] != doc.version) {
                    return Err("document changed; try again".into());
                }
                let source = doc.current_index().map_or_else(
                    || SnapshotText::Rope(doc.rope.clone()),
                    |side| SnapshotText::Indexed(side.clone()),
                );
                Ok(TextSnapshot {
                    source,
                    endings: doc.mixed_endings.clone().map(EndingSnapshot),
                    preferred: doc.eol,
                })
            })
            .collect()
    }

    /// Exports are serialized with document saves, and cannot overwrite a
    /// backing file that the workbench currently has open.
    pub fn write_export(&self, path: &Path, contents: &[u8]) -> Result<(), String> {
        self.write_export_protecting(path, contents, &[])
    }

    /// Also protect comparison inputs that are not registered as text documents.
    pub fn write_export_protecting(
        &self,
        path: &Path,
        contents: &[u8],
        inputs: &[String],
    ) -> Result<(), String> {
        let target = resolved_target(path).map_err(|error| error.to_string())?;
        if self.is_temporary_target(&target)? {
            return Err("Choose a file outside the temporary archive directory.".into());
        }
        let expected = ccmp_io::file_fingerprint(&target).map_err(|error| error.to_string())?;
        let gate = self.target_gate(&target)?;
        let _write = gate.lock().map_err(|_| "write gate is poisoned")?;
        let key = target_key(&target);
        if inputs.iter().any(|input| {
            let input = Path::new(input);
            input == path || resolved_target(input).is_ok_and(|input| target_key(&input) == key)
        }) {
            return Err("a comparison cannot overwrite its inputs".into());
        }
        self.reject_open_target(&target)?;
        ccmp_io::stage_atomic_write(&target, contents)
            .and_then(|write| replace_bound_write(path, write, expected))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }

    fn reject_open_target(&self, target: &Path) -> Result<(), String> {
        let key = target_key(target);
        if self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?
            .values()
            .any(|doc| {
                doc.origin
                    .as_ref()
                    .is_some_and(|(origin, _)| target_key(origin) == key)
            })
        {
            return Err("the destination is an open document".into());
        }
        Ok(())
    }

    pub fn set_readonly(&self, doc_id: u64, readonly: bool) -> Result<DocMeta, String> {
        self.with_doc(doc_id, |doc| {
            if doc.protected && !readonly {
                return Err("this comparison input is read-only".into());
            }
            doc.readonly = readonly;
            Ok(doc.meta())
        })
    }

    /// Prepare a native edit using the versions associated with the displayed
    /// difference. The caller applies it as an editor undo transaction.
    pub fn prepare_copy(
        &self,
        ids: [u64; 2],
        versions: [u64; 2],
        chunk: &crate::ChunkView,
        direction: crate::CopyDirection,
    ) -> Result<Option<Utf8Edit>, String> {
        let (source, target, source_lines, target_lines) = {
            let docs = self
                .docs
                .lock()
                .map_err(|_| "document registry is poisoned")?;
            let left = docs.get(&ids[0]).ok_or("unknown left document")?;
            let right = docs.get(&ids[1]).ok_or("unknown right document")?;
            if [left.version, right.version] != versions {
                return Err("stale change block".into());
            }
            let left_lines = chunk.base_start as usize..chunk.base_end as usize;
            let right_lines = chunk.target_start as usize..chunk.target_end as usize;
            let (source, target, a, b) = match direction {
                crate::CopyDirection::LeftToRight => (left, right, left_lines, right_lines),
                crate::CopyDirection::RightToLeft => (right, left, right_lines, left_lines),
            };
            if target.readonly {
                return Err("document is read-only".into());
            }
            (source.rope.clone(), target.rope.clone(), a, b)
        };
        crate::line_edit::line_block_edit(&source, source_lines, &target, target_lines)
    }

    pub fn prepare_merge_copy(
        &self,
        revision: crate::MergeRevision,
        chunk: &crate::MergeChunkView,
        side: crate::MergeSide,
    ) -> Result<Option<Utf8Edit>, String> {
        use crate::{MergePane, MergeSide};
        let source = match side {
            MergeSide::Local => (0, MergePane::Local),
            MergeSide::Remote => (2, MergePane::Remote),
        };
        let (input, target) = {
            let docs = self
                .docs
                .lock()
                .map_err(|_| "document registry is poisoned")?;
            let target = Self::checked_merge_target(&docs, revision.ids, revision.versions)?;
            (
                docs[&revision.ids[source.0]].rope.clone(),
                target.rope.clone(),
            )
        };
        let from = chunk.lines(source.1);
        let to = chunk.lines(MergePane::Result);
        crate::line_edit::line_block_edit(
            &input,
            from.start as usize..from.end as usize,
            &target,
            to.start as usize..to.end as usize,
        )
    }

    pub fn save(
        &self,
        doc_id: u64,
        as_path: Option<PathBuf>,
        utf8: bool,
    ) -> Result<DocMeta, SaveError> {
        self.save_version(doc_id, None, as_path, utf8)
    }

    /// Save only the specified version when an earlier operation (such as
    /// command-line auto-merge) promised to write its own result.
    pub fn save_version(
        &self,
        doc_id: u64,
        expected: Option<u64>,
        as_path: Option<PathBuf>,
        utf8: bool,
    ) -> Result<DocMeta, SaveError> {
        let gate = self
            .with_doc(doc_id, |doc| Ok(doc.io_gate.clone()))
            .map_err(SaveError::io)?;
        let _doc_write = gate.lock().map_err(SaveError::io)?;
        let snapshot = self.capture_save(doc_id, expected).map_err(SaveError::io)?;
        self.write_snapshot(snapshot, as_path, utf8)
    }

    /// Capture a version without waiting for I/O so the editor can keep
    /// accepting edits while this version is being saved.
    pub fn capture_save(&self, doc_id: u64, expected: Option<u64>) -> Result<SaveSnapshot, String> {
        self.with_doc(doc_id, |doc| {
            if expected.is_some_and(|version| version != doc.version) {
                return Err("the requested output version is no longer current".into());
            }
            Ok(doc.snapshot())
        })
    }

    pub fn save_captured(
        &self,
        mut snapshot: SaveSnapshot,
        as_path: Option<PathBuf>,
        utf8: bool,
    ) -> Result<DocMeta, SaveError> {
        let gate = self
            .with_doc(snapshot.doc_id, |doc| Ok(doc.io_gate.clone()))
            .map_err(SaveError::io)?;
        let _doc_write = gate.lock().map_err(SaveError::io)?;
        self.with_doc(snapshot.doc_id, |doc| {
            if doc.saved_version != snapshot.saved_version
                || doc.path != snapshot.path
                || doc.origin != snapshot.origin
            {
                return Err("the document was saved or reloaded; retry the save".into());
            }
            snapshot.readonly |= doc.readonly;
            Ok(())
        })
        .map_err(SaveError::io)?;
        self.write_snapshot(snapshot, as_path, utf8)
    }

    fn write_snapshot(
        &self,
        snapshot: SaveSnapshot,
        as_path: Option<PathBuf>,
        utf8: bool,
    ) -> Result<DocMeta, SaveError> {
        // A writer ahead of us may change a new or existing Save As target.
        // Record what this request observed before joining its write queue.
        let destination = snapshot.prepare_destination(self, as_path, utf8)?;
        let gate = self
            .target_gate(&destination.target)
            .map_err(SaveError::io)?;
        let _target_write = gate.lock().map_err(SaveError::io)?;
        let written = snapshot.write(destination)?;
        self.with_doc(
            snapshot.doc_id,
            |doc| Ok(doc.mark_saved(&snapshot, written)),
        )
        .map_err(SaveError::io)
    }

    /// Recover a detached editor buffer as a UTF-8 file. Nothing in the
    /// registered document is changed until the copy has been written.
    pub fn save_recovered_copy(
        &self,
        id: u64,
        path: PathBuf,
        text: &str,
    ) -> Result<DocMeta, SaveError> {
        if text.len() as u64 > ccmp_io::DEFAULT_MAX_BYTES {
            return Err(SaveError::io("editor buffer exceeds the document limit"));
        }
        let gate = self
            .with_doc(id, |doc| Ok(doc.io_gate.clone()))
            .map_err(SaveError::io)?;
        let _doc_write = gate.lock().map_err(SaveError::io)?;
        let mut snapshot = self
            .with_doc(id, |doc| Ok(doc.snapshot()))
            .map_err(SaveError::io)?;
        let destination = snapshot.prepare_destination(self, Some(path), true)?;
        let gate = self
            .target_gate(&destination.target)
            .map_err(SaveError::io)?;
        let _target_write = gate.lock().map_err(SaveError::io)?;
        self.reject_open_target(&destination.target)
            .map_err(SaveError::io)?;
        snapshot.mixed_endings = Document::replacement_endings(
            &snapshot.rope,
            snapshot.mixed_endings.as_ref(),
            snapshot.eol,
            text,
        );
        let before = snapshot.version;
        snapshot.rope = Rope::from_str(text);
        snapshot.version += 1;
        let written = snapshot.write(destination)?;
        self.with_doc(id, |doc| {
            if doc.version != before {
                return Err(format!(
                    "Recovery copy saved to {}, but the document changed. Open the copy to continue.",
                    written.path.display()
                ));
            }
            doc.install_replacement(snapshot.rope.clone(), snapshot.mixed_endings.clone());
            Ok(doc.mark_saved(&snapshot, written))
        }).map_err(SaveError::io)
    }

    fn is_temporary_target(&self, target: &Path) -> Result<bool, String> {
        #[cfg(feature = "folders")]
        {
            Ok(self.folders.lease_for_resolved(target)?.is_some())
        }
        #[cfg(not(feature = "folders"))]
        {
            let _ = target;
            Ok(false)
        }
    }

    fn target_gate(&self, target: &Path) -> Result<Arc<Mutex<()>>, String> {
        let mut gates = self
            .write_gates
            .lock()
            .map_err(|_| "write registry is poisoned")?;
        gates.retain(|_, gate| gate.strong_count() > 0);
        let entry = gates.entry(target_key(target)).or_default();
        Ok(entry.upgrade().unwrap_or_else(|| {
            let gate = Arc::new(Mutex::new(()));
            *entry = Arc::downgrade(&gate);
            gate
        }))
    }

    pub fn reload(&self, doc_id: u64) -> Result<DocView, String> {
        self.reload_inner(doc_id, None, None)
    }

    pub fn reload_as(&self, doc_id: u64, encoding: Option<String>) -> Result<DocView, String> {
        self.reload_inner(doc_id, Some(encoding.filter(|label| label != "auto")), None)
    }

    /// Reload the version and backing path approved by the caller. An explicit
    /// "auto" encoding clears the override; a missing encoding keeps it.
    pub fn reload_version(
        &self,
        expected: DocumentVersion,
        path: &Path,
        encoding: Option<String>,
    ) -> Result<DocView, String> {
        let requested = encoding.map(|label| (label != "auto").then_some(label));
        self.reload_inner(expected.id, requested, Some((expected.version, path)))
    }

    fn reload_inner(
        &self,
        doc_id: u64,
        requested: Option<Option<String>>,
        expected: Option<(u64, &Path)>,
    ) -> Result<DocView, String> {
        let gate = self.with_doc(doc_id, |doc| Ok(doc.io_gate.clone()))?;
        let _doc_write = gate.lock().map_err(|_| "document IO is poisoned")?;
        let (path, version, encoding) = self.with_doc(doc_id, |doc| {
            if expected.is_some_and(|(version, path)| doc.version != version || doc.path != path) {
                return Err("document or path changed; confirm the reload again".into());
            }
            Ok((doc.path.clone(), doc.version, doc.encoding_override.clone()))
        })?;
        let encoding = requested.unwrap_or(encoding);
        let target = path.canonicalize().map_err(|err| err.to_string())?;
        let (loaded, stamp) =
            ccmp_io::load_file_as(&target, encoding.as_deref()).map_err(|err| err.to_string())?;
        if path.canonicalize().ok().as_ref() != Some(&target) {
            return Err("file changed paths during reload; retry the reload".into());
        }
        self.with_doc(doc_id, |doc| {
            if version != doc.version || path != doc.path {
                return Err("document changed during reload".into());
            }
            doc.replace_from_disk(loaded, target, stamp, encoding)
        })
    }

    /// Take consistent, cheap Rope snapshots under the registry lock. Build any
    /// missing indexes outside it and only cache the newest version of each doc.
    pub fn diff_inputs<const N: usize>(
        &self,
        ids: [u64; N],
        expected: Option<[u64; N]>,
    ) -> Result<[Arc<DiffSide>; N], String> {
        self.diff_inputs_with_endings(ids, expected, false)
    }

    pub fn diff_inputs_with_endings<const N: usize>(
        &self,
        ids: [u64; N],
        expected: Option<[u64; N]>,
        compare_eol: bool,
    ) -> Result<[Arc<DiffSide>; N], String> {
        let inputs = {
            let docs = self
                .docs
                .lock()
                .map_err(|_| "document registry is poisoned")?;
            ids.iter()
                .enumerate()
                .map(|(i, id)| {
                    let doc = docs
                        .get(id)
                        .ok_or_else(|| format!("unknown document {id}"))?;
                    if expected.is_some_and(|versions| versions[i] != doc.version) {
                        return Err("stale diff request".into());
                    }
                    let current = doc.current_index();
                    let cached = if compare_eol {
                        doc.indexed_endings.as_ref()
                    } else {
                        current
                    };
                    if let Some(side) = cached {
                        return Ok(DiffSnapshot::Cached(side.clone()));
                    }
                    Ok(DiffSnapshot::Build {
                        version: doc.version,
                        previous: doc.indexed.as_ref().map(|(_, side)| side.clone()),
                        edited: current.is_none().then(|| doc.rope.clone()),
                        eol: doc.eol,
                        endings: doc.mixed_endings.clone(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?
        };
        let mut output = Vec::with_capacity(N);
        for (id, snapshot) in ids.into_iter().zip(inputs) {
            let (version, previous, edited, eol, endings) = match snapshot {
                DiffSnapshot::Cached(side) => {
                    output.push(side);
                    continue;
                }
                DiffSnapshot::Build {
                    version,
                    previous,
                    edited,
                    eol,
                    endings,
                } => (version, previous, edited, eol, endings),
            };
            let index = match edited {
                Some(rope) => {
                    let text = rope.to_string();
                    Arc::new(match previous {
                        Some(previous) => previous.reindex(text),
                        None => DiffSide::new(text),
                    })
                }
                None => previous.expect("current untagged line index"),
            };
            let side = if compare_eol {
                let tags = match endings {
                    Some(styles) => styles.iter().map(|style| style.line_tag()).collect(),
                    None => vec![eol.line_tag(); index.line_count().saturating_sub(1) as usize],
                };
                Arc::new(index.as_ref().clone().with_line_tags(tags))
            } else {
                index.clone()
            };
            let _ = self.with_doc(id, |doc| {
                if doc.version == version {
                    doc.indexed = Some((version, index));
                    if compare_eol {
                        doc.indexed_endings = Some(side.clone());
                    }
                }
                Ok(())
            });
            output.push(side);
        }
        output
            .try_into()
            .map_err(|_| "invalid diff snapshot".into())
    }

    pub fn merge_versions(&self, ids: [u64; 3]) -> Result<[u64; 3], String> {
        let docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        let mut versions = [0; 3];
        for (id, version) in ids.into_iter().zip(&mut versions) {
            *version = docs.get(&id).ok_or("unknown merge document")?.version;
        }
        Ok(versions)
    }

    pub(crate) fn merge_target_endings(
        &self,
        revision: crate::MergeRevision,
    ) -> Result<(Eol, Option<EndingSnapshot>), String> {
        let docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        let doc = Self::checked_merge_target(&docs, revision.ids, revision.versions)?;
        Ok((doc.eol, doc.mixed_endings.clone().map(EndingSnapshot)))
    }

    pub(crate) fn unchanged_merge_view(
        &self,
        revision: crate::MergeRevision,
    ) -> Result<DocView, String> {
        let docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        Ok(Self::checked_merge_target(&docs, revision.ids, revision.versions)?.view())
    }

    pub(crate) fn replace_merged_with_endings(
        &self,
        revision: crate::MergeRevision,
        text: String,
        endings: Option<EndingSnapshot>,
    ) -> Result<DocView, String> {
        let rope = Rope::from_str(&text);
        let mut docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        Self::checked_merge_target(&docs, revision.ids, revision.versions)?;
        let result = docs
            .get_mut(&revision.ids[1])
            .expect("validated merge document");
        if result.mixed_endings.is_some() != endings.is_some()
            || endings
                .as_ref()
                .is_some_and(|map| map.line_break_count() != rope.len_lines().saturating_sub(1))
        {
            return Err("line endings do not match the merged document".into());
        }
        result.install_replacement(rope, endings.map(|map| map.0));
        Ok(DocView {
            meta: result.meta(),
            text,
        })
    }

    pub fn validate_merge_target(&self, revision: crate::MergeRevision) -> Result<(), String> {
        let docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        Self::checked_merge_target(&docs, revision.ids, revision.versions).map(|_| ())
    }

    fn checked_merge_target(
        docs: &HashMap<u64, Document>,
        ids: [u64; 3],
        versions: [u64; 3],
    ) -> Result<&Document, String> {
        if ids
            .iter()
            .zip(versions)
            .any(|(id, version)| docs.get(id).map(|doc| doc.version) != Some(version))
        {
            return Err("a merge input changed; try the merge again".into());
        }
        let result = &docs[&ids[1]];
        if result.readonly {
            return Err("document is read-only".into());
        }
        Ok(result)
    }

    pub fn view(&self, doc_id: u64) -> Result<DocView, String> {
        self.with_doc(doc_id, |doc| Ok(doc.view()))
    }

    pub fn text(&self, doc_id: u64) -> Result<String, String> {
        self.with_doc(doc_id, |doc| Ok(doc.text()))
    }

    pub fn texts_of(&self, left: u64, right: u64) -> Result<(String, String), String> {
        let docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        let left_doc = docs
            .get(&left)
            .ok_or_else(|| format!("unknown document {left}"))?;
        let right_doc = docs
            .get(&right)
            .ok_or_else(|| format!("unknown document {right}"))?;
        Ok((left_doc.text(), right_doc.text()))
    }

    /// Deregister immediately; the caller may drop an archive-backed document
    /// on a worker without holding the registry lock during cleanup.
    pub fn detach_document(&self, doc_id: u64) -> Option<Document> {
        self.docs.lock().ok()?.remove(&doc_id)
    }

    pub fn remove(&self, doc_id: u64) {
        drop(self.detach_document(doc_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(text: &str, eol: Eol, bom: Bom) -> LoadedText {
        LoadedText {
            text: text.to_owned(),
            encoding: "UTF-8".to_owned(),
            bom,
            eol,
            mixed_eol: false,
            mixed_endings: None,
            lossy: false,
            is_binary: false,
            byte_len: text.len() as u64,
            line_count: text.split('\n').count() as u32,
        }
    }

    fn document(text: &str) -> Document {
        Document::from_loaded(
            1,
            PathBuf::from("memory.txt"),
            loaded(text, Eol::Lf, Bom::None),
        )
    }

    #[test]
    fn save_as_and_editor_recovery_release_archives_outside_the_document_registry() {
        use std::sync::atomic::AtomicBool;
        struct CheckRelease {
            state: Weak<AppState>,
            outside_lock: Arc<AtomicBool>,
        }
        impl Drop for CheckRelease {
            fn drop(&mut self) {
                let available = self
                    .state
                    .upgrade()
                    .is_some_and(|state| state.docs.try_lock().is_ok());
                self.outside_lock.store(available, Ordering::SeqCst);
            }
        }
        let state = AppState::new();
        let temp = tempfile::tempdir().unwrap();
        for recover in [false, true] {
            let id = state
                .insert(
                    "archived.txt".into(),
                    loaded("source", Eol::Lf, Bom::None),
                    None,
                    true,
                )
                .unwrap();
            let outside_lock = Arc::new(AtomicBool::new(false));
            state
                .with_doc(id, |doc| {
                    doc.archive_lease = Some(Arc::new(CheckRelease {
                        state: Arc::downgrade(&state),
                        outside_lock: outside_lock.clone(),
                    }));
                    Ok(())
                })
                .unwrap();
            let target = temp.path().join(format!("{id}.txt"));
            if recover {
                state
                    .save_recovered_copy(id, target.clone(), "draft")
                    .unwrap();
            } else {
                state.save(id, Some(target.clone()), false).unwrap();
            }
            assert!(outside_lock.load(Ordering::SeqCst));
            assert_eq!(
                std::fs::read_to_string(target).unwrap(),
                if recover { "draft" } else { "source" }
            );
        }
    }

    #[test]
    fn applies_edits_and_advances_version() {
        let mut doc = document("hello\nworld\n");
        let edit = TextEdit {
            from: 6,
            to: 11,
            insert: "there".to_owned(),
        };
        let result = doc.apply_edits(1, &[edit]).unwrap();
        assert!(result.applied);
        assert_eq!(doc.text(), "hello\nthere\n");
        assert_eq!(result.version, 2);
        assert!(result.dirty);
    }

    #[test]
    fn requested_output_cannot_write_a_newer_edit() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("input.txt");
        let output = dir.path().join("output.txt");
        std::fs::write(&source, "base").unwrap();
        std::fs::write(&output, "previous output").unwrap();
        let state = AppState::new();
        let id = open(&state, &source);
        let merged = state
            .with_doc(id, |doc| {
                doc.replace_text("merged")?;
                Ok(doc.version)
            })
            .unwrap();
        state
            .with_doc(id, |doc| doc.replace_text("new edit").map(|_| ()))
            .unwrap();
        assert!(
            state
                .save_version(id, Some(merged), Some(output.clone()), false)
                .is_err()
        );
        assert_eq!(std::fs::read(&output).unwrap(), b"previous output");
        assert_eq!(std::fs::read(&source).unwrap(), b"base");
        state
            .with_doc(id, |doc| {
                assert_eq!(doc.path, source);
                assert_eq!(doc.text(), "new edit");
                assert!(doc.meta().dirty);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn stale_edits_are_rejected_without_changing_text() {
        let mut doc = document("abc\n");
        let edit = TextEdit {
            from: 0,
            to: 1,
            insert: "x".to_owned(),
        };
        let result = doc.apply_edits(99, &[edit]).unwrap();
        assert!(!result.applied);
        assert_eq!(doc.text(), "abc\n");
        assert_eq!(doc.version, 1);
    }

    #[test]
    fn disjoint_separator_copies_validate_ranges_before_changing_a_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixed.txt");
        let original = b"a\r\nb\rc\nd";
        std::fs::write(&path, original).unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        let version = DocumentVersion { id, version: 1 };
        let edit = Utf8Edit {
            from: 0,
            to: 7,
            insert: "c\nb\na\nd".into(),
        };
        for runs in [
            vec![(0, 2..3), (2, 2..4)],
            vec![(0, 2..3), (usize::MAX, 0..1)],
        ] {
            assert!(
                state
                    .plan_line_edit_endings(version, &edit, Some(LineEndingEdit::Copies(runs)))
                    .is_err()
            );
        }
        let layout = LineEndingEdit::Copies(vec![(0, 2..3), (1, 1..2), (2, 0..1)]);
        let endings = state
            .plan_line_edit_endings(version, &edit, Some(layout))
            .unwrap()
            .unwrap();
        assert_eq!(endings.new.0.as_slice(), &[Eol::Lf, Eol::Cr, Eol::CrLf]);
        assert!(
            state
                .apply_utf8_edits_with_endings(version, &[edit], endings.new)
                .unwrap()
                .applied
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        state.save(id, None, false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"c\nb\ra\r\nd");
    }

    #[test]
    fn moving_a_block_across_an_empty_row_does_not_merge_cr_and_lf() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mixed.txt");
        let original = b"a\nb\r\r\nc";
        std::fs::write(&path, original).unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        let version = DocumentVersion { id, version: 1 };
        let edit = Utf8Edit {
            from: 0,
            to: 4,
            insert: "b\n\na".into(),
        };
        let endings = state
            .plan_line_edit_endings(version, &edit, Some(LineEndingEdit::RotateLeft(1)))
            .unwrap()
            .unwrap();
        assert_eq!(endings.old.0.as_slice(), &[Eol::Lf, Eol::Cr, Eol::CrLf]);
        assert_eq!(endings.new.0.as_slice(), &[Eol::Cr, Eol::CrLf, Eol::CrLf]);
        assert!(
            state
                .apply_utf8_edits_with_endings(version, &[edit], endings.new)
                .unwrap()
                .applied
        );
        state.save(id, None, false).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes, b"b\r\r\na\r\nc");
        assert_eq!(
            ccmp_io::load_bytes_as(&bytes, "UTF-8").unwrap().text,
            "b\n\na\nc"
        );
    }

    #[test]
    fn utf16_offsets_handle_surrogate_pairs() {
        let mut doc = document("a😀b");
        let edit = TextEdit {
            from: 1,
            to: 3,
            insert: "x".to_owned(),
        };
        doc.apply_edits(1, &[edit]).unwrap();
        assert_eq!(doc.text(), "axb");
    }

    #[test]
    fn multiple_edits_apply_back_to_front() {
        let mut doc = document("one two three");
        let edits = vec![
            TextEdit {
                from: 0,
                to: 3,
                insert: "1".to_owned(),
            },
            TextEdit {
                from: 8,
                to: 13,
                insert: "3".to_owned(),
            },
        ];
        doc.apply_edits(1, &edits).unwrap();
        assert_eq!(doc.text(), "1 two 3");
    }

    #[test]
    fn save_preserves_encoding_eol_and_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.txt");
        let state = AppState::new();
        let id = state
            .insert(
                path.clone(),
                loaded("hello\nworld\n", Eol::CrLf, Bom::Utf8),
                None,
                false,
            )
            .unwrap();
        state.save(id, None, false).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..3], b"\xEF\xBB\xBF");
        assert_eq!(&bytes[3..], b"hello\r\nworld\r\n");
    }

    #[test]
    fn reload_replaces_text_and_clears_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.txt");
        std::fs::write(&path, b"fresh\n").unwrap();
        let state = AppState::new();
        let id = state
            .insert(path, loaded("stale\n", Eol::Lf, Bom::None), None, false)
            .unwrap();
        let edit = TextEdit {
            from: 0,
            to: 5,
            insert: "changed".to_owned(),
        };
        state
            .with_doc(id, |doc| doc.apply_edits(1, &[edit]))
            .unwrap();
        let view = state.reload(id).unwrap();
        assert_eq!(view.text, "fresh\n");
        assert!(!view.meta.dirty);
        assert_eq!(view.meta.line_count, 2);
    }

    fn open(state: &AppState, path: &Path) -> u64 {
        let target = path.canonicalize().unwrap();
        let (loaded, fingerprint) = ccmp_io::load_file_versioned(&target).unwrap();
        state
            .insert(path.to_owned(), loaded, Some((target, fingerprint)), false)
            .unwrap()
    }

    #[test]
    fn versioned_reload_keeps_edits_made_while_waiting_for_document_io() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("original.txt");
        std::fs::write(&path, b"disk\r\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        let expected = DocumentVersion::from(&state.view(id).unwrap().meta);
        let gate = state.with_doc(id, |doc| Ok(doc.io_gate.clone())).unwrap();
        let held = gate.lock().unwrap();
        let result = std::thread::scope(|scope| {
            let reload = scope.spawn(|| state.reload_version(expected, &path, None));
            // The registry, this test and the reload each own one Arc.
            let queued = wait_for_io_gate_owners(&gate, 3);
            let edit = state.with_doc(id, |doc| doc.replace_text("新草稿🧪\n"));
            drop(held);
            assert!(queued, "reload never reached the document gate");
            edit.unwrap();
            reload.join().unwrap()
        });
        assert!(result.unwrap_err().contains("confirm the reload again"));
        let draft = state.view(id).unwrap();
        assert_eq!(draft.text, "新草稿🧪\n");
        assert!(draft.meta.dirty);
        assert_eq!(std::fs::read(&path).unwrap(), b"disk\r\n");
        let decoded = state
            .reload_version(
                DocumentVersion::from(&draft.meta),
                &path,
                Some("UTF-8".into()),
            )
            .unwrap();
        assert_eq!(decoded.text, "disk\n");
        assert_eq!(decoded.meta.encoding_override.as_deref(), Some("UTF-8"));
        assert_eq!(decoded.meta.eol, "crlf");
        assert!(!decoded.meta.dirty);
        let detected = state
            .reload_version(
                DocumentVersion::from(&decoded.meta),
                &path,
                Some("auto".into()),
            )
            .unwrap();
        assert!(detected.meta.encoding_override.is_none());
    }

    #[test]
    fn versioned_reload_refuses_a_save_as_path_change_at_the_same_version() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("original.txt");
        let copy = temp.path().join("copy.txt");
        std::fs::write(&path, b"disk\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        let expected = DocumentVersion::from(&state.view(id).unwrap().meta);
        let saved = state.save(id, Some(copy.clone()), false).unwrap();
        assert_eq!(DocumentVersion::from(&saved), expected);
        std::fs::write(&copy, b"external copy\n").unwrap();
        let result = state.reload_version(expected, &path, None);
        assert!(result.unwrap_err().contains("confirm the reload again"));
        let view = state.view(id).unwrap();
        assert_eq!(view.text, "disk\n");
        assert_eq!(Path::new(&view.meta.path), copy);
        assert_eq!(std::fs::read(path).unwrap(), b"disk\n");
        assert_eq!(std::fs::read(copy).unwrap(), b"external copy\n");
    }

    #[test]
    fn truncated_unicode_reloads_with_explicit_decoder_and_recovers_to_a_copy() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("损坏.txt");
        let copy = temp.path().join("恢复.txt");
        let bytes = b"\xff\xfe\x2d\x4e\r\0\n\0\x41";
        std::fs::write(&path, bytes).unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        assert!(state.view(id).unwrap().meta.encoding_override.is_none());
        let view = state.reload_as(id, Some("UTF-16LE".into())).unwrap();
        assert_eq!(view.meta.encoding_override.as_deref(), Some("UTF-16LE"));
        assert_eq!(view.text, "中\n�");
        assert!(view.meta.lossy);
        state
            .with_doc(id, |doc| doc.replace_text("新中\n�"))
            .unwrap();
        assert!(matches!(
            state.save(id, None, false),
            Err(SaveError::LossySource)
        ));
        assert!(state.view(id).unwrap().meta.dirty);
        let saved = state.save(id, Some(copy.clone()), true).unwrap();
        assert_eq!(saved.encoding_override.as_deref(), Some("UTF-8"));
        assert_eq!(std::fs::read(copy).unwrap(), "新中\r\n�".as_bytes());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert!(
            state
                .reload_as(id, None)
                .unwrap()
                .meta
                .encoding_override
                .is_none()
        );
    }

    #[test]
    fn comparison_export_cannot_overwrite_binary_inputs_or_other_open_documents() {
        let temp = tempfile::tempdir().unwrap();
        let binary = temp.path().join("输入.bin");
        let text = temp.path().join("other.txt");
        let output = temp.path().join("comparison.meldcmp");
        std::fs::write(&binary, b"\0\xff\0").unwrap();
        std::fs::write(&text, b"open text").unwrap();
        let state = AppState::new();
        open(&state, &text);
        let paths = [temp
            .path()
            .join(".")
            .join("输入.bin")
            .to_string_lossy()
            .into_owned()];
        let data = b"[Comparison]\ntype = File\n";
        assert!(
            state
                .write_export_protecting(&binary, data, &paths)
                .is_err()
        );
        assert!(state.write_export_protecting(&text, data, &paths).is_err());
        assert_eq!(std::fs::read(&binary).unwrap(), b"\0\xff\0");
        assert_eq!(std::fs::read(&text).unwrap(), b"open text");
        state
            .write_export_protecting(&output, data, &paths)
            .unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), data);
    }

    // Hold the gate until each request has taken its own Arc and can only
    // proceed after the simulated concurrent change.
    fn wait_for_io_gate_owners(gate: &Arc<Mutex<()>>, owners: usize) -> bool {
        let start = std::time::Instant::now();
        while Arc::strong_count(gate) != owners {
            if start.elapsed() >= std::time::Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        true
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn staged_save_checks_the_selected_directory_link_before_replacement() {
        fn link(root: &Path, target: &str) {
            #[cfg(unix)]
            std::os::unix::fs::symlink(root.join(target), root.join("destination")).unwrap();
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt as _;
                let command = std::process::Command::new("cmd.exe")
                    .current_dir(root)
                    .args(["/d", "/c", "mklink", "/J", "destination", target])
                    .creation_flags(0x0800_0000)
                    .output()
                    .unwrap();
                assert!(command.status.success(), "{:?}", command);
            }
        }

        for (save_as, existing) in [(false, true), (true, true), (true, false)] {
            let temp = tempfile::tempdir().unwrap();
            let dirs = ["original", "redirected"].map(|name| temp.path().join(name));
            for dir in &dirs {
                std::fs::create_dir(dir).unwrap();
                if existing {
                    std::fs::write(dir.join("比较.txt"), b"same original bytes").unwrap();
                }
            }
            link(temp.path(), "original");
            let alias = temp.path().join("destination");
            let requested = alias.join("比较.txt");
            let source = if save_as {
                let separate = temp.path().join("input.txt");
                std::fs::write(&separate, b"source").unwrap();
                separate
            } else {
                requested.clone()
            };
            let state = AppState::new();
            let id = open(&state, &source);
            let draft = "编辑草稿🧪\n";
            state.with_doc(id, |doc| doc.replace_text(draft)).unwrap();
            let snapshot = state.capture_save(id, None).unwrap();
            let destination = snapshot
                .prepare_destination(&state, save_as.then(|| requested.clone()), false)
                .unwrap();
            assert_eq!(destination.target, resolved_target(&requested).unwrap());
            let staged =
                ccmp_io::stage_atomic_write(&destination.target, draft.as_bytes()).unwrap();
            assert_eq!(
                std::fs::read_dir(&dirs[0]).unwrap().count(),
                usize::from(existing) + 1
            );

            // The selected name changes after staging. The old destination's
            // digest still matches, including when both paths were absent.
            #[cfg(unix)]
            std::fs::remove_file(&alias).unwrap();
            #[cfg(windows)]
            std::fs::remove_dir(&alias).unwrap();
            link(temp.path(), "redirected");

            let result = replace_bound_write(&destination.path, staged, destination.expected);
            assert!(
                matches!(&result, Err(IoError::ExternalChange(path)) if *path == requested),
                "save_as={save_as}, existing={existing}: {result:?}"
            );
            for dir in &dirs {
                assert_eq!(
                    std::fs::read_dir(dir).unwrap().count(),
                    usize::from(existing)
                );
                if existing {
                    assert_eq!(
                        std::fs::read(dir.join("比较.txt")).unwrap(),
                        b"same original bytes"
                    );
                }
            }
            let view = state.view(id).unwrap();
            assert!(view.meta.dirty);
            assert_eq!(view.text, draft);
            assert_eq!(Path::new(&view.meta.path), source);
            if !save_as {
                assert!(matches!(
                    state.save(id, None, false),
                    Err(SaveError::ExternalChange { .. })
                ));
            }
            let copy = temp.path().join("另存.txt");
            state.save(id, Some(copy.clone()), true).unwrap();
            assert_eq!(std::fs::read_to_string(copy).unwrap(), draft);
        }
    }

    #[test]
    fn simultaneous_save_as_keeps_the_first_copy_and_the_other_tabs_draft() {
        for existing in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("共同副本.txt");
            if existing {
                std::fs::write(&output, b"old copy").unwrap();
            }
            let state = AppState::new();
            let paths = ["left.txt", "right.txt"].map(|name| dir.path().join(name));
            let ids = paths.each_ref().map(|path| {
                std::fs::write(path, "original").unwrap();
                open(&state, path)
            });
            let drafts = ["左栏草稿", "右栏草稿"];
            for (id, draft) in ids.into_iter().zip(drafts) {
                state.with_doc(id, |doc| doc.replace_text(draft)).unwrap();
            }
            let gate = state
                .target_gate(&resolved_target(&output).unwrap())
                .unwrap();
            let held = gate.lock().unwrap();
            let results = std::thread::scope(|scope| {
                let jobs = ids.map(|id| {
                    let (state, output) = (&state, output.clone());
                    scope.spawn(move || state.save(id, Some(output), existing))
                });
                let queued = wait_for_io_gate_owners(&gate, 3);
                drop(held);
                assert!(
                    queued,
                    "both document writes must reach the same destination gate"
                );
                jobs.map(|job| job.join().unwrap())
            });
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
            let winner = results.iter().position(Result::is_ok).unwrap();
            assert_eq!(std::fs::read_to_string(&output).unwrap(), drafts[winner]);
            let other = 1 - winner;
            assert!(
                matches!(&results[other], Err(SaveError::DestinationChange { path, utf8 }) if Path::new(path) == output && *utf8 == existing)
            );
            let unsaved = state.view(ids[other]).unwrap();
            assert!(unsaved.meta.dirty);
            assert_eq!(Path::new(&unsaved.meta.path), paths[other]);
            assert_eq!(unsaved.text, drafts[other]);
            let retry = dir.path().join("另一份副本.txt");
            state
                .save(ids[other], Some(retry.clone()), existing)
                .unwrap();
            assert_eq!(std::fs::read_to_string(&retry).unwrap(), drafts[other]);
            assert_eq!(std::fs::read_to_string(&output).unwrap(), drafts[winner]);
            for path in paths {
                assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
            }
        }
    }

    #[test]
    fn external_edit_while_recovery_and_export_are_queued_keeps_the_destination() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("original.txt");
        let output = temp.path().join("copy.txt");
        std::fs::write(&source, b"disk").unwrap();
        std::fs::write(&output, b"1111").unwrap();
        let state = AppState::new();
        let id = open(&state, &source);
        state
            .with_doc(id, |doc| doc.replace_text("local draft"))
            .unwrap();
        let gate = state
            .target_gate(&resolved_target(&output).unwrap())
            .unwrap();
        let held = gate.lock().unwrap();
        std::thread::scope(|scope| {
            let recovery =
                scope.spawn(|| state.save_recovered_copy(id, output.clone(), "editor draft"));
            let export = scope.spawn(|| state.write_export(&output, b"export"));
            let queued = wait_for_io_gate_owners(&gate, 3);
            let updated = std::fs::write(&output, b"2222");
            drop(held);
            assert!(queued);
            updated.unwrap();
            assert!(matches!(
                recovery.join().unwrap(),
                Err(SaveError::DestinationChange { utf8: true, .. })
            ));
            assert!(export.join().unwrap().is_err());
        });
        let view = state.view(id).unwrap();
        assert_eq!(view.text, "local draft");
        assert!(view.meta.dirty);
        assert_eq!(Path::new(&view.meta.path), source);
        assert_eq!(std::fs::read(source).unwrap(), b"disk");
        assert_eq!(std::fs::read(output).unwrap(), b"2222");
    }

    #[test]
    fn a_stale_tab_cannot_overwrite_a_save_or_external_edit() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("shared.txt");
        std::fs::write(&path, b"before\n").unwrap();
        let state = AppState::new();
        let first = open(&state, &path);
        let second = open(&state, &path);
        state
            .with_doc(first, |doc| doc.replace_text("saved\n"))
            .unwrap();
        state
            .with_doc(second, |doc| doc.replace_text("other\n"))
            .unwrap();
        state.save(first, None, false).unwrap();
        assert!(matches!(
            state.save(second, None, false),
            Err(SaveError::ExternalChange { .. })
        ));
        assert!(state.view(second).unwrap().meta.dirty);
        assert_eq!(std::fs::read(&path).unwrap(), b"saved\n");
        std::fs::write(&path, b"fresh\n").unwrap();
        assert!(matches!(
            state.save(first, None, false),
            Err(SaveError::ExternalChange { .. })
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"fresh\n");
    }

    #[cfg(feature = "trash")]
    #[test]
    fn trash_refuses_a_revised_document_or_a_path_changed_by_save_as() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("original.txt");
        let copy = temp.path().join("copy.txt");
        std::fs::write(&original, b"disk\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &original);
        let earlier = DocumentVersion::from(&state.view(id).unwrap().meta);
        let earlier_confirmation = state.preview_trash(earlier, &original).unwrap();
        state
            .with_doc(id, |doc| doc.replace_text("draft🧪\n"))
            .unwrap();
        assert!(
            state
                .trash_version(earlier, &original, earlier_confirmation)
                .unwrap_err()
                .contains("confirm")
        );
        let before_save_as = DocumentVersion::from(&state.view(id).unwrap().meta);
        let before_save_as_confirmation = state.preview_trash(before_save_as, &original).unwrap();
        let saved = state.save(id, Some(copy.clone()), false).unwrap();
        assert_eq!(DocumentVersion::from(&saved), before_save_as);
        assert_ne!(saved.path, original.to_string_lossy());
        assert!(
            state
                .trash_version(before_save_as, &original, before_save_as_confirmation)
                .unwrap_err()
                .contains("confirm")
        );
        let current = state.view(id).unwrap().meta;
        assert!(current.has_backing_file && !current.readonly);
        assert_eq!(std::fs::read(&original).unwrap(), b"disk\n");
        assert_eq!(std::fs::read(&copy).unwrap(), "draft🧪\n".as_bytes());
    }

    #[cfg(all(windows, feature = "trash"))]
    #[test]
    fn trash_rejects_a_literal_ntfs_name_and_keeps_the_dirty_document() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ordinary = root.join("entry.txt");
        let literal = root.join("entry.txt.");
        std::fs::write(&ordinary, b"ordinary\n").unwrap();
        std::fs::write(&literal, b"literal\r\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &literal);
        let draft = "draft🧪\n";
        state.with_doc(id, |doc| doc.replace_text(draft)).unwrap();
        let stamp = DocumentVersion::from(&state.view(id).unwrap().meta);
        let confirmed = state.preview_trash(stamp, &literal).unwrap();
        let error = state.trash_version(stamp, &literal, confirmed).unwrap_err();
        assert!(error.contains("cannot safely identify this exact path"));
        let view = state.view(id).unwrap();
        assert_eq!(DocumentVersion::from(&view.meta), stamp);
        assert!(view.meta.has_backing_file && view.meta.dirty && !view.meta.readonly);
        assert_eq!(view.text, draft);
        assert_eq!(std::fs::read(ordinary).unwrap(), b"ordinary\n");
        assert_eq!(std::fs::read(&literal).unwrap(), b"literal\r\n");
        std::fs::remove_file(literal).unwrap();
    }

    #[test]
    fn unrepresentable_edit_requires_an_explicit_utf8_copy() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("legacy.txt");
        let copy = temp.path().join("utf8.txt");
        std::fs::write(&path, b"caf\xe9\r\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        state
            .with_doc(id, |doc| doc.replace_text("caf\u{e9} \u{4e2d}\n"))
            .unwrap();
        assert!(matches!(
            state.save(id, None, false),
            Err(SaveError::EncodingLoss { .. })
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"caf\xe9\r\n");
        assert!(state.view(id).unwrap().meta.dirty);
        let meta = state.save(id, Some(copy.clone()), true).unwrap();
        assert!(!meta.dirty);
        assert_eq!(
            std::fs::read_to_string(copy).unwrap(),
            "caf\u{e9} \u{4e2d}\r\n"
        );
    }

    #[test]
    fn shift_jis_save_rejects_an_edit_that_reopens_as_another_character() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("price.txt");
        let copy = temp.path().join("price-utf8.txt");
        std::fs::write(&path, b"100\r\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        state.reload_as(id, Some("Shift_JIS".into())).unwrap();
        state
            .with_doc(id, |doc| doc.replace_text("¥100\n"))
            .unwrap();
        assert!(matches!(
            state.save(id, None, false),
            Err(SaveError::EncodingLoss { .. })
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"100\r\n");
        assert!(state.view(id).unwrap().meta.dirty);
        state.save(id, Some(copy.clone()), true).unwrap();
        assert_eq!(std::fs::read(copy).unwrap(), "¥100\r\n".as_bytes());
    }

    #[test]
    fn strict_gb2312_save_keeps_mixed_endings_and_rejects_a_gbk_only_edit() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("旧格式.txt");
        let copy = temp.path().join("UTF-8.txt");
        std::fs::write(&path, b"\xa1\xa4\xa1\xaa\xd6\xd0\r\n\xce\xc4\rASCII\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &path);
        let view = state.reload_as(id, Some("EUC-CN".into())).unwrap();
        assert_eq!(view.text, "・―中\n文\nASCII\n");
        assert_eq!(view.meta.encoding_override.as_deref(), Some("EUC-CN"));
        assert!(view.meta.mixed_eol && !view.meta.lossy);

        let insert = |version, text: &str| {
            let offset = "・―中".len();
            state
                .apply_utf8_edits(
                    id,
                    version,
                    &[Utf8Edit {
                        from: offset,
                        to: offset,
                        insert: text.into(),
                    }],
                )
                .unwrap()
        };
        insert(view.meta.version, "!");
        let saved = state.save(id, None, false).unwrap();
        let saved_bytes = b"\xa1\xa4\xa1\xaa\xd6\xd0!\r\n\xce\xc4\rASCII\n";
        assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);
        assert_eq!(saved.encoding, "EUC-CN");

        insert(saved.version, "丂");
        assert!(matches!(
            state.save(id, None, false),
            Err(SaveError::EncodingLoss { encoding }) if encoding == "EUC-CN"
        ));
        assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);
        assert!(state.view(id).unwrap().meta.dirty);
        let meta = state.save(id, Some(copy.clone()), true).unwrap();
        assert_eq!(meta.encoding_override.as_deref(), Some("UTF-8"));
        assert!(!meta.dirty);
        assert_eq!(
            std::fs::read(&copy).unwrap(),
            "・―中丂!\r\n文\rASCII\n".as_bytes()
        );
        assert_eq!(std::fs::read(path).unwrap(), saved_bytes);
    }

    #[test]
    fn committing_a_save_keeps_edits_made_after_the_snapshot_dirty() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("versioned.txt");
        let mut doc = document("one\n");
        doc.path = path.clone();
        let snapshot = doc.snapshot();
        doc.replace_text("two\n").unwrap();
        let destination = snapshot
            .prepare_destination(&AppState::default(), None, false)
            .unwrap();
        let written = snapshot.write(destination).unwrap();
        assert!(doc.mark_saved(&snapshot, written).dirty);
        assert_eq!(doc.text(), "two\n");
        assert_eq!(std::fs::read_to_string(path).unwrap(), "one\n");
    }

    #[test]
    fn a_captured_save_cannot_rebind_a_document_saved_as_another_file() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("input.txt");
        let output = dir.path().join("copy.txt");
        std::fs::write(&original, "原文\r\n").unwrap();
        let state = AppState::new();
        let id = open(&state, &original);
        let version = state.view(id).unwrap().meta.version;
        let snapshot = state.capture_save(id, Some(version)).unwrap();

        let saved = state.save(id, Some(output.clone()), false).unwrap();
        assert_eq!(saved.version, version);
        state
            .with_doc(id, |doc| doc.replace_text("后续编辑🧪\n"))
            .unwrap();
        assert!(state.save_captured(snapshot, None, false).is_err());

        let current = state.view(id).unwrap();
        assert_eq!(Path::new(&current.meta.path), output);
        assert!(current.meta.dirty);
        assert_eq!(current.text, "后续编辑🧪\n");
        for path in [original, output] {
            assert_eq!(std::fs::read_to_string(path).unwrap(), "原文\r\n");
        }
    }

    #[test]
    fn stale_requests_and_split_surrogates_do_not_change_the_document() {
        let state = AppState::new();
        let id = state
            .insert(
                PathBuf::from("memory.txt"),
                loaded("a😀b", Eol::Lf, Bom::None),
                None,
                false,
            )
            .unwrap();
        let edit = TextEdit {
            from: 2,
            to: 3,
            insert: String::new(),
        };
        assert!(
            state
                .with_doc(id, |doc| doc.apply_edits(1, &[edit]))
                .is_err()
        );
        assert_eq!(state.text(id).unwrap(), "a😀b");
        let [original] = state.diff_inputs([id], Some([1])).unwrap();
        assert!(Arc::ptr_eq(
            &original,
            &state.diff_inputs([id], Some([1])).unwrap()[0]
        ));
        state.with_doc(id, |doc| doc.replace_text("next")).unwrap();
        assert!(state.diff_inputs([id], Some([1])).is_err());
        assert_eq!(
            state.diff_inputs([id], Some([2])).unwrap()[0].text(),
            "next"
        );
    }

    #[test]
    fn diff_reindexes_batched_editor_changes_and_shares_strict_line_storage() {
        let state = AppState::new();
        let initial = "first\n甲🧪\nend";
        let expected = "头\nfirst\n甲\n新\nend";
        let [left, right] = [initial, expected].map(|text| {
            state
                .insert(
                    PathBuf::from("memory.txt"),
                    loaded(text, Eol::Lf, Bom::None),
                    None,
                    false,
                )
                .unwrap()
        });
        let [before, other] = state.diff_inputs([left, right], Some([1, 1])).unwrap();
        let [strict_before, strict_other] = state
            .diff_inputs_with_endings([left, right], Some([1, 1]), true)
            .unwrap();
        assert_eq!(before.text().as_ptr(), strict_before.text().as_ptr());
        assert_eq!(other.text().as_ptr(), strict_other.text().as_ptr());

        state
            .with_doc(left, |doc| {
                doc.apply_edits(
                    1,
                    &[TextEdit {
                        from: 7,
                        to: 9,
                        insert: "\n新".into(),
                    }],
                )
            })
            .unwrap();
        state
            .apply_utf8_edits(
                left,
                2,
                &[Utf8Edit {
                    from: 0,
                    to: 0,
                    insert: "头\n".into(),
                }],
            )
            .unwrap();
        assert!(state.diff_inputs([left], Some([2])).is_err());
        assert_eq!(state.text(left).unwrap(), expected);
        let search = state.text_snapshots(&[left], Some(&[3])).unwrap();
        assert_eq!(search[0].text(), expected);
        assert_eq!(before.text(), initial);

        let [strict, still_other] = state
            .diff_inputs_with_endings([left, right], Some([3, 1]), true)
            .unwrap();
        let [current, right_index] = state.diff_inputs([left, right], Some([3, 1])).unwrap();
        assert_eq!(current.text(), expected);
        assert_eq!(current.text().as_ptr(), strict.text().as_ptr());
        assert!(Arc::ptr_eq(&right_index, &other));
        assert!(Arc::ptr_eq(&still_other, &strict_other));
        let changed = |a, b| {
            ccmp_core::diff_pair(a, b, ccmp_core::Algorithm::Histogram)
                .chunks
                .iter()
                .any(|chunk| chunk.kind.is_change())
        };
        assert!(!changed(&strict, &strict_other));

        state
            .with_doc(left, |doc| doc.set_endings(Eol::Cr, 3))
            .unwrap();
        let [new_plain] = state.diff_inputs([left], Some([4])).unwrap();
        let [new_strict] = state
            .diff_inputs_with_endings([left], Some([4]), true)
            .unwrap();
        assert!(Arc::ptr_eq(&new_plain, &current));
        assert_eq!(new_strict.text().as_ptr(), current.text().as_ptr());
        assert!(changed(&new_strict, &strict_other));
    }
}

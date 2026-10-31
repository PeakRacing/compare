//! In-memory document registry.
//!
//! The Rust side owns the authoritative text. CodeMirror mirrors it and sends
//! edit deltas (UTF-16 code-unit offsets, as used by the DOM and CodeMirror).
//! Keeping the text here means saving never has to round-trip through the
//! webview, and later milestones can reuse the same model for merge output.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ccmp_io::{Bom, Eol, LoadedText};
use ropey::Rope;
use serde::{Deserialize, Serialize};

/// One CodeMirror change: replace `from..to` (UTF-16 code units) with `insert`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEdit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocMeta {
    pub doc_id: u64,
    pub path: String,
    pub name: String,
    pub encoding: String,
    pub eol: String,
    pub bom: String,
    pub readonly: bool,
    pub dirty: bool,
    pub version: u64,
    pub line_count: u32,
    pub mixed_eol: bool,
    pub lossy: bool,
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
    /// False when `base_version` was stale; the caller should resync its text.
    pub applied: bool,
}

#[derive(Debug)]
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
}

impl Document {
    pub fn from_loaded(id: u64, path: PathBuf, loaded: LoadedText) -> Self {
        let line_count = loaded.line_count;
        Self {
            id,
            path,
            rope: Rope::from_str(&loaded.text),
            encoding: loaded.encoding,
            eol: loaded.eol,
            bom: loaded.bom,
            readonly: false,
            version: 1,
            saved_version: 1,
            line_count,
            mixed_eol: loaded.mixed_eol,
            lossy: loaded.lossy,
        }
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn dirty(&self) -> bool {
        self.version != self.saved_version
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
            eol: self.eol.as_str().to_owned(),
            bom: bom_label(self.bom).to_owned(),
            readonly: self.readonly,
            dirty: self.dirty(),
            version: self.version,
            line_count: self.line_count,
            mixed_eol: self.mixed_eol,
            lossy: self.lossy,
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
        if self.readonly {
            return Err("document is read-only".to_owned());
        }
        if base_version != self.version {
            return Ok(EditResult {
                version: self.version,
                dirty: self.dirty(),
                line_count: self.line_count,
                applied: false,
            });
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
        for (from, to, insert) in converted {
            self.rope.remove(from..to);
            if !insert.is_empty() {
                self.rope.insert(from, insert);
            }
        }

        self.version += 1;
        self.line_count = self.rope.len_lines() as u32;
        Ok(EditResult {
            version: self.version,
            dirty: self.dirty(),
            line_count: self.line_count,
            applied: true,
        })
    }

    pub fn save(&mut self) -> Result<DocMeta, String> {
        let path = self.path.clone();
        self.save_to(&path)
    }

    /// Replace the whole document (used by auto-merge). Bumps the version so
    /// the editor resynchronises from the returned view.
    pub fn replace_text(&mut self, text: &str) -> Result<(), String> {
        if self.readonly {
            return Err("document is read-only".to_owned());
        }
        self.rope = ropey::Rope::from_str(text);
        self.line_count = self.rope.len_lines() as u32;
        self.version += 1;
        Ok(())
    }

    pub fn save_to(&mut self, path: &std::path::Path) -> Result<DocMeta, String> {
        let text = self.text();
        let (bytes, had_errors) = ccmp_io::encode_text(&text, self.eol, &self.encoding, self.bom)
            .map_err(|err| err.to_string())?;
        ccmp_io::save_atomic(path, &bytes).map_err(|err| err.to_string())?;
        self.path = path.to_path_buf();
        self.lossy = had_errors;
        self.saved_version = self.version;
        Ok(self.meta())
    }

    /// Exchange the contents and metadata of two documents, keeping their ids
    /// stable so the UI panes can simply swap which document they display.
    pub fn swap_with(&mut self, other: &mut Document) {
        std::mem::swap(self, other);
        std::mem::swap(&mut self.id, &mut other.id);
    }

    pub fn reload(&mut self) -> Result<DocView, String> {
        let loaded = ccmp_io::load_file(&self.path).map_err(|err| err.to_string())?;
        if loaded.is_binary {
            return Err(format!("{} looks like a binary file", self.path.display()));
        }
        self.rope = Rope::from_str(&loaded.text);
        self.encoding = loaded.encoding;
        self.eol = loaded.eol;
        self.bom = loaded.bom;
        self.line_count = loaded.line_count;
        self.mixed_eol = loaded.mixed_eol;
        self.lossy = loaded.lossy;
        self.version += 1;
        self.saved_version = self.version;
        Ok(self.view())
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
    docs: Mutex<HashMap<u64, Document>>,
    next_id: AtomicU64,
}
impl AppState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn insert(&self, path: PathBuf, loaded: LoadedText) -> Result<u64, String> {
        let id = self.next_id();
        let mut docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        docs.insert(id, Document::from_loaded(id, path, loaded));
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

    pub fn swap(&self, left_id: u64, right_id: u64) -> Result<(), String> {
        let mut docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        let mut left = docs
            .remove(&left_id)
            .ok_or_else(|| format!("unknown document {left_id}"))?;
        let mut right = docs
            .remove(&right_id)
            .ok_or_else(|| format!("unknown document {right_id}"))?;
        left.swap_with(&mut right);
        docs.insert(left_id, left);
        docs.insert(right_id, right);
        Ok(())
    }

    pub fn path_of(&self, doc_id: u64) -> Result<PathBuf, String> {
        self.with_doc(doc_id, |doc| Ok(doc.path.clone()))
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

    pub fn texts_of3(
        &self,
        local: u64,
        merged: u64,
        remote: u64,
    ) -> Result<(String, String, String), String> {
        let docs = self
            .docs
            .lock()
            .map_err(|_| "document registry is poisoned")?;
        let get = |id: u64| {
            docs.get(&id)
                .map(Document::text)
                .ok_or_else(|| format!("unknown document {id}"))
        };
        Ok((get(local)?, get(merged)?, get(remote)?))
    }

    pub fn remove(&self, doc_id: u64) {
        if let Ok(mut docs) = self.docs.lock() {
            docs.remove(&doc_id);
        }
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
        let mut doc = Document::from_loaded(
            1,
            path.clone(),
            loaded("hello\nworld\n", Eol::CrLf, Bom::Utf8),
        );
        doc.save().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..3], b"\xEF\xBB\xBF");
        assert_eq!(&bytes[3..], b"hello\r\nworld\r\n");
    }

    #[test]
    fn reload_replaces_text_and_clears_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.txt");
        std::fs::write(&path, b"fresh\n").unwrap();
        let mut doc = Document::from_loaded(1, path, loaded("stale\n", Eol::Lf, Bom::None));
        let edit = TextEdit {
            from: 0,
            to: 5,
            insert: "changed".to_owned(),
        };
        doc.apply_edits(1, &[edit]).unwrap();
        let view = doc.reload().unwrap();
        assert_eq!(view.text, "fresh\n");
        assert!(!view.meta.dirty);
        assert_eq!(view.meta.line_count, 2);
    }
}

use super::{
    AppState, DocMeta, Document, DocumentVersion, FileFingerprint, Ordering, Path, PathBuf,
};
use ccmp_fs::EntryIdentity;

const CONFIRM_AGAIN: &str = "document or path changed; confirm the trash target again";
const ENTRY_CHANGED: &str = "file entry changed on disk; confirm the trash target again";

pub(super) struct PendingDocumentTrash {
    id: u64,
    version: u64,
    path: PathBuf,
    origin: (PathBuf, FileFingerprint),
    entries: [EntryIdentity; 2],
}

impl PendingDocumentTrash {
    fn matches_document(&self, doc: &Document) -> bool {
        !doc.readonly
            && doc.version == self.version
            && doc.path == self.path
            && doc.origin.as_ref() == Some(&self.origin)
    }

    fn check_entries(&self) -> Result<(), String> {
        if trash_entries(&self.path, &self.origin.0)? != self.entries {
            return Err(ENTRY_CHANGED.into());
        }
        Ok(())
    }
}

fn trash_entries(path: &Path, target: &Path) -> Result<[EntryIdentity; 2], String> {
    let identity = |path| EntryIdentity::at(path).map_err(|_| ENTRY_CHANGED.to_owned());
    let selected = identity(path)?;
    if path.canonicalize().ok().as_deref() != Some(target) {
        return Err(ENTRY_CHANGED.into());
    }
    // Keep both identities when a link was selected. Its entry is the one to
    // recycle, while the resolved file is the one whose bytes were loaded.
    let backing = if path == target {
        selected
    } else {
        identity(target)?
    };
    Ok([selected, backing])
}

impl AppState {
    /// Capture the selected entry and its backing file before showing a trash
    /// confirmation. A new preview replaces the previous one for this document.
    pub fn preview_trash(
        &self,
        expected: DocumentVersion,
        expected_path: &Path,
    ) -> Result<u64, String> {
        let gate = self.with_doc(expected.id, |doc| Ok(doc.io_gate.clone()))?;
        let _doc_write = gate.lock().map_err(|_| "document IO is poisoned")?;
        let (path, origin) = self.with_doc(expected.id, |doc| {
            if doc.version != expected.version || doc.path != expected_path {
                return Err(CONFIRM_AGAIN.into());
            }
            if doc.readonly {
                return Err("document is read-only".into());
            }
            let origin = doc.origin.clone().ok_or("document has no backing file")?;
            Ok((doc.path.clone(), origin))
        })?;
        let gate = self.target_gate(&origin.0)?;
        let _target_write = gate.lock().map_err(|_| "document IO is poisoned")?;
        let entries = trash_entries(&path, &origin.0)?;
        let id = self.next_trash_id.fetch_add(1, Ordering::Relaxed) + 1;
        let pending = PendingDocumentTrash {
            id,
            version: expected.version,
            path,
            origin,
            entries,
        };
        self.with_doc(expected.id, |doc| {
            if !pending.matches_document(doc) {
                return Err(CONFIRM_AGAIN.into());
            }
            doc.pending_trash = Some(pending);
            Ok(id)
        })
    }

    /// Consume the matching preview and recycle the same file entry, preserving
    /// the open editor buffer so it can still be saved as a copy.
    pub fn trash_version(
        &self,
        expected: DocumentVersion,
        expected_path: &Path,
        confirmation_id: u64,
    ) -> Result<DocMeta, String> {
        let gate = self.with_doc(expected.id, |doc| Ok(doc.io_gate.clone()))?;
        let _doc_write = gate.lock().map_err(|_| "document IO is poisoned")?;
        let pending = self.with_doc(expected.id, |doc| {
            if !doc.pending_trash.as_ref().is_some_and(|pending| {
                pending.id == confirmation_id
                    && pending.version == expected.version
                    && pending.path == expected_path
            }) {
                return Err(CONFIRM_AGAIN.into());
            }
            let pending = doc.pending_trash.take().expect("matching trash preview");
            if !pending.matches_document(doc) {
                return Err(CONFIRM_AGAIN.into());
            }
            Ok(pending)
        })?;
        let (target, stamp) = &pending.origin;
        let gate = self.target_gate(target)?;
        let _target_write = gate.lock().map_err(|_| "document IO is poisoned")?;
        pending.check_entries()?;
        if ccmp_io::file_fingerprint(target).map_err(|err| err.to_string())? != Some(*stamp) {
            return Err("file changed on disk; reload it before deleting".into());
        }
        self.with_doc(expected.id, |doc| {
            if !pending.matches_document(doc) {
                return Err(CONFIRM_AGAIN.into());
            }
            Ok(())
        })?;
        pending.check_entries()?;
        ccmp_fs::trash_confirmed_path(&pending.path, pending.entries[0])
            .map_err(|err| err.to_string())?;
        self.with_doc(expected.id, |doc| {
            doc.origin = None;
            doc.readonly = true;
            doc.protected = true;
            Ok(doc.meta())
        })
    }
}

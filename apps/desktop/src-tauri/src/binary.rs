//! Tauri transport for the shared binary comparison.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ccmp_service::{AppState, BinaryComparison, InputAccess};
use serde::Serialize;
use tauri::State;

const PAGE: usize = 128;

#[derive(Default)]
pub struct BinaryStore {
    sessions: Mutex<HashMap<u64, Arc<BinarySession>>>,
    next_id: AtomicU64,
}

struct BinarySession {
    comparison: BinaryComparison,
    access: [InputAccess; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BinarySummary {
    session_id: u64,
    paths: [String; 2],
    sizes: [usize; 2],
    rows: usize,
    changed_bytes: usize,
    elapsed_ms: u64,
    protected: bool,
}

#[derive(Serialize)]
pub struct HexRow {
    offset: usize,
    left: Vec<u8>,
    right: Vec<u8>,
    mask: u16,
}

impl BinaryStore {
    fn insert(
        &self,
        comparison: BinaryComparison,
        access: [InputAccess; 2],
    ) -> Result<BinarySummary, String> {
        let session_id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let summary = BinarySummary {
            session_id,
            paths: comparison
                .paths()
                .each_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            sizes: comparison.sizes(),
            rows: comparison.row_count(),
            changed_bytes: comparison.changed_bytes(),
            elapsed_ms: comparison.elapsed_ms(),
            protected: access.iter().any(InputAccess::is_protected),
        };
        self.sessions
            .lock()
            .map_err(|_| "binary registry unavailable")?
            .insert(session_id, Arc::new(BinarySession { comparison, access }));
        Ok(summary)
    }

    fn detach(&self, id: u64) -> Result<Option<Arc<BinarySession>>, String> {
        Ok(self
            .sessions
            .lock()
            .map_err(|_| "binary registry unavailable")?
            .remove(&id))
    }

    fn find(&self, id: u64) -> Result<Arc<BinarySession>, String> {
        self.sessions
            .lock()
            .map_err(|_| "binary registry unavailable")?
            .get(&id)
            .cloned()
            .ok_or_else(|| "binary comparison is closed".into())
    }

    pub(super) fn access_for(
        &self,
        id: u64,
        paths: [&Path; 2],
    ) -> Result<[InputAccess; 2], String> {
        let session = self.find(id)?;
        if session.comparison.paths().each_ref().map(PathBuf::as_path) != paths {
            return Err("binary comparison inputs have changed".into());
        }
        Ok(session.access.clone())
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri state and existing IPC fields.
pub async fn binary_open(
    store: State<'_, BinaryStore>,
    state: State<'_, Arc<AppState>>,
    folders: State<'_, Arc<crate::folder::FolderStore>>,
    left: String,
    right: String,
    folder_session_id: Option<u64>,
    folder_scan_revision: Option<u64>,
    source_doc_ids: Option<Vec<Option<u64>>>,
    protected: Option<bool>,
) -> Result<BinarySummary, String> {
    let paths = [left, right];
    let inputs = paths.each_ref().map(PathBuf::from);
    let folders = Arc::clone(&folders);
    let state = Arc::clone(&state);
    let (session, access) = tauri::async_runtime::spawn_blocking(move || {
        let access = super::input_access(
            &state,
            &folders,
            inputs.each_ref().map(PathBuf::as_path),
            source_doc_ids.as_deref(),
            folder_session_id,
            folder_scan_revision,
            protected.unwrap_or(false),
        )?;
        Ok::<_, String>((BinaryComparison::open(inputs)?, access))
    })
    .await
    .map_err(|err| err.to_string())??;
    store.insert(session, access)
}

#[tauri::command]
pub fn binary_page(
    store: State<'_, BinaryStore>,
    session_id: u64,
    start: usize,
) -> Result<Vec<HexRow>, String> {
    let session = store.find(session_id)?;
    let session = &session.comparison;
    Ok((start..start.saturating_add(PAGE).min(session.row_count()))
        .filter_map(|index| session.row(index))
        .map(|row| HexRow {
            offset: row.offset,
            left: row.bytes[0].to_vec(),
            right: row.bytes[1].to_vec(),
            mask: row.mask,
        })
        .collect())
}

#[tauri::command]
pub fn binary_nearest(
    store: State<'_, BinaryStore>,
    session_id: u64,
    start: usize,
    previous: bool,
) -> Result<Option<usize>, String> {
    Ok(store.find(session_id)?.comparison.nearest(start, previous))
}

#[tauri::command]
pub fn binary_close(store: State<'_, BinaryStore>, session_id: u64) -> Result<(), String> {
    let session = store.detach(session_id)?;
    drop(tauri::async_runtime::spawn_blocking(move || drop(session)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccmp_service::{FolderStore, LoadTextOptions, Utf8Edit, register_files};
    use std::fs;

    #[test]
    fn ordinary_folder_files_remain_writable_after_hex_to_text() {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let roots = dirs.each_ref().map(|dir| dir.path().to_owned());
        let files = roots.each_ref().map(|dir| dir.join("data"));
        for file in &files {
            fs::write(file, b"hello").unwrap();
        }
        let folders = FolderStore::default();
        let scan = folders.open(roots.to_vec(), Default::default()).unwrap();
        let files = [0, 1].map(|side| {
            folders
                .file_path(scan.revision(), scan.children[0].id, side)
                .unwrap()
        });
        let paths = files.each_ref().map(PathBuf::as_path);
        let state = AppState::new();
        let scoped_access = |scan_revision| {
            crate::input_access(
                &state,
                &folders,
                paths,
                None,
                Some(scan.session_id),
                scan_revision,
                false,
            )
        };
        assert!(scoped_access(None).is_ok());
        let access = scoped_access(Some(scan.scan_revision)).unwrap();
        let store = BinaryStore::default();
        let hex = store
            .insert(BinaryComparison::open(files.clone()).unwrap(), access)
            .unwrap();
        assert!(!hex.protected);
        folders.refresh(scan.revision(), None).unwrap();
        assert!(scoped_access(Some(scan.scan_revision)).is_err());
        drop(folders.detach(scan.session_id).unwrap());
        let rights = store.access_for(hex.session_id, paths).unwrap();
        let docs = register_files(
            &state,
            paths,
            LoadTextOptions {
                force_text: true,
                access: &rights,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        for (doc, file) in docs.iter().zip(&files) {
            assert!(!doc.meta.readonly && !doc.meta.protected);
            assert!(
                state
                    .apply_utf8_edits(
                        doc.meta.doc_id,
                        doc.meta.version,
                        &[Utf8Edit {
                            from: 0,
                            to: 5,
                            insert: "已保存".into()
                        }]
                    )
                    .unwrap()
                    .applied
            );
            state.save(doc.meta.doc_id, None, false).unwrap();
            assert_eq!(fs::read_to_string(file).unwrap(), "已保存");
        }
    }

    #[test]
    fn reopened_panes_keep_their_own_lease_and_lock_until_the_last_close() {
        let archive = tempfile::tempdir().unwrap();
        let disk = tempfile::tempdir().unwrap();
        let files = [archive.path().join("entry"), disk.path().join("editable")];
        for file in &files {
            fs::write(file, b"original").unwrap();
        }
        let state = AppState::new();
        let folders = FolderStore::default();
        let paths = files.each_ref().map(PathBuf::as_path);
        let docs = register_files(
            &state,
            paths,
            LoadTextOptions {
                access: &[
                    InputAccess {
                        lease: Some(Arc::new(archive)),
                        ..Default::default()
                    },
                    InputAccess {
                        readonly: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let ids = docs.map(|d| Some(d.meta.doc_id));
        let get = |ids: &[Option<u64>]| {
            crate::input_access(&state, &folders, paths, Some(ids), None, None, false)
        };
        assert!(get(&[ids[1], ids[0]]).is_err());
        let mixed = get(&[ids[0], None]).unwrap();
        assert!(mixed[0].is_protected() && !mixed[1].readonly && !mixed[1].is_protected());
        drop(mixed);
        let store = BinaryStore::default();
        let hex = store
            .insert(
                BinaryComparison::open(files.clone()).unwrap(),
                get(&ids).unwrap(),
            )
            .unwrap();
        assert!(hex.protected);
        for id in ids.into_iter().flatten() {
            state.remove(id);
        }
        assert!(get(&ids).is_err());
        assert!(files[0].exists());
        assert!(
            store
                .access_for(hex.session_id, [paths[1], paths[0]])
                .is_err()
        );
        let [archive, disk] = register_files(
            &state,
            paths,
            LoadTextOptions {
                access: &store.access_for(hex.session_id, paths).unwrap(),
                force_text: true,
                ..Default::default()
            },
            None,
        )
        .unwrap()
        .map(|d| d.meta);
        drop(store.detach(hex.session_id).unwrap());
        assert!(store.access_for(hex.session_id, paths).is_err());
        assert!(archive.protected && archive.readonly && disk.readonly && !disk.protected);
        assert!(state.set_readonly(archive.doc_id, false).is_err());
        state.set_readonly(disk.doc_id, false).unwrap();
        assert_eq!(fs::read(&files[0]).unwrap(), b"original");
        state.remove(archive.doc_id);
        assert!(!files[0].exists());
        assert!(files[1].exists());
    }
}

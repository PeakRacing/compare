//! Tauri transport for revision-scoped folder comparisons.
use std::path::PathBuf;
use std::sync::Arc;

use ccmp_fs::ScanOptions;
pub use ccmp_service::FolderStore;
use ccmp_service::{FOLDER_ALL_STATES, FolderPage, FolderPreview, FolderRevision, FolderSummary};
use tauri::State;

fn revision(session_id: u64, scan_revision: u64) -> FolderRevision {
    FolderRevision {
        session_id,
        scan_revision,
    }
}

#[tauri::command]
pub async fn folder_open(
    store: State<'_, Arc<FolderStore>>,
    paths: Vec<String>,
    options: Option<ScanOptions>,
) -> Result<FolderSummary, String> {
    let store = Arc::clone(&store);
    let paths = paths.into_iter().map(PathBuf::from).collect();
    tauri::async_runtime::spawn_blocking(move || store.open(paths, options.unwrap_or_default()))
        .await
        .map_err(|err| err.to_string())?
}

#[tauri::command]
pub fn folder_close(store: State<'_, Arc<FolderStore>>, session_id: u64) -> Result<(), String> {
    let lease = store.detach(session_id)?;
    drop(tauri::async_runtime::spawn_blocking(move || drop(lease)));
    Ok(())
}

#[tauri::command]
pub async fn folder_refresh(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    options: Option<ScanOptions>,
    reload_archives: Option<bool>,
) -> Result<FolderSummary, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        let at = revision(session_id, scan_revision);
        if reload_archives.unwrap_or(false) {
            store.refresh_sources(at, options)
        } else {
            store.refresh(at, options)
        }
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn folder_children(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    parent: u32,
    offset: Option<usize>,
    state_mask: Option<u8>,
) -> Result<FolderPage, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        store.filtered_children(
            revision(session_id, scan_revision),
            parent,
            offset.unwrap_or(0),
            state_mask.unwrap_or(FOLDER_ALL_STATES),
        )
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn folder_flat(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    offset: Option<usize>,
    differing_only: Option<bool>,
    state_mask: Option<u8>,
) -> Result<FolderPage, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        store.filtered_flat(
            revision(session_id, scan_revision),
            offset.unwrap_or(0),
            differing_only.unwrap_or(false),
            state_mask.unwrap_or(FOLDER_ALL_STATES),
        )
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn folder_comparison_batch(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    marked: Option<Vec<u32>>,
) -> Result<ccmp_service::FolderComparisonBatch, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        store.comparison_batch(revision(session_id, scan_revision), marked.as_deref())
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn folder_path(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    node_id: u32,
    side: usize,
) -> Result<String, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        store
            .file_path(revision(session_id, scan_revision), node_id, side)?
            .into_os_string()
            .into_string()
            .map_err(|_| "path cannot be displayed as UTF-8".into())
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn folder_preview(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    node_id: u32,
    side: usize,
    destination: Option<usize>,
) -> Result<FolderPreview, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        store.preview(
            revision(session_id, scan_revision),
            node_id,
            side,
            destination,
        )
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
#[allow(
    clippy::too_many_arguments,
    reason = "Keep the named Tauri command arguments compatible with existing clients"
)]
pub async fn folder_copy(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    node_id: u32,
    from_side: usize,
    to_side: usize,
    overwrite: Option<bool>,
    confirmation_id: u64,
) -> Result<FolderSummary, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        store.copy(
            revision(session_id, scan_revision),
            node_id,
            from_side,
            to_side,
            overwrite.unwrap_or(false),
            confirmation_id,
        )
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn folder_delete(
    store: State<'_, Arc<FolderStore>>,
    session_id: u64,
    scan_revision: u64,
    node_id: u32,
    side: usize,
    confirmation_id: u64,
) -> Result<FolderSummary, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        store.delete(
            revision(session_id, scan_revision),
            node_id,
            side,
            confirmation_id,
        )
    })
    .await
    .map_err(|err| err.to_string())?
}

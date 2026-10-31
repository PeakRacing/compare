//! CodeComparison Tauri shell.
//!
//! The Rust side owns document text (see `doc.rs`); the webview mirrors it in
//! CodeMirror and forwards edit deltas. M1 adds document handles, save/revert
//! and re-diffing after edits. Folder/VC commands arrive in later milestones.

mod doc;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use doc::{AppState, DocMeta, DocView, EditResult, TextEdit};
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
pub struct ChunkView {
    pub kind: &'static str,
    pub base_start: u32,
    pub base_end: u32,
    pub target_start: u32,
    pub target_end: u32,
}

#[derive(Debug, Serialize)]
pub struct DiffResult {
    pub chunks: Vec<ChunkView>,
    pub added: u32,
    pub removed: u32,
    pub elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct PairView {
    pub left: DocView,
    pub right: DocView,
    pub chunks: Vec<ChunkView>,
    pub added: u32,
    pub removed: u32,
    pub elapsed_ms: u64,
}

fn compute_diff(left: &str, right: &str) -> DiffResult {
    let started = Instant::now();
    let left_side = ccmp_core::DiffSide::new(left.to_owned());
    let right_side = ccmp_core::DiffSide::new(right.to_owned());
    let diff = ccmp_core::diff_pair(
        &left_side,
        &right_side,
        ccmp_core::Algorithm::Histogram,
    );
    let chunks = diff
        .changes()
        .map(|chunk| ChunkView {
            kind: match chunk.kind {
                ccmp_core::ChangeKind::Equal => "equal",
                ccmp_core::ChangeKind::Insert => "insert",
                ccmp_core::ChangeKind::Delete => "delete",
                ccmp_core::ChangeKind::Replace => "replace",
                ccmp_core::ChangeKind::Conflict => "conflict",
            },
            base_start: chunk.base.start,
            base_end: chunk.base.end,
            target_start: chunk.target.start,
            target_end: chunk.target.end,
        })
        .collect();
    DiffResult {
        chunks,
        added: diff.added,
        removed: diff.removed,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

fn register_file(state: &AppState, path: &str) -> Result<DocView, String> {
    let loaded = ccmp_io::load_file(path).map_err(|err| err.to_string())?;
    if loaded.is_binary {
        return Err(format!("{path} looks like a binary file"));
    }
    let id = state.insert(PathBuf::from(path), loaded)?;
    state.view(id)
}

/// Load two paths, register both documents and return their initial diff.
#[tauri::command]
async fn open_pair(
    state: State<'_, Arc<AppState>>,
    left: String,
    right: String,
) -> Result<PairView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let left_doc = register_file(&state, &left)?;
        let right_doc = register_file(&state, &right)?;
        let diff = compute_diff(&left_doc.text, &right_doc.text);
        Ok(PairView {
            left: left_doc,
            right: right_doc,
            chunks: diff.chunks,
            added: diff.added,
            removed: diff.removed,
            elapsed_ms: diff.elapsed_ms,
        })
    })
    .await
    .map_err(|err| format!("diff task failed: {err}"))?
}

/// Recompute the diff for two already-open documents.
#[tauri::command]
async fn diff_docs(
    state: State<'_, Arc<AppState>>,
    left_id: u64,
    right_id: u64,
) -> Result<DiffResult, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let (left, right) = state.texts_of(left_id, right_id)?;
        Ok(compute_diff(&left, &right))
    })
    .await
    .map_err(|err| format!("diff task failed: {err}"))?
}

/// Full text of a document, used to resynchronise a stale editor.
#[tauri::command]
fn doc_text(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<String, String> {
    state.text(doc_id)
}

/// Apply a batch of CodeMirror changes.
#[tauri::command]
fn apply_edits(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    base_version: u64,
    edits: Vec<TextEdit>,
) -> Result<EditResult, String> {
    state.with_doc(doc_id, |doc| doc.apply_edits(base_version, &edits))
}

#[tauri::command]
fn doc_meta(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<DocMeta, String> {
    state.with_doc(doc_id, |doc| Ok(doc.meta()))
}

#[tauri::command]
async fn save_doc(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
) -> Result<DocMeta, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || state.with_doc(doc_id, |doc| doc.save()))
        .await
        .map_err(|err| format!("save task failed: {err}"))?
}

#[tauri::command]
async fn save_doc_as(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    path: String,
) -> Result<DocMeta, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        state.with_doc(doc_id, |doc| doc.save_to(std::path::Path::new(&path)))
    })
    .await
    .map_err(|err| format!("save task failed: {err}"))?
}

#[tauri::command]
async fn revert_doc(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
) -> Result<DocView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || state.with_doc(doc_id, |doc| doc.reload()))
        .await
        .map_err(|err| format!("revert task failed: {err}"))?
}

#[tauri::command]
fn set_doc_readonly(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    readonly: bool,
) -> Result<DocMeta, String> {
    state.with_doc(doc_id, |doc| {
        doc.readonly = readonly;
        Ok(doc.meta())
    })
}

#[tauri::command]
fn close_doc(state: State<'_, Arc<AppState>>, doc_id: u64) {
    state.remove(doc_id);
}

/// Paths passed on the command line, used to open a comparison at startup.
#[tauri::command]
fn initial_paths() -> Vec<String> {
    std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect()
}

/// Desktop entry point.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            open_pair,
            diff_docs,
            doc_text,
            apply_edits,
            doc_meta,
            save_doc,
            save_doc_as,
            revert_doc,
            set_doc_readonly,
            close_doc,
            initial_paths
        ])
        .run(tauri::generate_context!())
        .expect("error while running CodeComparison");
}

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

#[derive(Debug, Serialize)]
pub struct MergeChunkView {
    pub kind: &'static str,
    pub merged_start: u32,
    pub merged_end: u32,
    pub local_start: u32,
    pub local_end: u32,
    pub remote_start: u32,
    pub remote_end: u32,
}

#[derive(Debug, Serialize)]
pub struct TripleDiff {
    pub chunks: Vec<MergeChunkView>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct TripleView {
    pub local: DocView,
    pub merged: DocView,
    pub remote: DocView,
    pub chunks: Vec<MergeChunkView>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct AutoMergeView {
    pub doc: DocView,
    pub unresolved: usize,
    pub applied: usize,
}

fn kind_name(kind: ccmp_core::ChangeKind) -> &'static str {
    match kind {
        ccmp_core::ChangeKind::Equal => "equal",
        ccmp_core::ChangeKind::Insert => "insert",
        ccmp_core::ChangeKind::Delete => "delete",
        ccmp_core::ChangeKind::Replace => "replace",
        ccmp_core::ChangeKind::Conflict => "conflict",
    }
}

fn compute_diff(left: &str, right: &str) -> DiffResult {
    let started = Instant::now();
    let left_side = ccmp_core::DiffSide::new(left.to_owned());
    let right_side = ccmp_core::DiffSide::new(right.to_owned());
    let diff = ccmp_core::diff_pair(&left_side, &right_side, ccmp_core::Algorithm::Histogram);
    let chunks = diff
        .changes()
        .map(|chunk| ChunkView {
            kind: kind_name(chunk.kind),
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

fn compute_triple(local: &str, merged: &str, remote: &str) -> TripleDiff {
    let started = Instant::now();
    let local_side = ccmp_core::DiffSide::new(local.to_owned());
    let merged_side = ccmp_core::DiffSide::new(merged.to_owned());
    let remote_side = ccmp_core::DiffSide::new(remote.to_owned());
    let local_diff =
        ccmp_core::diff_pair(&merged_side, &local_side, ccmp_core::Algorithm::Histogram);
    let remote_diff =
        ccmp_core::diff_pair(&merged_side, &remote_side, ccmp_core::Algorithm::Histogram);
    let chunks = ccmp_core::merge::combine(
        &local_diff,
        &remote_diff,
        merged_side.line_count(),
        local_side.line_count(),
        remote_side.line_count(),
    )
    .into_iter()
    .map(|chunk| MergeChunkView {
        kind: kind_name(chunk.kind),
        merged_start: chunk.merged.start,
        merged_end: chunk.merged.end,
        local_start: chunk.local.start,
        local_end: chunk.local.end,
        remote_start: chunk.remote.start,
        remote_end: chunk.remote.end,
    })
    .collect();
    TripleDiff {
        chunks,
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

/// Load three paths (LOCAL, MERGED, REMOTE) and combine both diffs.
#[tauri::command]
async fn open_triple(
    state: State<'_, Arc<AppState>>,
    local: String,
    merged: String,
    remote: String,
) -> Result<TripleView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let local_doc = register_file(&state, &local)?;
        let merged_doc = register_file(&state, &merged)?;
        let remote_doc = register_file(&state, &remote)?;
        let triple = compute_triple(&local_doc.text, &merged_doc.text, &remote_doc.text);
        Ok(TripleView {
            local: local_doc,
            merged: merged_doc,
            remote: remote_doc,
            chunks: triple.chunks,
            elapsed_ms: triple.elapsed_ms,
        })
    })
    .await
    .map_err(|err| format!("diff task failed: {err}"))?
}

/// Recompute the three-way chunk list for already-open documents.
#[tauri::command]
async fn diff_triple(
    state: State<'_, Arc<AppState>>,
    local_id: u64,
    merged_id: u64,
    remote_id: u64,
) -> Result<TripleDiff, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let (local, merged, remote) = state.texts_of3(local_id, merged_id, remote_id)?;
        Ok(compute_triple(&local, &merged, &remote))
    })
    .await
    .map_err(|err| format!("diff task failed: {err}"))?
}

/// Full text of a document, used to resynchronise a stale editor.
#[tauri::command]
fn doc_text(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<String, String> {
    state.text(doc_id)
}

/// Auto-merge LOCAL and REMOTE changes into the middle document.
#[tauri::command]
async fn auto_merge(
    state: State<'_, Arc<AppState>>,
    local_id: u64,
    merged_id: u64,
    remote_id: u64,
) -> Result<AutoMergeView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let (local, merged, remote) = state.texts_of3(local_id, merged_id, remote_id)?;
        let out = ccmp_core::merge::auto_merge(&merged, &local, &remote);
        let doc = state.with_doc(merged_id, |doc| {
            doc.replace_text(&out.text)?;
            Ok(doc.view())
        })?;
        Ok(AutoMergeView {
            doc,
            unresolved: out.unresolved,
            applied: out.applied,
        })
    })
    .await
    .map_err(|err| format!("auto-merge task failed: {err}"))?
}

/// Apply pending changes from one side into the middle document.
#[tauri::command]
async fn merge_all(
    state: State<'_, Arc<AppState>>,
    local_id: u64,
    merged_id: u64,
    remote_id: u64,
    side: String,
    resolve: bool,
) -> Result<AutoMergeView, String> {
    let side = match side.as_str() {
        "local" => ccmp_core::merge::MergeSide::Local,
        "remote" => ccmp_core::merge::MergeSide::Remote,
        other => return Err(format!("unknown merge side: {other}")),
    };
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let (local, merged, remote) = state.texts_of3(local_id, merged_id, remote_id)?;
        let out = if resolve {
            ccmp_core::merge::resolve_all(&merged, &local, &remote, side)
        } else {
            ccmp_core::merge::pull_all(&merged, &local, &remote, side)
        };
        let doc = state.with_doc(merged_id, |doc| {
            doc.replace_text(&out.text)?;
            Ok(doc.view())
        })?;
        Ok(AutoMergeView {
            doc,
            unresolved: out.unresolved,
            applied: out.applied,
        })
    })
    .await
    .map_err(|err| format!("merge task failed: {err}"))?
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
async fn save_doc(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<DocMeta, String> {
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
async fn revert_doc(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<DocView, String> {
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
            open_triple,
            diff_triple,
            auto_merge,
            merge_all,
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

//! CodeComparison Tauri shell.
//!
//! The Rust side owns document text (see `doc.rs`); the webview mirrors it in
//! CodeMirror and forwards edit deltas. M1 adds document handles, save/revert
//! and re-diffing after edits. Folder/VC commands arrive in later milestones.

mod doc;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine as _;
use ccmp_archive::extract as extract_archive;
use ccmp_fs::{FolderCounts, FolderScan, Node, ScanOptions};
use doc::{AppState, DocMeta, DocView, EditResult, TextEdit};
use serde::Serialize;
use tauri::{Emitter, State};
use tempfile::NamedTempFile;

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

/// Summary returned when a folder comparison is opened or refreshed.
#[derive(Debug, Serialize)]
pub struct FolderSummary {
    pub roots: Vec<String>,
    pub root: u32,
    pub children: Vec<Node>,
    pub counts: FolderCounts,
    pub node_count: usize,
    pub elapsed_ms: u64,
    pub total_ms: u64,
    pub readonly: bool,
}

struct FolderState {
    roots: Vec<PathBuf>,
    display_roots: Vec<PathBuf>,
    options: ScanOptions,
    scan: FolderScan,
    readonly: bool,
    _extracted: Vec<tempfile::TempDir>,
}

struct PreparedRoots {
    scan_roots: Vec<PathBuf>,
    display_roots: Vec<PathBuf>,
    extracted: Vec<tempfile::TempDir>,
    readonly: bool,
}

fn prepare_roots(paths: &[PathBuf]) -> Result<PreparedRoots, String> {
    let mut scan_roots = Vec::with_capacity(paths.len());
    let mut display_roots = Vec::with_capacity(paths.len());
    let mut extracted = Vec::new();
    let mut readonly = false;
    for path in paths {
        let raw = path.to_string_lossy().into_owned();
        if ccmp_archive::is_archive(&raw) {
            let dir = tempfile::Builder::new()
                .prefix("ccmp-archive-")
                .tempdir()
                .map_err(|err| format!("cannot create archive temp dir: {err}"))?;
            extract_archive(path, dir.path()).map_err(|err| err.to_string())?;
            scan_roots.push(dir.path().to_path_buf());
            display_roots.push(path.clone());
            extracted.push(dir);
            readonly = true;
        } else if path.is_dir() {
            scan_roots.push(path.clone());
            display_roots.push(path.clone());
        } else {
            return Err(format!("not a folder or supported archive: {raw}"));
        }
    }
    Ok(PreparedRoots {
        scan_roots,
        display_roots,
        extracted,
        readonly,
    })
}

#[derive(Default)]
struct FolderStore {
    inner: Mutex<Option<FolderState>>,
    generation: AtomicU64,
}

impl FolderStore {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Option<FolderState>>, String> {
        self.inner
            .lock()
            .map_err(|_| "folder store is poisoned".to_owned())
    }
}

fn folder_summary(
    scan: &FolderScan,
    roots: &[PathBuf],
    readonly: bool,
    started: Instant,
) -> FolderSummary {
    let children = scan
        .children(scan.root)
        .iter()
        .filter_map(|id| scan.node(*id).cloned())
        .collect();
    FolderSummary {
        roots: roots
            .iter()
            .map(|root| root.to_string_lossy().into_owned())
            .collect(),
        root: scan.root,
        children,
        counts: scan.counts.clone(),
        node_count: scan.len(),
        elapsed_ms: scan.elapsed_ms,
        total_ms: started.elapsed().as_millis() as u64,
        readonly,
    }
}

fn parse_folder_roots(paths: &[String]) -> Result<Vec<PathBuf>, String> {
    if paths.len() < 2 || paths.len() > ccmp_fs::MAX_ROOTS {
        return Err(format!(
            "expected 2 to {} folders, got {}",
            ccmp_fs::MAX_ROOTS,
            paths.len()
        ));
    }
    Ok(paths.iter().map(PathBuf::from).collect())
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

fn compute_diff(
    left: &str,
    right: &str,
    ignore_blank_lines: bool,
    text_filters: &[String],
    sync_points: &[ccmp_core::SyncPoint],
) -> DiffResult {
    let started = Instant::now();
    let left_side = ccmp_core::DiffSide::new(left.to_owned());
    let right_side = ccmp_core::DiffSide::new(right.to_owned());
    let options = ccmp_core::DiffOptions {
        ignore_blank_lines,
        text_filters: text_filters.to_vec(),
    };
    let diff = if sync_points.is_empty() {
        ccmp_core::diff_pair_with(
            &left_side,
            &right_side,
            ccmp_core::Algorithm::Histogram,
            &options,
        )
    } else {
        ccmp_core::diff_pair_sync(
            &left_side,
            &right_side,
            sync_points,
            ccmp_core::Algorithm::Histogram,
            &options,
        )
    };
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
    ignore_blank_lines: Option<bool>,
    text_filters: Option<Vec<String>>,
    sync_points: Option<Vec<ccmp_core::SyncPoint>>,
) -> Result<PairView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let left_doc = register_file(&state, &left)?;
        let right_doc = register_file(&state, &right)?;
        let diff = compute_diff(
            &left_doc.text,
            &right_doc.text,
            ignore_blank_lines.unwrap_or(false),
            text_filters.as_deref().unwrap_or(&[]),
            sync_points.as_deref().unwrap_or(&[]),
        );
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
    ignore_blank_lines: Option<bool>,
    text_filters: Option<Vec<String>>,
    sync_points: Option<Vec<ccmp_core::SyncPoint>>,
) -> Result<DiffResult, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let (left, right) = state.texts_of(left_id, right_id)?;
        Ok(compute_diff(
            &left,
            &right,
            ignore_blank_lines.unwrap_or(false),
            text_filters.as_deref().unwrap_or(&[]),
            sync_points.as_deref().unwrap_or(&[]),
        ))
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

/// Build a unified diff between two documents for the patch dialog.
#[tauri::command]
async fn format_patch(
    state: State<'_, Arc<AppState>>,
    left_id: u64,
    right_id: u64,
    left_label: String,
    right_label: String,
    reverse: bool,
    context: Option<usize>,
) -> Result<String, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let (left, right) = state.texts_of(left_id, right_id)?;
        let (from, to, from_label, to_label) = if reverse {
            (right, left, right_label, left_label)
        } else {
            (left, right, left_label, right_label)
        };
        let diff = similar::TextDiff::from_lines(&from, &to);
        Ok::<String, String>(
            diff.unified_diff()
                .context_radius(context.unwrap_or(3))
                .header(&from_label, &to_label)
                .to_string(),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Write a generated patch (or any text) to a user-chosen path.
#[tauri::command]
fn write_text_file(path: String, contents: String) -> Result<(), String> {
    std::fs::write(&path, contents.as_bytes())
        .map_err(|error| format!("cannot write {path}: {error}"))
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

/// Exchange two documents (the two sides of a comparison).
#[tauri::command]
async fn swap_docs(
    state: State<'_, Arc<AppState>>,
    left_id: u64,
    right_id: u64,
    ignore_blank_lines: Option<bool>,
    text_filters: Option<Vec<String>>,
    sync_points: Option<Vec<ccmp_core::SyncPoint>>,
) -> Result<PairView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        state.swap(left_id, right_id)?;
        let left = state.view(left_id)?;
        let right = state.view(right_id)?;
        let diff = compute_diff(
            &left.text,
            &right.text,
            ignore_blank_lines.unwrap_or(false),
            text_filters.as_deref().unwrap_or(&[]),
            sync_points.as_deref().unwrap_or(&[]),
        );
        Ok(PairView {
            left,
            right,
            chunks: diff.chunks,
            added: diff.added,
            removed: diff.removed,
            elapsed_ms: diff.elapsed_ms,
        })
    })
    .await
    .map_err(|err| format!("swap task failed: {err}"))?
}

/// Move a document's backing file to the platform trash and forget the doc.
#[tauri::command]
async fn delete_doc(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<(), String> {
    let path = state.path_of(doc_id)?;
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        ccmp_fs::trash_path(&path).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("trash task failed: {err}"))??;
    state.remove(doc_id);
    Ok(())
}

/// Open a file or reveal it in the platform file manager.
#[tauri::command]
fn open_path(path: String, reveal: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("explorer");
        if reveal {
            command.arg(format!("/select,{path}"));
        } else {
            command.arg(&path);
        }
        command
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("cannot launch explorer: {err}"))
    }
    #[cfg(target_os = "macos")]
    {
        let target = if reveal {
            std::path::Path::new(&path)
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(&path))
        } else {
            PathBuf::from(&path)
        };
        let mut command = std::process::Command::new("open");
        if reveal {
            command.arg("-R").arg(&path);
        } else {
            command.arg(target);
        }
        command
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("cannot launch open: {err}"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = if reveal {
            std::path::Path::new(&path)
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(&path))
        } else {
            PathBuf::from(&path)
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("cannot launch xdg-open: {err}"))
    }
}

/// Scan two or three folders and return the root rows.
#[tauri::command]
async fn folder_open(
    store: State<'_, FolderStore>,
    paths: Vec<String>,
    options: Option<ScanOptions>,
) -> Result<FolderSummary, String> {
    let started = Instant::now();
    let roots = parse_folder_roots(&paths)?;
    let options = options.unwrap_or_default();
    let scan_options = options.clone();
    let (prepared, scan) = tauri::async_runtime::spawn_blocking(move || {
        let prepared = prepare_roots(&roots)?;
        let scan =
            ccmp_fs::scan(&prepared.scan_roots, &scan_options).map_err(|err| err.to_string())?;
        Ok::<_, String>((prepared, scan))
    })
    .await
    .map_err(|err| format!("folder scan task failed: {err}"))??;

    let summary = folder_summary(&scan, &prepared.display_roots, prepared.readonly, started);
    *store.lock()? = Some(FolderState {
        roots: prepared.scan_roots,
        display_roots: prepared.display_roots,
        options,
        scan,
        readonly: prepared.readonly,
        _extracted: prepared.extracted,
    });
    store.generation.fetch_add(1, Ordering::Relaxed);
    Ok(summary)
}

/// Rescan the current folder comparison.
#[tauri::command]
async fn folder_refresh(store: State<'_, FolderStore>) -> Result<FolderSummary, String> {
    let started = Instant::now();
    let (roots, options) = {
        let guard = store.lock()?;
        let state = guard
            .as_ref()
            .ok_or_else(|| "no folder comparison is open".to_owned())?;
        (state.roots.clone(), state.options.clone())
    };
    let scan_roots = roots.clone();
    let scan_options = options.clone();
    let scan =
        tauri::async_runtime::spawn_blocking(move || ccmp_fs::scan(&scan_roots, &scan_options))
            .await
            .map_err(|err| format!("folder scan task failed: {err}"))?
            .map_err(|err| err.to_string())?;

    let mut guard = store.lock()?;
    let state = guard
        .as_mut()
        .ok_or_else(|| "no folder comparison is open".to_owned())?;
    state.scan = scan;
    let summary = folder_summary(&state.scan, &state.display_roots, state.readonly, started);
    store.generation.fetch_add(1, Ordering::Relaxed);
    Ok(summary)
}

/// Immediate children of a folder row, loaded lazily when it is expanded.
#[tauri::command]
fn folder_children(store: State<'_, FolderStore>, parent: u32) -> Result<Vec<Node>, String> {
    let guard = store.lock()?;
    let state = guard
        .as_ref()
        .ok_or_else(|| "no folder comparison is open".to_owned())?;
    let node = state
        .scan
        .node(parent)
        .ok_or_else(|| format!("unknown folder node {parent}"))?;
    Ok(node
        .children
        .iter()
        .filter_map(|id| state.scan.node(*id).cloned())
        .collect())
}

/// All file rows in pre-order, used by the flattened folder view.
#[tauri::command]
fn folder_flat(store: State<'_, FolderStore>) -> Result<Vec<Node>, String> {
    let guard = store.lock()?;
    let state = guard
        .as_ref()
        .ok_or_else(|| "no folder comparison is open".to_owned())?;
    Ok(state
        .scan
        .nodes
        .iter()
        .filter(|node| !node.is_dir)
        .cloned()
        .collect())
}

/// Absolute path of a row on one side, used to open a file comparison.
#[tauri::command]
fn folder_path(store: State<'_, FolderStore>, node_id: u32, side: usize) -> Result<String, String> {
    let guard = store.lock()?;
    let state = guard
        .as_ref()
        .ok_or_else(|| "no folder comparison is open".to_owned())?;
    let node = state
        .scan
        .node(node_id)
        .ok_or_else(|| format!("unknown folder node {node_id}"))?;
    let root = state
        .roots
        .get(side)
        .ok_or_else(|| format!("no folder for side {side}"))?;
    if node.entries[side].is_none() {
        return Err(format!("{} is missing on side {side}", node.path));
    }
    Ok(root.join(&node.path).to_string_lossy().into_owned())
}

/// Copy a folder row from one side to another, then rescan.
#[tauri::command]
async fn folder_copy(
    store: State<'_, FolderStore>,
    node_id: u32,
    from_side: usize,
    to_side: usize,
) -> Result<FolderSummary, String> {
    let (from, to) = {
        let guard = store.lock()?;
        let state = guard
            .as_ref()
            .ok_or_else(|| "no folder comparison is open".to_owned())?;
        if state.readonly {
            return Err("archive comparisons are read-only".to_owned());
        }
        let node = state
            .scan
            .node(node_id)
            .ok_or_else(|| format!("unknown folder node {node_id}"))?;
        let source_root = state
            .roots
            .get(from_side)
            .ok_or_else(|| format!("no folder for side {from_side}"))?;
        let target_root = state
            .roots
            .get(to_side)
            .ok_or_else(|| format!("no folder for side {to_side}"))?;
        if node.entries[from_side].is_none() {
            return Err(format!("{} is missing on side {from_side}", node.path));
        }
        (source_root.join(&node.path), target_root.join(&node.path))
    };
    tauri::async_runtime::spawn_blocking(move || ccmp_fs::copy_path(&from, &to))
        .await
        .map_err(|err| format!("folder copy task failed: {err}"))?
        .map_err(|err| err.to_string())?;
    folder_refresh(store).await
}

/// Move a folder row to the platform trash, then rescan.
#[tauri::command]
async fn folder_delete(
    store: State<'_, FolderStore>,
    node_id: u32,
    side: usize,
) -> Result<FolderSummary, String> {
    let path = {
        let guard = store.lock()?;
        let state = guard
            .as_ref()
            .ok_or_else(|| "no folder comparison is open".to_owned())?;
        if state.readonly {
            return Err("archive comparisons are read-only".to_owned());
        }
        let node = state
            .scan
            .node(node_id)
            .ok_or_else(|| format!("unknown folder node {node_id}"))?;
        let root = state
            .roots
            .get(side)
            .ok_or_else(|| format!("no folder for side {side}"))?;
        if node.entries[side].is_none() {
            return Err(format!("{} is missing on side {side}", node.path));
        }
        root.join(&node.path)
    };
    tauri::async_runtime::spawn_blocking(move || ccmp_fs::trash_path(&path))
        .await
        .map_err(|err| format!("folder delete task failed: {err}"))?
        .map_err(|err| err.to_string())?;
    folder_refresh(store).await
}

/// Read repository status for a path.
#[tauri::command]
async fn vc_status(path: String) -> Result<ccmp_vc::VcStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ccmp_vc::status(std::path::Path::new(&path)).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("status task failed: {err}"))?
}

/// Run a staging/discarding action against repository-relative paths.
#[tauri::command]
async fn vc_action(root: String, action: String, paths: Vec<String>) -> Result<(), String> {
    let action = match action.as_str() {
        "add" => ccmp_vc::VcAction::Add,
        "unstage" => ccmp_vc::VcAction::Unstage,
        "discard" => ccmp_vc::VcAction::Discard,
        "remove" => ccmp_vc::VcAction::Remove,
        other => return Err(format!("unknown VC action {other}")),
    };
    tauri::async_runtime::spawn_blocking(move || {
        ccmp_vc::action(std::path::Path::new(&root), action, &paths).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("vc action task failed: {err}"))?
}

/// Commit staged changes.
#[tauri::command]
async fn vc_commit(root: String, message: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        ccmp_vc::commit(std::path::Path::new(&root), &message).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("commit task failed: {err}"))?
}

/// Run an update or push for the repository at `root`.
#[tauri::command]
async fn vc_command(root: String, command: String) -> Result<ccmp_vc::VcCommandResult, String> {
    let command = match command.as_str() {
        "update" => ccmp_vc::VcCommand::Update,
        "push" => ccmp_vc::VcCommand::Push,
        other => return Err(format!("unknown VC command {other}")),
    };
    tauri::async_runtime::spawn_blocking(move || {
        ccmp_vc::command(std::path::Path::new(&root), command).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("command task failed: {err}"))?
}

/// Result of opening a working-tree file against the repository.
#[derive(Debug, Serialize)]
pub struct VcCompare {
    /// `pair` or `triple`.
    pub kind: &'static str,
    /// Two-pane comparison, for non-conflicted files.
    pub pair: Option<PairView>,
    /// Three-pane comparison, for conflicted files.
    pub triple: Option<TripleView>,
}

fn register_temp(state: &AppState, bytes: &[u8]) -> Result<DocView, String> {
    let mut file = NamedTempFile::new().map_err(|err| err.to_string())?;
    file.write_all(bytes).map_err(|err| err.to_string())?;
    file.flush().map_err(|err| err.to_string())?;
    register_file(state, file.path().to_string_lossy().as_ref())
}

/// Register a generated document that must never be written back.
fn register_temp_readonly(state: &AppState, bytes: &[u8]) -> Result<DocView, String> {
    let created = register_temp(state, bytes)?;
    state.with_doc(created.meta.doc_id, |doc| {
        doc.readonly = true;
        Ok(())
    })?;
    state.view(created.meta.doc_id)
}

/// Open a file against its repository version (or both conflict stages).
#[tauri::command]
async fn vc_compare(
    state: State<'_, Arc<AppState>>,
    root: String,
    path: String,
    conflicted: bool,
    untracked: bool,
) -> Result<VcCompare, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let root_path = PathBuf::from(&root);
        let working_path = root_path.join(&path);
        let working = if working_path.exists() {
            register_file(&state, working_path.to_string_lossy().as_ref())?
        } else {
            register_temp_readonly(&state, b"")?
        };
        if conflicted {
            let (ours, theirs) =
                ccmp_vc::conflict_stages(&root_path, &path).map_err(|err| err.to_string())?;
            let ours_doc = register_temp_readonly(&state, &ours)?;
            let theirs_doc = register_temp_readonly(&state, &theirs)?;
            let triple = compute_triple(&ours_doc.text, &working.text, &theirs_doc.text);
            Ok(VcCompare {
                kind: "triple",
                pair: None,
                triple: Some(TripleView {
                    local: ours_doc,
                    merged: working,
                    remote: theirs_doc,
                    chunks: triple.chunks,
                    elapsed_ms: triple.elapsed_ms,
                }),
            })
        } else {
            let bytes = if untracked {
                Vec::new()
            } else {
                ccmp_vc::show_head(&root_path, &path)
                    .map(|(bytes, _)| bytes)
                    .map_err(|err| err.to_string())?
            };
            let repo = register_temp_readonly(&state, &bytes)?;
            let diff = compute_diff(&repo.text, &working.text, false, &[], &[]);
            Ok(VcCompare {
                kind: "pair",
                pair: Some(PairView {
                    left: repo,
                    right: working,
                    chunks: diff.chunks,
                    added: diff.added,
                    removed: diff.removed,
                    elapsed_ms: diff.elapsed_ms,
                }),
                triple: None,
            })
        }
    })
    .await
    .map_err(|err| format!("vc compare task failed: {err}"))?
}

/// One comparison requested on the command line.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchComparison {
    /// Paths to compare (one to three).
    pub paths: Vec<String>,
    /// Optional `-L` labels, positionally matching `paths`.
    pub labels: Vec<String>,
    /// Merge output path from `-o`/`--output`.
    pub output: Option<String>,
    /// Apply the auto-merge heuristic after opening.
    pub auto_merge: bool,
    /// Open every differing file automatically (`-a`).
    pub auto_compare: bool,
}

/// Parsed desktop launch request.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSpec {
    /// Comparisons requested with positional arguments or `--diff`.
    pub comparisons: Vec<LaunchComparison>,
    /// `@blank` opens an empty comparison tab.
    pub blank: bool,
    /// `--comparison-file` target (not interpreted yet).
    pub comparison_file: Option<String>,
}

fn flush_comparison(spec: &mut LaunchSpec, current: &mut LaunchComparison) {
    if current.paths.is_empty() && current.output.is_none() && !current.auto_merge {
        return;
    }
    spec.comparisons.push(std::mem::take(current));
}

/// A comparison loaded from a Meld `.meldcmp` file.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedComparison {
    /// Comparison type as stored by Meld (`File`, `Folder`, `Version control`, `Merge`).
    pub kind: String,
    /// Resolved local paths listed in creation order.
    pub paths: Vec<String>,
}

fn decode_percent(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = &value[index + 1..index + 3];
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_uri_to_path(uri: &str) -> Result<std::path::PathBuf, String> {
    let rest = uri
        .trim()
        .strip_prefix("file://")
        .ok_or_else(|| format!("unsupported comparison URI: {uri}"))?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = decode_percent(rest);
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        let path = if bytes.len() >= 3 && bytes[0] == b'/' && bytes[2] == b':' {
            decoded[1..].to_owned()
        } else {
            decoded
        };
        Ok(std::path::PathBuf::from(path))
    }
    #[cfg(not(windows))]
    {
        Ok(std::path::PathBuf::from(decoded))
    }
}

fn parse_saved_comparison(text: &str) -> Result<SavedComparison, String> {
    let mut section = false;
    let mut kind = None;
    let mut uris = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            section = line.eq_ignore_ascii_case("[Comparison]");
            continue;
        }
        if !section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "type" => kind = Some(value.trim().to_owned()),
            "uris" => uris = Some(value.trim().to_owned()),
            _ => {}
        }
    }
    let kind = kind.ok_or("comparison file has no Comparison/type")?;
    let uris = uris.ok_or("comparison file has no Comparison/uris")?;
    let paths = uris
        .split(';')
        .map(str::trim)
        .filter(|uri| !uri.is_empty())
        .map(file_uri_to_path)
        .collect::<Result<Vec<_>, _>>()?;
    if paths.is_empty() {
        return Err("comparison file lists no paths".to_owned());
    }
    Ok(SavedComparison {
        kind,
        paths: paths
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    })
}

fn path_to_file_uri(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let absolute = if normalized.starts_with('/') {
        normalized
    } else {
        format!("/{normalized}")
    };
    let mut encoded = String::new();
    for character in absolute.chars() {
        if character.is_ascii_alphanumeric()
            || matches!(character, '-' | '_' | '.' | '~' | '/' | ':')
        {
            encoded.push(character);
        } else {
            let mut buffer = [0u8; 4];
            for byte in character.encode_utf8(&mut buffer).as_bytes() {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    format!("file://{encoded}")
}

#[tauri::command]
fn write_comparison_file(path: String, kind: String, paths: Vec<String>) -> Result<(), String> {
    if paths.is_empty() {
        return Err("a comparison needs at least one path".to_owned());
    }
    let uris = paths
        .iter()
        .map(|path| path_to_file_uri(path))
        .collect::<Vec<_>>()
        .join(";");
    let text = format!("[Comparison]\ntype = {kind}\nuris = {uris}\n");
    std::fs::write(&path, text).map_err(|err| format!("cannot write {path}: {err}"))
}

#[tauri::command]
fn read_comparison_file(path: String) -> Result<SavedComparison, String> {
    let text =
        std::fs::read_to_string(&path).map_err(|err| format!("cannot read {path}: {err}"))?;
    parse_saved_comparison(&text)
}

/// Parse Meld-compatible launch arguments, skipping the flags `tauri dev`
/// appends through cargo (`--no-default-features --color always --`).
pub fn build_launch_spec<I>(args: I) -> LaunchSpec
where
    I: IntoIterator<Item = String>,
{
    let mut spec = LaunchSpec::default();
    let mut current = LaunchComparison::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--color" => {
                // `--color VALUE`; the value is never a comparison path.
                iter.next();
            }
            "--no-default-features" | "always" | "--" => {}
            "-L" | "--label" => {
                if let Some(label) = iter.next() {
                    current.labels.push(label);
                }
            }
            "-o" | "--output" => current.output = iter.next(),
            "-a" | "--auto-compare" => current.auto_compare = true,
            "--auto-merge" => current.auto_merge = true,
            "-n" | "--newtab" | "-u" | "--unified" => {}
            "--comparison-file" => spec.comparison_file = iter.next(),
            "--diff" => flush_comparison(&mut spec, &mut current),
            "@blank" => spec.blank = true,
            _ if arg.starts_with('-') => {}
            _ => {
                if current.paths.len() < 3 {
                    current.paths.push(arg);
                }
            }
        }
    }
    flush_comparison(&mut spec, &mut current);
    spec
}

/// Command line request used to open the initial comparison(s).
#[tauri::command]
fn launch_spec() -> LaunchSpec {
    build_launch_spec(std::env::args().skip(1))
}

/// Whether each dropped path is a directory (missing paths report `false`).
#[tauri::command]
fn paths_are_dirs(paths: Vec<String>) -> Vec<bool> {
    paths
        .iter()
        .map(|path| {
            std::fs::metadata(path)
                .map(|meta| meta.is_dir())
                .unwrap_or(false)
        })
        .collect()
}

/// Semantic kind of a path chosen in the home composer.
#[derive(Serialize)]
pub struct PathKind {
    /// Absolute path as given by the caller.
    pub path: String,
    /// One of `file`, `folder`, `image`, `archive`, `comparison` or `missing`.
    pub kind: &'static str,
}

fn classify_path(path: &str, exists: bool, is_dir: bool) -> &'static str {
    if !exists {
        return "missing";
    }
    if is_dir {
        return "folder";
    }
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".meldcmp") {
        "comparison"
    } else if ccmp_archive::is_archive(path) {
        "archive"
    } else if is_image_path(path) {
        "image"
    } else {
        "file"
    }
}

/// Classify paths for the three-slot home composer.
#[tauri::command]
fn path_kinds(paths: Vec<String>) -> Vec<PathKind> {
    paths
        .into_iter()
        .map(|path| {
            let metadata = std::fs::metadata(&path);
            let exists = metadata.is_ok();
            let is_dir = metadata.map(|meta| meta.is_dir()).unwrap_or(false);
            let kind = classify_path(&path, exists, is_dir);
            PathKind { path, kind }
        })
        .collect()
}

/// Desktop entry point.
/// One side of an image comparison.
#[derive(Serialize)]
pub struct ImageInfo {
    /// Absolute path.
    pub path: String,
    /// File name.
    pub name: String,
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// Byte size on disk.
    pub size: u64,
    /// MIME type of the embedded data.
    pub mime: String,
    /// `data:` URL with the image bytes.
    pub data_url: String,
}

/// Result of opening two images.
#[derive(Serialize)]
pub struct ImagePair {
    /// Left image.
    pub left: ImageInfo,
    /// Right image.
    pub right: ImageInfo,
    /// Time spent loading both images.
    pub elapsed_ms: u64,
}

/// Pixel-level difference between two images.
#[derive(Serialize)]
pub struct ImageDiff {
    /// Pixel width (left image).
    pub width: u32,
    /// Pixel height (left image).
    pub height: u32,
    /// Number of pixels that differ beyond the tolerance.
    pub different: u64,
    /// Total number of pixels compared.
    pub total: u64,
    /// `different / total`, 0 when the dimensions do not match.
    pub ratio: f64,
    /// `data:` URL of a PNG visualising the difference.
    pub data_url: Option<String>,
    /// Explanatory note, for example when the dimensions differ.
    pub message: Option<String>,
}

/// Compare two images pixel by pixel and return a visual difference map.
#[tauri::command]
async fn image_diff(left: String, right: String) -> Result<ImageDiff, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let left_image = image::open(&left)
            .map_err(|err| format!("cannot decode {left}: {err}"))?
            .to_rgba8();
        let right_image = image::open(&right)
            .map_err(|err| format!("cannot decode {right}: {err}"))?
            .to_rgba8();
        let (width, height) = left_image.dimensions();
        let total = u64::from(width) * u64::from(height);
        if left_image.dimensions() != right_image.dimensions() {
            let (right_width, right_height) = right_image.dimensions();
            return Ok(ImageDiff {
                width,
                height,
                different: 0,
                total,
                ratio: 0.0,
                data_url: None,
                message: Some(format!(
                    "dimensions differ: {width} × {height} vs {right_width} × {right_height}"
                )),
            });
        }
        if total > 80_000_000 {
            return Err("image is too large to diff (80 megapixel limit)".to_owned());
        }
        let mut output = image::RgbaImage::new(width, height);
        let mut different = 0u64;
        for y in 0..height {
            for x in 0..width {
                let a = left_image.get_pixel(x, y);
                let b = right_image.get_pixel(x, y);
                let delta = (0..3)
                    .map(|channel| (i32::from(a[channel]) - i32::from(b[channel])).unsigned_abs())
                    .max()
                    .unwrap_or(0);
                if delta > 8 {
                    different += 1;
                    output.put_pixel(x, y, image::Rgba([239, 68, 68, 255]));
                } else {
                    let grey = (a[0] / 4).max(12);
                    output.put_pixel(x, y, image::Rgba([grey, grey, grey, 255]));
                }
            }
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(output)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|err| format!("cannot encode the difference image: {err}"))?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
        Ok(ImageDiff {
            width,
            height,
            different,
            total,
            ratio: different as f64 / total as f64,
            data_url: Some(format!("data:image/png;base64,{encoded}")),
            message: None,
        })
    })
    .await
    .map_err(|err| format!("image diff failed: {err}"))?
}

/// True when a path has a raster-image extension.
pub fn is_image_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".tif", ".tiff", ".ico",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn load_image_info(path: &str) -> Result<ImageInfo, String> {
    let bytes = std::fs::read(path).map_err(|err| format!("cannot read {path}: {err}"))?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err(format!("{path} is larger than the 64 MiB image limit"));
    }
    let lower = path.to_ascii_lowercase();
    let (mime, convert) = if lower.ends_with(".png") {
        ("image/png", false)
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        ("image/jpeg", false)
    } else if lower.ends_with(".gif") {
        ("image/gif", false)
    } else if lower.ends_with(".webp") {
        ("image/webp", false)
    } else if lower.ends_with(".bmp") {
        ("image/bmp", true)
    } else if lower.ends_with(".tif") || lower.ends_with(".tiff") {
        ("image/tiff", true)
    } else if lower.ends_with(".ico") {
        ("image/x-icon", true)
    } else {
        return Err(format!("{path} is not a supported image"));
    };
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|err| format!("cannot inspect {path}: {err}"))?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|err| format!("cannot decode {path}: {err}"))?;
    let (data, mime) = if convert {
        let decoded = image::load_from_memory(&bytes)
            .map_err(|err| format!("cannot decode {path}: {err}"))?;
        let mut encoded = std::io::Cursor::new(Vec::new());
        decoded
            .write_to(&mut encoded, image::ImageFormat::Png)
            .map_err(|err| format!("cannot re-encode {path}: {err}"))?;
        (encoded.into_inner(), "image/png".to_owned())
    } else {
        (bytes, mime.to_owned())
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(&data);
    Ok(ImageInfo {
        path: path.to_owned(),
        name: PathBuf::from(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_owned()),
        width,
        height,
        size: data.len() as u64,
        mime: mime.clone(),
        data_url: format!("data:{mime};base64,{encoded}"),
    })
}

/// Open two images side by side.
#[tauri::command]
async fn open_images(left: String, right: String) -> Result<ImagePair, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let left_info = load_image_info(&left)?;
        let right_info = load_image_info(&right)?;
        Ok(ImagePair {
            left: left_info,
            right: right_info,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    })
    .await
    .map_err(|err| format!("image task failed: {err}"))?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .manage(FolderStore::default())
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let spec = build_launch_spec(argv.into_iter().skip(1));
            let _ = app.emit("launch-spec", spec);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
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
            format_patch,
            write_text_file,
            swap_docs,
            delete_doc,
            open_path,
            folder_open,
            folder_refresh,
            folder_children,
            folder_flat,
            folder_path,
            folder_copy,
            folder_delete,
            vc_status,
            vc_action,
            vc_commit,
            vc_command,
            vc_compare,
            open_images,
            image_diff,
            launch_spec,
            read_comparison_file,
            write_comparison_file,
            paths_are_dirs,
            path_kinds
        ])
        .run(tauri::generate_context!())
        .expect("error while running CodeComparison");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> LaunchSpec {
        build_launch_spec(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn parses_pair_with_labels_and_output() {
        let spec = parse(&[
            "-L",
            "Left",
            "a.txt",
            "-L",
            "Right",
            "b.txt",
            "-o",
            "out.txt",
            "--auto-merge",
        ]);
        assert_eq!(spec.comparisons.len(), 1);
        let group = &spec.comparisons[0];
        assert_eq!(group.paths, ["a.txt", "b.txt"]);
        assert_eq!(group.labels, ["Left", "Right"]);
        assert_eq!(group.output.as_deref(), Some("out.txt"));
        assert!(group.auto_merge);
    }

    #[test]
    fn splits_diff_groups() {
        let spec = parse(&["--diff", "a", "b", "--diff", "c", "d", "e"]);
        assert_eq!(spec.comparisons.len(), 2);
        assert_eq!(spec.comparisons[0].paths, ["a", "b"]);
        assert_eq!(spec.comparisons[1].paths, ["c", "d", "e"]);
    }

    #[test]
    fn skips_cargo_artifacts() {
        let spec = parse(&["a", "b", "--no-default-features", "--color", "always", "--"]);
        assert_eq!(spec.comparisons.len(), 1);
        assert_eq!(spec.comparisons[0].paths, ["a", "b"]);
    }

    #[test]
    fn blank_and_comparison_file() {
        let spec = parse(&["@blank", "--comparison-file", "one.meldcmp"]);
        assert!(spec.blank);
        assert_eq!(spec.comparison_file.as_deref(), Some("one.meldcmp"));
        assert!(spec.comparisons.is_empty());
    }

    #[test]
    fn parses_meld_comparison_file() {
        let text =
            "[Comparison]\ntype = File\nuris = file:///C:/work/a%20b.txt;file:///C:/work/c.txt\n";
        let saved = parse_saved_comparison(text).expect("parse");
        assert_eq!(saved.kind, "File");
        #[cfg(windows)]
        assert_eq!(saved.paths, vec!["C:/work/a b.txt", "C:/work/c.txt"]);
        #[cfg(not(windows))]
        assert_eq!(saved.paths, vec!["/C:/work/a b.txt", "/C:/work/c.txt"]);
    }

    #[test]
    fn writes_comparison_uris_that_parse_back() {
        let uri = path_to_file_uri("C:\\work\\a b.txt");
        assert_eq!(uri, "file:///C:/work/a%20b.txt");
        let text = format!("[Comparison]\ntype = File\nuris = {uri};file:///C:/work/c.txt\n");
        let saved = parse_saved_comparison(&text).expect("parse");
        #[cfg(windows)]
        assert_eq!(saved.paths, vec!["C:/work/a b.txt", "C:/work/c.txt"]);
        #[cfg(not(windows))]
        assert_eq!(saved.paths, vec!["/C:/work/a b.txt", "/C:/work/c.txt"]);
    }

    #[test]
    fn rejects_comparison_without_uris() {
        let text = "[Comparison]\ntype = Folder\n";
        assert!(parse_saved_comparison(text).is_err());
        assert!(parse_saved_comparison("[Other]\ntype = File\nuris = file:///C:/a").is_err());
    }

    #[test]
    fn classifies_home_composer_paths() {
        assert_eq!(classify_path("C:\\work", false, false), "missing");
        assert_eq!(classify_path("C:\\work\\proj", true, true), "folder");
        assert_eq!(classify_path("C:\\work\\a.TXT", true, false), "file");
        assert_eq!(classify_path("C:\\work\\a.PNG", true, false), "image");
        assert_eq!(classify_path("C:\\work\\a.tar.gz", true, false), "archive");
        assert_eq!(
            classify_path("C:\\work\\a.MELDCMP", true, false),
            "comparison"
        );
        // A directory keeps priority over a misleading extension.
        assert_eq!(classify_path("C:\\work\\a.png", true, true), "folder");
    }
}

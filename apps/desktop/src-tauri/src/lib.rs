//! CodeComparison Tauri shell.
//!
//! The shared document service owns text; CodeMirror mirrors it and sends
//! UTF-16 edit deltas through the existing IPC commands.

mod binary;
mod folder;
mod image_session;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use base64::Engine as _;
use binary::*;
use ccmp_service::{
    AppState, AutoMergeView, DocMeta, DocView, DocumentVersion, EditResult, EndingCopyInput,
    EndingEditReceipt, FolderRevision, InputAccess, LoadTextOptions, MergeOperation, MergeSide,
    PairOptions, SaveError, TextEdit, TextEditEndings, apply_merge, compare_pair, compare_text,
    compare_triple,
};
pub use ccmp_service::{ChunkView, DiffResult, MergeChunkView, PairView, TripleDiff, TripleView};
use ccmp_service::{
    raster::{self, RasterSource},
    repository::{RepositoryDocs, RepositoryFile, register_comparison},
};
use folder::*;
use image_session::{ImageSessions, ImageSnapshot};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};

fn compute_diff(
    left: &str,
    right: &str,
    ignore_blank_lines: bool,
    text_filters: &[String],
    sync_points: &[ccmp_core::SyncPoint],
) -> DiffResult {
    compare_text(
        left,
        right,
        PairOptions {
            ignore_blank_lines,
            text_filters,
            sync_points,
            compare_eol: false,
        },
    )
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TextFormat {
    protected: bool,
    folder_session_id: Option<u64>,
    folder_scan_revision: Option<u64>,
    source_doc_ids: Option<Vec<Option<u64>>>,
    binary_session_id: Option<u64>,
    encodings: Vec<Option<String>>,
    force_text: bool,
    compare_eol: bool,
}

impl TextFormat {
    fn load_options<'a>(&'a self, access: &'a [InputAccess]) -> LoadTextOptions<'a> {
        LoadTextOptions {
            encodings: &self.encodings,
            access,
            force_text: self.force_text,
            protected: self.protected,
        }
    }
}

fn folder_revision(
    session_id: Option<u64>,
    scan_revision: Option<u64>,
) -> Result<Option<FolderRevision>, String> {
    scan_revision
        .map(|scan_revision| {
            let session_id = session_id.ok_or("folder scan revision requires a session")?;
            Ok(FolderRevision {
                session_id,
                scan_revision,
            })
        })
        .transpose()
}

fn input_access<const N: usize>(
    state: &AppState,
    folders: &FolderStore,
    paths: [&Path; N],
    ids: Option<&[Option<u64>]>,
    folder_session: Option<u64>,
    scan_revision: Option<u64>,
    protected: bool,
) -> Result<[InputAccess; N], String> {
    if ids.is_some_and(|ids| ids.len() != N) {
        return Err("source document count does not match the comparison".into());
    }
    let mut scoped = match folder_revision(folder_session, scan_revision)? {
        Some(at) => {
            let unbound = paths
                .into_iter()
                .enumerate()
                .filter_map(|(i, path)| ids.and_then(|ids| ids[i]).is_none().then_some(path));
            Some(folders.inputs_at(at, unbound)?.into_iter())
        }
        None => None,
    };
    let folder_readonly =
        scoped.is_none() && ids.is_none() && folders.inputs_readonly(folder_session)?;
    let mut access = std::array::from_fn(|_| InputAccess::default());
    for (i, path) in paths.into_iter().enumerate() {
        let Some(id) = ids.and_then(|ids| ids[i]) else {
            access[i] = match &mut scoped {
                Some(inputs) => inputs.next().ok_or("folder input count changed")?,
                None => InputAccess {
                    protected: folder_readonly,
                    lease: folders.lease_for_file(path)?,
                    ..Default::default()
                },
            };
            access[i].protected |= protected;
            continue;
        };
        access[i] = state.with_doc(id, |doc| {
            if doc.origin.is_none() || doc.path != path {
                return Err("source document has changed since the comparison was opened".into());
            }
            let mut access = InputAccess::from_document(doc);
            access.protected |= protected;
            Ok(access)
        })?;
    }
    Ok(access)
}

/// Load two paths, register both documents and return their initial diff.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri state and existing IPC fields.
async fn open_pair(
    state: State<'_, Arc<AppState>>,
    folders: State<'_, Arc<FolderStore>>,
    binaries: State<'_, BinaryStore>,
    left: String,
    right: String,
    ignore_blank_lines: Option<bool>,
    text_filters: Option<Vec<String>>,
    sync_points: Option<Vec<ccmp_core::SyncPoint>>,
    format: Option<TextFormat>,
) -> Result<PairView, String> {
    let state = Arc::clone(&state);
    let format = format.unwrap_or_default();
    let paths = [Path::new(&left), Path::new(&right)];
    let binary_access = format
        .binary_session_id
        .map(|id| binaries.access_for(id, paths))
        .transpose()?;
    let folders = Arc::clone(&folders);
    tauri::async_runtime::spawn_blocking(move || {
        let paths = [Path::new(&left), Path::new(&right)];
        let access = match binary_access {
            Some(access) => access,
            None => input_access(
                &state,
                &folders,
                paths,
                format.source_doc_ids.as_deref(),
                format.folder_session_id,
                format.folder_scan_revision,
                format.protected,
            )?,
        };
        ccmp_service::open_pair(
            &state,
            paths,
            format.load_options(&access),
            PairOptions {
                ignore_blank_lines: ignore_blank_lines.unwrap_or(false),
                text_filters: text_filters.as_deref().unwrap_or(&[]),
                sync_points: sync_points.as_deref().unwrap_or(&[]),
                compare_eol: format.compare_eol,
            },
            None,
        )
    })
    .await
    .map_err(|err| format!("diff task failed: {err}"))?
}

/// Recompute the diff for two already-open documents.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn diff_docs(
    state: State<'_, Arc<AppState>>,
    left_id: u64,
    right_id: u64,
    ignore_blank_lines: Option<bool>,
    text_filters: Option<Vec<String>>,
    sync_points: Option<Vec<ccmp_core::SyncPoint>>,
    versions: Option<[u64; 2]>,
    compare_eol: Option<bool>,
) -> Result<DiffResult, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        compare_pair(
            &state,
            [left_id, right_id],
            versions,
            PairOptions {
                ignore_blank_lines: ignore_blank_lines.unwrap_or(false),
                text_filters: text_filters.as_deref().unwrap_or(&[]),
                sync_points: sync_points.as_deref().unwrap_or(&[]),
                compare_eol: compare_eol.unwrap_or(false),
            },
        )
    })
    .await
    .map_err(|err| format!("diff task failed: {err}"))?
}

/// Load three paths (LOCAL, MERGED, REMOTE) and combine both diffs.
#[tauri::command]
async fn open_triple(
    state: State<'_, Arc<AppState>>,
    folders: State<'_, Arc<FolderStore>>,
    local: String,
    merged: String,
    remote: String,
    format: Option<TextFormat>,
) -> Result<TripleView, String> {
    let state = Arc::clone(&state);
    let format = format.unwrap_or_default();
    let folders = Arc::clone(&folders);
    tauri::async_runtime::spawn_blocking(move || {
        let access = input_access(
            &state,
            &folders,
            [Path::new(&local), Path::new(&merged), Path::new(&remote)],
            format.source_doc_ids.as_deref(),
            format.folder_session_id,
            format.folder_scan_revision,
            format.protected,
        )?;
        ccmp_service::open_triple(
            &state,
            [Path::new(&local), Path::new(&merged), Path::new(&remote)],
            format.load_options(&access),
            format.compare_eol,
            None,
        )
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
    versions: Option<[u64; 3]>,
    compare_eol: Option<bool>,
) -> Result<TripleDiff, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        compare_triple(
            &state,
            [local_id, merged_id, remote_id],
            versions,
            compare_eol.unwrap_or(false),
        )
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
        ccmp_service::text_tools::unified_patch(
            &state,
            [left_id, right_id],
            None,
            [&left_label, &right_label],
            reverse,
            context.unwrap_or(3),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Write a generated patch (or any text) to a user-chosen path.
#[tauri::command]
async fn write_text_file(
    state: State<'_, Arc<AppState>>,
    path: String,
    contents: String,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        state.write_export(Path::new(&path), contents.as_bytes())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Auto-merge LOCAL and REMOTE changes into the middle document.
#[tauri::command]
async fn auto_merge(
    state: State<'_, Arc<AppState>>,
    local_id: u64,
    merged_id: u64,
    remote_id: u64,
    versions: Option<[u64; 3]>,
    compare_eol: Option<bool>,
) -> Result<AutoMergeView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        apply_merge(
            &state,
            [local_id, merged_id, remote_id],
            versions,
            MergeOperation::Auto,
            compare_eol.unwrap_or(false),
        )
    })
    .await
    .map_err(|err| format!("auto-merge task failed: {err}"))?
}

/// Apply pending changes from one side into the middle document.
#[tauri::command]
#[allow(
    clippy::too_many_arguments,
    reason = "Keep the named Tauri command arguments compatible with existing clients"
)]
async fn merge_all(
    state: State<'_, Arc<AppState>>,
    local_id: u64,
    merged_id: u64,
    remote_id: u64,
    side: String,
    resolve: bool,
    versions: Option<[u64; 3]>,
    compare_eol: Option<bool>,
) -> Result<AutoMergeView, String> {
    let side = match side.as_str() {
        "local" => MergeSide::Local,
        "remote" => MergeSide::Remote,
        other => return Err(format!("unknown merge side: {other}")),
    };
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let operation = if resolve {
            MergeOperation::Resolve(side)
        } else {
            MergeOperation::Pull(side)
        };
        apply_merge(
            &state,
            [local_id, merged_id, remote_id],
            versions,
            operation,
            compare_eol.unwrap_or(false),
        )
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
    ending_history: Option<TextEditEndings>,
) -> Result<EditResult, String> {
    state.with_doc(doc_id, |doc| {
        doc.apply_text_edits(base_version, &edits, ending_history)
    })
}

#[tauri::command]
async fn prepare_ending_copy(
    state: State<'_, Arc<AppState>>,
    source: EndingCopyInput,
    target: EndingCopyInput,
) -> Result<Option<EndingEditReceipt>, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || state.prepare_ending_copy(source, target))
        .await
        .map_err(|err| format!("line ending copy task failed: {err}"))?
}

#[tauri::command]
fn doc_meta(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<DocMeta, String> {
    state.with_doc(doc_id, |doc| Ok(doc.meta()))
}

#[tauri::command]
fn recover_editor(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    text: String,
) -> Result<DocMeta, String> {
    if text.len() as u64 > ccmp_io::DEFAULT_MAX_BYTES {
        return Err("editor buffer exceeds the document limit".into());
    }
    state.with_doc(doc_id, |doc| {
        doc.replace_text(&text)?;
        Ok(doc.meta())
    })
}

#[tauri::command]
fn set_doc_endings(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    version: u64,
    eol: String,
) -> Result<DocMeta, String> {
    let eol = ccmp_io::Eol::from_label(&eol).ok_or("unknown line ending style")?;
    state.with_doc(doc_id, |doc| doc.set_endings(eol, version))
}

#[tauri::command]
async fn save_doc(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<DocMeta, SaveError> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || state.save(doc_id, None, false))
        .await
        .map_err(SaveError::io)?
}

#[tauri::command]
async fn save_doc_as(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    path: String,
    utf8: Option<bool>,
    version: Option<u64>,
) -> Result<DocMeta, SaveError> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        state.save_version(
            doc_id,
            version,
            Some(PathBuf::from(path)),
            utf8.unwrap_or(false),
        )
    })
    .await
    .map_err(SaveError::io)?
}

#[tauri::command]
async fn save_editor_copy(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    path: String,
    text: String,
) -> Result<DocMeta, SaveError> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        state.save_recovered_copy(doc_id, PathBuf::from(path), &text)
    })
    .await
    .map_err(SaveError::io)?
}

#[tauri::command]
async fn revert_doc(state: State<'_, Arc<AppState>>, doc_id: u64) -> Result<DocView, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || state.reload(doc_id))
        .await
        .map_err(|err| format!("revert task failed: {err}"))?
}

#[tauri::command]
fn set_doc_readonly(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    readonly: bool,
) -> Result<DocMeta, String> {
    state.set_readonly(doc_id, readonly)
}

#[tauri::command]
fn close_doc(state: State<'_, Arc<AppState>>, doc_id: u64) {
    let detached = state.detach_document(doc_id);
    drop(tauri::async_runtime::spawn_blocking(move || drop(detached)));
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
        let left = state.view(right_id)?;
        let right = state.view(left_id)?;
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

/// Capture the backing file identity before asking the user to confirm.
#[tauri::command]
async fn preview_doc_trash(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    expected_version: u64,
    expected_path: String,
) -> Result<u64, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        state.preview_trash(
            DocumentVersion {
                id: doc_id,
                version: expected_version,
            },
            Path::new(&expected_path),
        )
    })
    .await
    .map_err(|err| format!("trash preview task failed: {err}"))?
}

/// Move the confirmed backing file to the trash and retain the editor buffer.
#[tauri::command]
async fn delete_doc(
    state: State<'_, Arc<AppState>>,
    doc_id: u64,
    expected_version: u64,
    expected_path: String,
    confirmation_id: u64,
) -> Result<DocMeta, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        state.trash_version(
            DocumentVersion {
                id: doc_id,
                version: expected_version,
            },
            Path::new(&expected_path),
            confirmation_id,
        )
    })
    .await
    .map_err(|err| format!("trash task failed: {err}"))?
}

/// Open a file or reveal it in the platform file manager.
#[tauri::command]
fn open_path(path: String, reveal: bool) -> Result<(), String> {
    ccmp_service::system::open_path(Path::new(&path), reveal)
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

/// Run a version-control action against repository-relative paths.
#[tauri::command]
async fn vc_action(
    root: String,
    action: String,
    paths: Vec<String>,
    rename_from: Option<String>,
) -> Result<(), String> {
    let action = match action.as_str() {
        "add" => ccmp_vc::VcAction::Add,
        "unstage" => ccmp_vc::VcAction::Unstage,
        "discard" => ccmp_vc::VcAction::Discard,
        "remove" => ccmp_vc::VcAction::Remove,
        "resolve" => ccmp_vc::VcAction::Resolve,
        other => return Err(format!("unknown VC action {other}")),
    };
    tauri::async_runtime::spawn_blocking(move || {
        ccmp_vc::action_for_selection(Path::new(&root), action, &paths, rename_from.as_deref())
            .map_err(|err| err.to_string())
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

/// Open a file against its repository version (or both conflict stages).
#[tauri::command]
async fn vc_compare(
    state: State<'_, Arc<AppState>>,
    root: String,
    path: String,
    previous_path: Option<String>,
    conflicted: bool,
    untracked: bool,
) -> Result<VcCompare, String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        match register_comparison(
            &state,
            RepositoryFile {
                root: Path::new(&root),
                path: &path,
                previous: previous_path.as_deref(),
                conflicted,
                untracked,
            },
        )? {
            RepositoryDocs::Merge([local, merged, remote]) => {
                let ids = [&local, &merged, &remote].map(|doc| doc.meta.doc_id);
                let result = compare_triple(&state, ids, None, false);
                if result.is_err() {
                    for id in ids {
                        state.remove(id);
                    }
                }
                let diff = result?;
                Ok(VcCompare {
                    kind: "triple",
                    pair: None,
                    triple: Some(TripleView {
                        local,
                        merged,
                        remote,
                        chunks: diff.chunks,
                        elapsed_ms: diff.elapsed_ms,
                    }),
                })
            }
            RepositoryDocs::Pair([left, right]) => {
                let ids = [&left, &right].map(|doc| doc.meta.doc_id);
                let result = compare_pair(&state, ids, None, PairOptions::default());
                if result.is_err() {
                    for id in ids {
                        state.remove(id);
                    }
                }
                let diff = result?;
                Ok(VcCompare {
                    kind: "pair",
                    triple: None,
                    pair: Some(PairView {
                        left,
                        right,
                        chunks: diff.chunks,
                        added: diff.added,
                        removed: diff.removed,
                        elapsed_ms: diff.elapsed_ms,
                    }),
                })
            }
        }
    })
    .await
    .map_err(|err| format!("vc compare task failed: {err}"))?
}

pub use ccmp_config::{LaunchComparison, LaunchSpec, SavedComparison, build_launch_spec};

#[tauri::command]
async fn write_comparison_file(
    state: State<'_, Arc<AppState>>,
    path: String,
    kind: String,
    paths: Vec<String>,
    file_view: Option<ccmp_config::SavedFileView>,
    encodings: Option<Vec<Option<String>>>,
    labels: Option<Vec<String>>,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let text = ccmp_config::format_saved_text_comparison(
            &kind,
            &paths,
            file_view,
            encodings.as_deref().unwrap_or_default(),
            labels.as_deref().unwrap_or_default(),
        )?;
        state.write_export_protecting(Path::new(&path), text.as_bytes(), &paths)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn read_comparison_file(path: String) -> Result<SavedComparison, String> {
    ccmp_config::read_saved_comparison(Path::new(&path))
}

/// Command line request used to open the initial comparison(s).
#[tauri::command]
fn launch_spec() -> Result<LaunchSpec, String> {
    let mut spec = ccmp_config::build_os_launch_spec(std::env::args_os().skip(1))?;
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    spec.resolve_relative_to(&cwd);
    Ok(spec)
}

/// Semantic kind of a path chosen in the home composer.
#[derive(Serialize)]
pub struct PathKind {
    /// Absolute path as given by the caller.
    pub path: String,
    /// One of `file`, `folder`, `image`, `archive`, `comparison` or `missing`.
    pub kind: &'static str,
    /// Filesystem spelling used only for duplicate detection in the home slots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
}

fn classify_path(path: &str, exists: bool, is_dir: bool) -> &'static str {
    if !exists {
        return "missing";
    }
    if is_dir {
        return "folder";
    }
    if ccmp_config::is_saved_comparison(Path::new(path)) {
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
async fn path_kinds(paths: Vec<String>, resolve: Option<bool>) -> Result<Vec<PathKind>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let need_keys = resolve == Some(true) && paths.len() > 1;
        paths
            .into_iter()
            .map(|path| {
                let metadata = std::fs::metadata(&path);
                let exists = metadata.is_ok();
                let is_dir = metadata.is_ok_and(|meta| meta.is_dir());
                let kind = classify_path(&path, exists, is_dir);
                let resolved = if need_keys && exists {
                    Path::new(&path)
                        .canonicalize()
                        .ok()
                        .and_then(|target| target.into_os_string().into_string().ok())
                } else {
                    None
                };
                PathKind {
                    path,
                    kind,
                    resolved,
                }
            })
            .collect()
    })
    .await
    .map_err(|err| err.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PickerFormat {
    Image,
    Archive,
}

#[tauri::command]
fn picker_extensions(format: PickerFormat) -> &'static [&'static str] {
    match format {
        PickerFormat::Image => ccmp_service::raster::IMAGE_EXTENSIONS,
        PickerFormat::Archive => ccmp_archive::ARCHIVE_EXTENSIONS,
    }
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
    /// Present when the caller requests a tab-owned comparison snapshot.
    pub session_id: Option<u64>,
    pub protected: bool,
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
async fn image_diff(
    store: State<'_, Arc<ImageSessions>>,
    left: String,
    right: String,
    session_id: Option<u64>,
) -> Result<ImageDiff, String> {
    let paths = [left, right];
    let snapshot = session_id
        .map(|id| store.take_inputs(id, &paths))
        .transpose()?;
    tauri::async_runtime::spawn_blocking(move || {
        let inputs = match snapshot {
            Some(inputs) => inputs,
            None => ImageSnapshot::read(&paths)?,
        };
        diff_images(&inputs)
    })
    .await
    .map_err(|err| format!("image diff failed: {err}"))?
}

fn diff_images(inputs: &[RasterSource; 2]) -> Result<ImageDiff, String> {
    let left = inputs[0].decode_first_frame()?;
    let right = inputs[1].decode_first_frame()?;
    let result = raster::compare(&left, &right)?;
    let data_url = if let Some(output) = result.mask {
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(output)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|err| format!("cannot encode the difference image: {err}"))?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
        Some(format!("data:image/png;base64,{encoded}"))
    } else {
        None
    };
    Ok(ImageDiff {
        width: result.width,
        height: result.height,
        different: result.different,
        total: result.total,
        ratio: result.ratio,
        data_url,
        message: result.message,
    })
}

/// True when a path has a raster-image extension.
pub fn is_image_path(path: &str) -> bool {
    raster::is_image_path(Path::new(path))
}

fn load_image_info(path: &str, input: &RasterSource) -> Result<ImageInfo, String> {
    use image::ImageFormat::{Bmp, Ico, Tiff};
    let (width, height) = input.dimensions;
    let (encoded, mime) = if matches!(input.format, Bmp | Ico | Tiff) {
        let decoded = input
            .decode()
            .map_err(|err| format!("cannot decode {path}: {err}"))?;
        let mut encoded = std::io::Cursor::new(Vec::new());
        decoded
            .write_to(&mut encoded, image::ImageFormat::Png)
            .map_err(|err| format!("cannot re-encode {path}: {err}"))?;
        (
            base64::engine::general_purpose::STANDARD.encode(encoded.get_ref()),
            "image/png",
        )
    } else {
        (
            base64::engine::general_purpose::STANDARD.encode(input.bytes()),
            input.format.to_mime_type(),
        )
    };
    Ok(ImageInfo {
        path: path.to_owned(),
        name: PathBuf::from(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_owned()),
        width,
        height,
        size: input.size(),
        mime: mime.into(),
        data_url: format!("data:{mime};base64,{encoded}"),
    })
}

/// Open two images side by side.
#[tauri::command]
async fn open_images(
    store: State<'_, Arc<ImageSessions>>,
    folders: State<'_, Arc<FolderStore>>,
    left: String,
    right: String,
    snapshot: Option<bool>,
    folder_session_id: Option<u64>,
    folder_scan_revision: Option<u64>,
) -> Result<ImagePair, String> {
    let store = Arc::clone(&store);
    let folders = Arc::clone(&folders);
    let at = folder_revision(folder_session_id, folder_scan_revision)?;
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let pair = ImageSnapshot::open([left, right], &folders, at)?;
        let left_info = load_image_info(&pair.paths[0], &pair.inputs[0])?;
        let right_info = load_image_info(&pair.paths[1], &pair.inputs[1])?;
        let protected = pair.protected;
        let session_id = if snapshot.unwrap_or(false) {
            Some(store.insert(pair)?)
        } else {
            None
        };
        Ok(ImagePair {
            session_id,
            protected,
            left: left_info,
            right: right_info,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    })
    .await
    .map_err(|err| format!("image task failed: {err}"))?
}

#[tauri::command]
async fn image_close(store: State<'_, Arc<ImageSessions>>, session_id: u64) -> Result<(), String> {
    let snapshot = store.detach(session_id)?;
    tauri::async_runtime::spawn_blocking(move || drop(snapshot))
        .await
        .map_err(|err| err.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(all(windows, feature = "windows-qa"))]
    let (builder, context) = windows_qa::configure(tauri::generate_context!())
        .expect("configure the isolated background QA profile");
    #[cfg(not(all(windows, feature = "windows-qa")))]
    let (builder, context) = (tauri::Builder::default(), tauri::generate_context!());

    let state = AppState::new();
    builder
        .manage(state.folders.clone())
        .manage(state)
        .manage(BinaryStore::default())
        .manage(Arc::new(ImageSessions::default()))
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let mut spec = build_launch_spec(argv.into_iter().skip(1));
            spec.resolve_relative_to(Path::new(&cwd));
            let _ = app.emit("launch-spec", spec);
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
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
            prepare_ending_copy,
            doc_meta,
            recover_editor,
            save_editor_copy,
            set_doc_endings,
            save_doc,
            save_doc_as,
            revert_doc,
            set_doc_readonly,
            close_doc,
            format_patch,
            write_text_file,
            swap_docs,
            preview_doc_trash,
            delete_doc,
            open_path,
            folder_open,
            folder_close,
            folder_refresh,
            folder_children,
            folder_flat,
            folder_comparison_batch,
            folder_path,
            folder_preview,
            binary_open,
            binary_page,
            binary_nearest,
            binary_close,
            folder_copy,
            folder_delete,
            vc_status,
            vc_action,
            vc_commit,
            vc_command,
            vc_compare,
            open_images,
            image_close,
            image_diff,
            launch_spec,
            read_comparison_file,
            write_comparison_file,
            path_kinds,
            picker_extensions,
            #[cfg(all(windows, feature = "windows-qa"))]
            windows_qa::background_qa_frame
        ])
        .run(context)
        .expect("error while running CodeComparison");
}

#[cfg(all(windows, feature = "windows-qa"))]
mod windows_qa;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vc_action_routes_resolve_to_the_adapter() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join(".hg")).unwrap();
        let error = tauri::async_runtime::block_on(vc_action(
            root.path().to_str().unwrap().to_owned(),
            "resolve".to_owned(),
            vec!["conflicted.txt".to_owned()],
            None,
        ))
        .unwrap_err();
        assert_eq!(
            error,
            ccmp_vc::VcError::Unsupported(
                "Mercurial conflict resolution requires the Mercurial client".to_owned(),
            )
            .to_string()
        );
    }

    #[test]
    fn classifies_home_composer_paths() {
        assert_eq!(classify_path("C:\\work", false, false), "missing");
        assert_eq!(classify_path("C:\\work\\proj", true, true), "folder");
        assert_eq!(classify_path("C:\\work\\a.TXT", true, false), "file");
        assert_eq!(classify_path("C:\\work\\a.PNG", true, false), "image");
        assert_eq!(classify_path(".PnG", true, false), "image");
        assert_eq!(classify_path(".meldcmp", true, false), "comparison");
        assert_eq!(classify_path(".meldcmp.bak", true, false), "file");
        assert_eq!(classify_path(".png", true, true), "folder");
        assert_eq!(classify_path("C:\\work\\a.tar.gz", true, false), "archive");
        assert_eq!(
            classify_path("C:\\work\\a.MELDCMP", true, false),
            "comparison"
        );
        // A directory keeps priority over a misleading extension.
        assert_eq!(classify_path("C:\\work\\a.png", true, true), "folder");
    }
}

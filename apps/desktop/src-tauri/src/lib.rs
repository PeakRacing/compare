//! CodeComparison Tauri shell.
//!
//! M0 command surface: `open_pair` loads two files, computes a line diff in a
//! blocking task, and returns both documents plus the chunk list. Later
//! milestones add document handles, edit deltas, save and folder/VC commands.

use std::time::Instant;

use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct DocView {
    pub path: String,
    pub text: String,
    pub encoding: String,
    pub eol: String,
    pub line_count: u32,
    pub mixed_eol: bool,
    pub lossy: bool,
}

#[derive(Debug, Serialize)]
pub struct ChunkView {
    pub kind: &'static str,
    pub base_start: u32,
    pub base_end: u32,
    pub target_start: u32,
    pub target_end: u32,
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

fn load_doc(path: &str) -> Result<(DocView, ccmp_core::DiffSide), String> {
    let loaded = ccmp_io::load_file(path).map_err(|err| err.to_string())?;
    if loaded.is_binary {
        return Err(format!("{path} looks like a binary file"));
    }
    let doc = DocView {
        path: path.to_owned(),
        text: loaded.text,
        encoding: loaded.encoding,
        eol: loaded.eol.as_str().to_owned(),
        line_count: loaded.line_count,
        mixed_eol: loaded.mixed_eol,
        lossy: loaded.lossy,
    };
    let side = ccmp_core::DiffSide::new(doc.text.clone());
    Ok((doc, side))
}

fn load_pair(left: &str, right: &str) -> Result<PairView, String> {
    let started = Instant::now();
    let (left_doc, left_side) = load_doc(left)?;
    let (right_doc, right_side) = load_doc(right)?;
    let diff = ccmp_core::diff_pair(&left_side, &right_side, ccmp_core::Algorithm::Histogram);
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
    Ok(PairView {
        left: left_doc,
        right: right_doc,
        chunks,
        added: diff.added,
        removed: diff.removed,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Load two paths and return their diff.
#[tauri::command]
async fn open_pair(left: String, right: String) -> Result<PairView, String> {
    tauri::async_runtime::spawn_blocking(move || load_pair(&left, &right))
        .await
        .map_err(|err| format!("diff task failed: {err}"))?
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
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![open_pair, initial_paths])
        .run(tauri::generate_context!())
        .expect("error while running CodeComparison");
}

//! Register repository snapshots and editable working-tree files without
//! extracting the snapshots to disk.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use ccmp_io::LoadedText;

use crate::{AppState, DocView, LoadTextOptions, register_files};

pub use ccmp_vc::{
    EntryState, VcAction, VcCommand, VcCommandResult, VcEntry, VcStatus, action,
    action_for_selection, checked_relative, command, commit, git_index_entries, kind_at, status,
    status_at,
};

#[allow(
    clippy::large_enum_variant,
    reason = "The caller takes ownership of the fixed document array when opening a workspace."
)]
pub enum RepositoryDocs {
    Pair([DocView; 2]),
    Merge([DocView; 3]),
}

pub struct RepositoryFile<'a> {
    pub root: &'a Path,
    pub path: &'a str,
    pub previous: Option<&'a str>,
    pub conflicted: bool,
    pub untracked: bool,
}

fn revision(bytes: &[u8]) -> Result<LoadedText, String> {
    let loaded = ccmp_io::load_bytes(bytes, Default::default());
    if loaded.is_binary {
        return Err("repository version is binary".into());
    }
    Ok(loaded)
}

fn working_path(root: &Path, path: &Path) -> Result<Option<PathBuf>, String> {
    let resolved_root = root.canonicalize().map_err(|error| error.to_string())?;
    let path = resolved_root.join(path);
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(format!(
            "not a regular working-tree file: {}",
            path.display()
        ));
    }
    let resolved = path.canonicalize().map_err(|error| error.to_string())?;
    if !resolved.starts_with(&resolved_root) {
        return Err(format!(
            "working-tree path leaves the repository: {}",
            path.display()
        ));
    }
    Ok(Some(resolved))
}

pub fn register_comparison(
    state: &AppState,
    target: RepositoryFile<'_>,
) -> Result<RepositoryDocs, String> {
    let kind = kind_at(target.root)
        .ok_or_else(|| format!("repository no longer exists at {}", target.root.display()))?;
    let path = ccmp_vc::checked_relative(target.path).map_err(|error| error.to_string())?;
    let working = working_path(target.root, path)?;
    // Load the repository snapshots first, so a failed command/decoder never
    // leaves a live working-tree handle behind in the document service.
    let (left, right) = if target.conflicted && kind.capabilities().conflict {
        match ccmp_vc::git_conflict_versions(target.root, target.path)
            .map_err(|error| error.to_string())?
        {
            ccmp_vc::GitConflictVersions::Sides(ours, theirs) => {
                (revision(&ours)?, Some(revision(&theirs)?))
            }
            ccmp_vc::GitConflictVersions::BothDeleted(base) => (revision(&base)?, None),
        }
    } else if target.untracked {
        (revision(b"")?, None)
    } else {
        let (bytes, _) = ccmp_vc::show_head(target.root, target.previous.unwrap_or(target.path))
            .map_err(|error| error.to_string())?;
        (revision(&bytes)?, None)
    };
    let mut ids = vec![];
    let result = (|| {
        let [work] = if let Some(path) = working {
            register_files(state, [path.as_path()], LoadTextOptions::default(), None)?
        } else {
            let id = state.insert(path.to_owned(), revision(b"")?, None, true)?;
            [state.view(id)?]
        };
        ids.push(work.meta.doc_id);
        let base = state.insert(
            PathBuf::from(if right.is_some() {
                "LOCAL (index stage 2)"
            } else {
                "Repository version"
            }),
            left,
            None,
            true,
        )?;
        ids.push(base);
        let base = state.view(base)?;
        if let Some(right) = right {
            let remote =
                state.insert(PathBuf::from("REMOTE (index stage 3)"), right, None, true)?;
            ids.push(remote);
            Ok(RepositoryDocs::Merge([base, work, state.view(remote)?]))
        } else {
            Ok(RepositoryDocs::Pair([base, work]))
        }
    })();
    if result.is_err() {
        for id in ids {
            state.remove(id);
        }
    }
    result
}

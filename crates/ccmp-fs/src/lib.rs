//! Filesystem scanning and two/three-way folder comparison.
//!
//! The scanner walks one to three directory roots, merges them into a single
//! relative-path tree, and records per-side states (`Same`, `Modified`, `New`,
//! `Missing`, `Error`). File contents are compared in parallel; comparisons are
//! skipped when sizes differ or (in shallow mode) when size and mtime agree.
//!
//! Text filters and filename globs are intentionally separate from this module:
//! the caller decides which nodes to hide or how to normalise content before
//! comparing.

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum number of roots supported by the three-way folder view.
pub const MAX_ROOTS: usize = 3;

/// Errors produced while scanning a folder tree.
#[derive(Debug, Error)]
pub enum FsError {
    /// One of the roots does not exist or is not a directory.
    #[error("not a directory: {0}")]
    NotADirectory(PathBuf),
    /// A root could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// A file or folder could not be written.
    #[error("cannot write {path}: {source}")]
    Write {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// A file or folder could not be moved to the trash.
    #[error("cannot move {path} to the trash: {message}")]
    Trash {
        /// Path that failed.
        path: PathBuf,
        /// Error reported by the platform trash service.
        message: String,
    },
    /// Too many roots were supplied.
    #[error("at most {MAX_ROOTS} roots are supported")]
    TooManyRoots,
    /// No roots were supplied.
    #[error("at least one root is required")]
    NoRoots,
}

/// Per-side state of a folder entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileState {
    /// Present everywhere and identical.
    Same,
    /// Differs only after applying text filters (reserved for filtered compare).
    SameFiltered,
    /// Present everywhere but contents differ.
    Modified,
    /// Present on this side only.
    New,
    /// Missing on this side but present elsewhere.
    Missing,
    /// The entry could not be read or compared.
    Error,
}

/// Metadata captured for one side of an entry.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntryInfo {
    /// File size in bytes (0 for directories).
    pub size: u64,
    /// Modification time in milliseconds since the Unix epoch (0 if unknown).
    pub mtime_ms: i64,
    /// Unix permission bits (0 on non-Unix platforms).
    pub mode: u32,
    /// Whether the entry is a symbolic link.
    pub is_symlink: bool,
    /// Link target for symbolic links.
    pub link_target: Option<String>,
}

/// One row of the merged folder tree.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Node {
    /// Stable identifier (index in [`FolderScan::nodes`]).
    pub id: u32,
    /// Parent id, `None` for the root.
    pub parent: Option<u32>,
    /// Display name (single path component).
    pub name: String,
    /// Relative path from the root, using `/` separators.
    pub path: String,
    /// Whether this row is a directory.
    pub is_dir: bool,
    /// Metadata per side; `None` means the entry is absent on that side.
    pub entries: [Option<EntryInfo>; MAX_ROOTS],
    /// State per side.
    pub states: [FileState; MAX_ROOTS],
    /// Child ids, directories first and case-insensitively sorted.
    pub children: Vec<u32>,
    /// Human-readable error, if reading or comparing failed.
    pub error: Option<String>,
}

impl Node {
    /// Number of sides where this entry exists.
    pub fn present_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_some()).count()
    }

    /// True when any side reports a difference.
    pub fn has_difference(&self) -> bool {
        self.states.iter().any(|state| *state != FileState::Same)
    }

    /// First present side, if any.
    pub fn first_present(&self) -> Option<usize> {
        self.entries.iter().position(|entry| entry.is_some())
    }
}

/// Aggregate counters shown in the folder status bar.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FolderCounts {
    /// Number of file rows.
    pub files: u64,
    /// Number of directory rows.
    pub dirs: u64,
    /// Files identical on every present side.
    pub same: u64,
    /// Files that differ.
    pub modified: u64,
    /// Files present on only one side.
    pub new: u64,
    /// Files missing on at least one side.
    pub missing: u64,
    /// Rows that could not be read or compared.
    pub errors: u64,
}

/// Result of scanning and comparing a set of roots.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FolderScan {
    /// Root node id (always 0).
    pub root: u32,
    /// All rows, indexed by `id`.
    pub nodes: Vec<Node>,
    /// Aggregate counters.
    pub counts: FolderCounts,
    /// Wall-clock scan time in milliseconds.
    pub elapsed_ms: u64,
}

impl FolderScan {
    /// Look up a row.
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    /// Immediate children of a row.
    pub fn children(&self, id: u32) -> &[u32] {
        self.nodes
            .get(id as usize)
            .map(|node| node.children.as_slice())
            .unwrap_or(&[])
    }

    /// Total number of rows.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True when the scan contains no rows (only possible for an empty root).
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// Scanning and comparison options.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanOptions {
    /// Match names case-insensitively across sides.
    #[serde(default)]
    pub ignore_case: bool,
    /// Skip symbolic links entirely.
    #[serde(default)]
    pub ignore_symlinks: bool,
    /// Compare size and modification time instead of contents.
    #[serde(default)]
    pub shallow: bool,
    /// Allowed mtime difference in shallow mode, in milliseconds.
    #[serde(default = "default_time_resolution")]
    pub time_resolution_ms: i64,
    /// Safety limit on the number of entries per root.
    #[serde(default = "default_max_entries")]
    pub max_entries: usize,
    /// Shell-glob filename filters; matching files are skipped.
    #[serde(default)]
    pub excludes: Vec<String>,
}

fn default_time_resolution() -> i64 {
    100
}

fn default_max_entries() -> usize {
    200_000
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            ignore_case: false,
            ignore_symlinks: false,
            shallow: false,
            time_resolution_ms: default_time_resolution(),
            max_entries: default_max_entries(),
            excludes: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct RawEntry {
    rel: String,
    abs: PathBuf,
    is_dir: bool,
    info: EntryInfo,
}

fn mtime_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode()
}

#[cfg(not(unix))]
fn mode_of(_meta: &fs::Metadata) -> u32 {
    0
}

fn relative_key(path: &Path, root: &Path, ignore_case: bool) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut text = String::new();
    for component in rel.components() {
        if !text.is_empty() {
            text.push('/');
        }
        text.push_str(&component.as_os_str().to_string_lossy());
    }
    if text.is_empty() {
        return None;
    }
    Some(if ignore_case {
        text.to_lowercase()
    } else {
        text
    })
}

fn walk_root(root: &Path, options: &ScanOptions) -> Result<BTreeMap<String, RawEntry>, FsError> {
    let metadata = fs::metadata(root).map_err(|source| FsError::Read {
        path: root.to_path_buf(),
        source,
    })?;
    if !metadata.is_dir() {
        return Err(FsError::NotADirectory(root.to_path_buf()));
    }

    let mut out = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                tracing::debug!("walk error under {}: {err}", root.display());
                continue;
            }
        };
        let path = entry.path();
        let Some(key) = relative_key(path, root, options.ignore_case) else {
            continue;
        };
        let is_symlink = entry.file_type().is_symlink();
        if options.ignore_symlinks && is_symlink {
            continue;
        }
        if out.len() >= options.max_entries {
            break;
        }

        let is_dir = entry.file_type().is_dir();
        if !is_dir {
            let name = entry.file_name().to_string_lossy();
            if options
                .excludes
                .iter()
                .any(|pattern| glob_match(pattern, &name, options.ignore_case))
            {
                continue;
            }
        }
        let meta = fs::symlink_metadata(path).ok();
        let link_target = if is_symlink {
            fs::read_link(path)
                .ok()
                .map(|target| target.to_string_lossy().into_owned())
        } else {
            None
        };
        let info = EntryInfo {
            size: meta.as_ref().map(fs::Metadata::len).unwrap_or(0),
            mtime_ms: meta.as_ref().map(mtime_ms).unwrap_or(0),
            mode: meta.as_ref().map(mode_of).unwrap_or(0),
            is_symlink,
            link_target,
        };
        out.insert(
            key,
            RawEntry {
                rel: path
                    .strip_prefix(root)
                    .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default(),
                abs: path.to_path_buf(),
                is_dir,
                info,
            },
        );
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comparison {
    Equal,
    Different,
    Error,
}

fn chunked_equal(a: &Path, b: &Path) -> std::io::Result<bool> {
    let mut left = fs::File::open(a)?;
    let mut right = fs::File::open(b)?;
    let mut left_buf = vec![0u8; 64 * 1024];
    let mut right_buf = vec![0u8; 64 * 1024];
    loop {
        let left_read = left.read(&mut left_buf)?;
        let right_read = right.read(&mut right_buf)?;
        if left_read != right_read {
            return Ok(false);
        }
        if left_read == 0 {
            return Ok(true);
        }
        if left_buf[..left_read] != right_buf[..right_read] {
            return Ok(false);
        }
    }
}

fn entries_equal(a: &RawEntry, b: &RawEntry, options: &ScanOptions) -> Comparison {
    if a.is_dir || b.is_dir {
        return if a.is_dir == b.is_dir {
            Comparison::Equal
        } else {
            Comparison::Different
        };
    }
    if a.info.is_symlink || b.info.is_symlink {
        return if a.info.is_symlink == b.info.is_symlink && a.info.link_target == b.info.link_target
        {
            Comparison::Equal
        } else {
            Comparison::Different
        };
    }
    if a.info.size != b.info.size {
        return Comparison::Different;
    }
    if options.shallow {
        let delta = (a.info.mtime_ms - b.info.mtime_ms).abs();
        return if delta <= options.time_resolution_ms {
            Comparison::Equal
        } else {
            Comparison::Different
        };
    }
    match chunked_equal(&a.abs, &b.abs) {
        Ok(true) => Comparison::Equal,
        Ok(false) => Comparison::Different,
        Err(err) => {
            tracing::debug!(
                "compare {} vs {} failed: {err}",
                a.abs.display(),
                b.abs.display()
            );
            Comparison::Error
        }
    }
}

/// Scan and compare one to three directory roots.
///
/// The roots are walked in parallel. File contents are compared in parallel
/// after the tree has been merged; directories inherit a `Modified` state when
/// any descendant differs.
pub fn scan(roots: &[PathBuf], options: &ScanOptions) -> Result<FolderScan, FsError> {
    if roots.is_empty() {
        return Err(FsError::NoRoots);
    }
    if roots.len() > MAX_ROOTS {
        return Err(FsError::TooManyRoots);
    }
    let started = Instant::now();

    let walked: Vec<Result<BTreeMap<String, RawEntry>, FsError>> = roots
        .par_iter()
        .map(|root| walk_root(root, options))
        .collect();
    let mut maps = Vec::with_capacity(roots.len());
    for result in walked {
        maps.push(result?);
    }

    // Union of all relative paths, keyed for case-insensitive matching when asked.
    let mut union: BTreeMap<String, [Option<RawEntry>; MAX_ROOTS]> = BTreeMap::new();
    for (side, map) in maps.into_iter().enumerate() {
        for (key, entry) in map {
            union
                .entry(key)
                .or_insert_with(|| std::array::from_fn(|_| None))[side] = Some(entry);
        }
    }

    let mut nodes: Vec<Node> = Vec::with_capacity(union.len() + 1);
    let mut abs_paths: Vec<[Option<PathBuf>; MAX_ROOTS]> = Vec::with_capacity(union.len() + 1);
    let mut ids: BTreeMap<String, u32> = BTreeMap::new();

    let root_name = roots[0]
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| roots[0].to_string_lossy().into_owned());
    let mut root_entries: [Option<EntryInfo>; MAX_ROOTS] = std::array::from_fn(|_| None);
    let mut root_abs: [Option<PathBuf>; MAX_ROOTS] = std::array::from_fn(|_| None);
    let mut root_states = [FileState::Missing; MAX_ROOTS];
    for (side, root) in roots.iter().enumerate() {
        if let Ok(meta) = fs::metadata(root) {
            root_entries[side] = Some(EntryInfo {
                size: 0,
                mtime_ms: mtime_ms(&meta),
                mode: mode_of(&meta),
                is_symlink: false,
                link_target: None,
            });
            root_states[side] = FileState::Same;
        }
        root_abs[side] = Some(root.clone());
    }
    nodes.push(Node {
        id: 0,
        parent: None,
        name: root_name,
        path: String::new(),
        is_dir: true,
        entries: root_entries,
        states: root_states,
        children: Vec::new(),
        error: None,
    });
    abs_paths.push(root_abs);
    ids.insert(String::new(), 0);

    for (rel, slots) in &union {
        let mut parent_path = String::new();
        let components: Vec<&str> = rel.split('/').collect();
        for (index, component) in components.iter().enumerate() {
            let path = if parent_path.is_empty() {
                (*component).to_owned()
            } else {
                format!("{parent_path}/{component}")
            };
            if ids.contains_key(&path) {
                parent_path = path;
                continue;
            }
            let leaf = index + 1 == components.len();
            let parent_id = *ids.get(&parent_path).expect("parent created");
            let mut entries: [Option<EntryInfo>; MAX_ROOTS] = std::array::from_fn(|_| None);
            let mut paths: [Option<PathBuf>; MAX_ROOTS] = std::array::from_fn(|_| None);
            let mut is_dir = !leaf;
            let mut display = (*component).to_owned();
            if leaf {
                for (side, slot) in slots.iter().enumerate() {
                    if let Some(entry) = slot {
                        entries[side] = Some(entry.info.clone());
                        paths[side] = Some(entry.abs.clone());
                        is_dir = entry.is_dir;
                        display = entry.rel.rsplit('/').next().unwrap_or(component).to_owned();
                    }
                }
            }
            let id = nodes.len() as u32;
            nodes.push(Node {
                id,
                parent: Some(parent_id),
                name: display,
                path: path.clone(),
                is_dir,
                entries,
                states: [FileState::Same; MAX_ROOTS],
                children: Vec::new(),
                error: None,
            });
            abs_paths.push(paths);
            ids.insert(path.clone(), id);
            nodes[parent_id as usize].children.push(id);
            parent_path = path;
        }
    }

    // Initial per-side presence states.
    for node in &mut nodes {
        for side in 0..MAX_ROOTS {
            node.states[side] = if node.entries[side].is_some() {
                FileState::Same
            } else {
                FileState::Missing
            };
        }
    }

    // Compare file contents in parallel.
    let jobs: Vec<(u32, [Option<PathBuf>; MAX_ROOTS])> = nodes
        .iter()
        .zip(abs_paths.iter())
        .filter(|(node, _)| !node.is_dir && node.present_count() >= 2)
        .map(|(node, paths)| (node.id, paths.clone()))
        .collect();

    let results: Vec<(u32, Comparison, Option<String>)> = jobs
        .par_iter()
        .map(|(id, paths)| {
            let node = &nodes[*id as usize];
            let present: Vec<usize> = (0..MAX_ROOTS)
                .filter(|side| node.entries[*side].is_some())
                .collect();
            let mut overall = Comparison::Equal;
            let mut error = None;
            for (position, left) in present.iter().enumerate() {
                for right in &present[position + 1..] {
                    let (Some(left_path), Some(right_path)) = (&paths[*left], &paths[*right])
                    else {
                        continue;
                    };
                    let left_raw = RawEntry {
                        rel: node.path.clone(),
                        abs: left_path.clone(),
                        is_dir: false,
                        info: node.entries[*left].clone().expect("present"),
                    };
                    let right_raw = RawEntry {
                        rel: node.path.clone(),
                        abs: right_path.clone(),
                        is_dir: false,
                        info: node.entries[*right].clone().expect("present"),
                    };
                    match entries_equal(&left_raw, &right_raw, options) {
                        Comparison::Equal => {}
                        Comparison::Different => overall = Comparison::Different,
                        Comparison::Error => {
                            overall = Comparison::Error;
                            error = Some(format!(
                                "failed to compare {} and {}",
                                left_path.display(),
                                right_path.display()
                            ));
                        }
                    }
                }
            }
            (*id, overall, error)
        })
        .collect();

    for (id, comparison, error) in results {
        let Some(node) = nodes.get_mut(id as usize) else {
            continue;
        };
        node.error = error;
        for side in 0..MAX_ROOTS {
            if node.entries[side].is_none() {
                continue;
            }
            node.states[side] = match comparison {
                Comparison::Equal => FileState::Same,
                Comparison::Different => FileState::Modified,
                Comparison::Error => FileState::Error,
            };
        }
    }

    // Files that exist on exactly one side are new there and missing elsewhere.
    for node in &mut nodes {
        if node.is_dir || node.present_count() != 1 {
            continue;
        }
        for side in 0..MAX_ROOTS {
            node.states[side] = if node.entries[side].is_some() {
                FileState::New
            } else {
                FileState::Missing
            };
        }
    }

    // Directories: aggregate children bottom-up, per present side. A folder
    // that exists on only one side is New there even though its children are
    // all new too.
    let active = roots.len();
    for index in (0..nodes.len()).rev() {
        if !nodes[index].is_dir {
            continue;
        }
        let present_sides = (0..active)
            .filter(|side| nodes[index].entries[*side].is_some())
            .count();
        let children = nodes[index].children.clone();
        for side in 0..MAX_ROOTS {
            if nodes[index].entries[side].is_none() {
                nodes[index].states[side] = FileState::Missing;
                continue;
            }
            if present_sides == 1 {
                nodes[index].states[side] = FileState::New;
                continue;
            }
            let mut modified = false;
            let mut error = false;
            for child in &children {
                match nodes[*child as usize].states[side] {
                    FileState::Same => {}
                    FileState::Error => error = true,
                    _ => modified = true,
                }
            }
            nodes[index].states[side] = if error {
                FileState::Error
            } else if modified {
                FileState::Modified
            } else {
                FileState::Same
            };
        }
    }

    let order: Vec<(bool, String)> = nodes
        .iter()
        .map(|node| (node.is_dir, node.name.to_lowercase()))
        .collect();
    for node in &mut nodes {
        node.children.sort_by(|a, b| {
            let left = &order[*a as usize];
            let right = &order[*b as usize];
            right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1))
        });
    }

    let active = roots.len();
    let mut counts = FolderCounts::default();
    for node in &nodes[1..] {
        if node.is_dir {
            counts.dirs += 1;
            continue;
        }
        counts.files += 1;
        let states = &node.states[..active];
        if states.contains(&FileState::Error) {
            counts.errors += 1;
        } else if states.contains(&FileState::Modified) {
            counts.modified += 1;
        } else if states.contains(&FileState::New) {
            counts.new += 1;
        } else if states.contains(&FileState::Missing) {
            counts.missing += 1;
        } else {
            counts.same += 1;
        }
    }

    Ok(FolderScan {
        root: 0,
        nodes,
        counts,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Copy a file or directory tree from `from` to `to`, creating parents.
pub fn copy_path(from: &Path, to: &Path) -> Result<(), FsError> {
    let metadata = std::fs::symlink_metadata(from).map_err(|source| FsError::Read {
        path: from.to_path_buf(),
        source,
    })?;
    if metadata.is_dir() {
        std::fs::create_dir_all(to).map_err(|source| FsError::Write {
            path: to.to_path_buf(),
            source,
        })?;
        let entries = std::fs::read_dir(from).map_err(|source| FsError::Read {
            path: from.to_path_buf(),
            source,
        })?;
        for entry in entries {
            let entry = entry.map_err(|source| FsError::Read {
                path: from.to_path_buf(),
                source,
            })?;
            copy_path(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|source| FsError::Write {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }
    std::fs::copy(from, to).map_err(|source| FsError::Write {
        path: to.to_path_buf(),
        source,
    })?;
    Ok(())
}

/// Move a file or directory to the platform trash.
pub fn trash_path(path: &Path) -> Result<(), FsError> {
    trash::delete(path).map_err(|err| FsError::Trash {
        path: path.to_path_buf(),
        message: err.to_string(),
    })
}

/// Match a filename against a shell-style glob.
///
/// Supports `*`, `?`, character classes (`[abc]`, `[a-z]`, `[!abc]`),
/// backslash escapes, and brace alternatives (`{a,b}`). Matching is
/// case-insensitive when `ignore_case` is set.
pub fn glob_match(pattern: &str, name: &str, ignore_case: bool) -> bool {
    expand_braces(pattern)
        .iter()
        .any(|expanded| glob_match_simple(expanded, name, ignore_case))
}

fn expand_braces(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_owned()];
    };
    let mut depth = 0usize;
    let mut close = None;
    for (offset, ch) in pattern[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return vec![pattern.to_owned()];
    };
    let mut alternatives = Vec::new();
    let mut start = open + 1;
    let mut depth = 0usize;
    for (offset, ch) in pattern[open + 1..close].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                alternatives.push(pattern[start..open + 1 + offset].to_owned());
                start = open + 1 + offset + 1;
            }
            _ => {}
        }
    }
    alternatives.push(pattern[start..close].to_owned());

    let mut out = Vec::new();
    for alternative in alternatives {
        let combined = format!(
            "{}{}{}",
            &pattern[..open],
            alternative,
            &pattern[close + 1..]
        );
        out.extend(expand_braces(&combined));
    }
    out
}

fn glob_match_simple(pattern: &str, name: &str, ignore_case: bool) -> bool {
    let pattern: Vec<char> = if ignore_case {
        pattern.to_lowercase().chars().collect()
    } else {
        pattern.chars().collect()
    };
    let name: Vec<char> = if ignore_case {
        name.to_lowercase().chars().collect()
    } else {
        name.chars().collect()
    };

    fn rec(pattern: &[char], name: &[char]) -> bool {
        let Some(head) = pattern.first() else {
            return name.is_empty();
        };
        match head {
            '*' => {
                let mut rest = &pattern[1..];
                while rest.first() == Some(&'*') {
                    rest = &rest[1..];
                }
                if rec(rest, name) {
                    return true;
                }
                (0..name.len()).any(|index| rec(rest, &name[index + 1..]))
            }
            '?' => !name.is_empty() && rec(&pattern[1..], &name[1..]),
            '[' => {
                if name.is_empty() {
                    return false;
                }
                match match_class(&pattern[1..], name[0]) {
                    Some((matched, consumed)) => {
                        matched && rec(&pattern[1 + consumed..], &name[1..])
                    }
                    None => name[0] == '[' && rec(&pattern[1..], &name[1..]),
                }
            }
            '\\' if pattern.len() > 1 => {
                !name.is_empty() && name[0] == pattern[1] && rec(&pattern[2..], &name[1..])
            }
            literal => !name.is_empty() && name[0] == *literal && rec(&pattern[1..], &name[1..]),
        }
    }

    rec(&pattern, &name)
}

/// Match one character against a class body starting after `[`.
/// Returns whether it matched and how many pattern characters the class used.
fn match_class(body: &[char], candidate: char) -> Option<(bool, usize)> {
    let mut index = 0;
    let mut negated = false;
    if body.first() == Some(&'!') || body.first() == Some(&'^') {
        negated = true;
        index += 1;
    }
    let mut matched = false;
    let mut first = true;
    while index < body.len() {
        let ch = body[index];
        if ch == ']' && !first {
            return Some((matched != negated, index + 1));
        }
        first = false;
        if index + 2 < body.len() && body[index + 1] == '-' && body[index + 2] != ']' {
            let low = body[index];
            let high = body[index + 2];
            if low <= candidate && candidate <= high {
                matched = true;
            }
            index += 3;
        } else {
            if ch == candidate {
                matched = true;
            }
            index += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut file = fs::File::create(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    fn node<'a>(scan: &'a FolderScan, path: &str) -> &'a Node {
        scan.nodes
            .iter()
            .find(|node| node.path == path)
            .unwrap_or_else(|| panic!("missing node {path}"))
    }

    #[test]
    fn copy_path_copies_files_and_directories() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let to = dir.path().join("nested/to");
        write(&from.join("a.txt"), "hello\n");
        write(&from.join("sub/b.txt"), "world\n");

        copy_path(&from, &to).unwrap();

        assert_eq!(fs::read_to_string(to.join("a.txt")).unwrap(), "hello\n");
        assert_eq!(fs::read_to_string(to.join("sub/b.txt")).unwrap(), "world\n");
    }

    #[test]
    fn identical_trees_are_same() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        write(&left.join("a.txt"), "hello\n");
        write(&right.join("a.txt"), "hello\n");
        write(&left.join("sub/b.txt"), "world\n");
        write(&right.join("sub/b.txt"), "world\n");

        let scan = scan(&[left, right], &ScanOptions::default()).unwrap();
        assert_eq!(node(&scan, "a.txt").states[0], FileState::Same);
        assert_eq!(node(&scan, "a.txt").states[1], FileState::Same);
        assert_eq!(node(&scan, "sub").states[0], FileState::Same);
        assert_eq!(scan.counts.same, 2);
        assert_eq!(scan.counts.modified, 0);
    }

    #[test]
    fn modified_and_missing_states() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        write(&left.join("same.txt"), "x");
        write(&right.join("same.txt"), "x");
        write(&left.join("changed.txt"), "left");
        write(&right.join("changed.txt"), "right");
        write(&left.join("only-left.txt"), "left");
        write(&right.join("only-right.txt"), "right");

        let scan = scan(&[left, right], &ScanOptions::default()).unwrap();
        assert_eq!(node(&scan, "changed.txt").states[0], FileState::Modified);
        assert_eq!(node(&scan, "changed.txt").states[1], FileState::Modified);
        assert_eq!(node(&scan, "only-left.txt").states[0], FileState::New);
        assert_eq!(node(&scan, "only-left.txt").states[1], FileState::Missing);
        assert_eq!(node(&scan, "only-right.txt").states[0], FileState::Missing);
        assert_eq!(node(&scan, "only-right.txt").states[1], FileState::New);
        assert_eq!(scan.counts.modified, 1);
        assert_eq!(scan.counts.new, 2);
    }

    #[test]
    fn parent_directories_are_modified() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        write(&left.join("sub/one.txt"), "a");
        write(&right.join("sub/one.txt"), "b");

        let scan = scan(&[left, right], &ScanOptions::default()).unwrap();
        assert_eq!(node(&scan, "sub").states[0], FileState::Modified);
        assert_eq!(node(&scan, "sub").states[1], FileState::Modified);
    }

    #[test]
    fn one_sided_directories_are_new() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        std::fs::create_dir_all(&left).unwrap();
        write(&right.join("newdir/fresh.txt"), "fresh\n");

        let scan = scan(&[left, right], &ScanOptions::default()).unwrap();
        let folder = node(&scan, "newdir");
        assert_eq!(folder.states[0], FileState::Missing);
        assert_eq!(folder.states[1], FileState::New);
        assert_eq!(node(&scan, "newdir/fresh.txt").states[1], FileState::New);
    }

    #[test]
    fn ignore_case_matches_names() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        write(&left.join("README.md"), "same");
        write(&right.join("readme.md"), "same");

        let options = ScanOptions {
            ignore_case: true,
            ..ScanOptions::default()
        };
        let scan = scan(&[left, right], &options).unwrap();
        let readme = scan
            .nodes
            .iter()
            .find(|node| node.path.eq_ignore_ascii_case("README.md"))
            .expect("readme");
        assert_eq!(readme.states[0], FileState::Same);
        assert_eq!(readme.states[1], FileState::Same);
        assert_eq!(scan.counts.files, 1);
    }

    #[test]
    fn shallow_compare_uses_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        write(&left.join("a.txt"), "one");
        write(&right.join("a.txt"), "two");

        let options = ScanOptions {
            shallow: true,
            time_resolution_ms: 60_000,
            ..ScanOptions::default()
        };
        let scan = scan(&[left, right], &options).unwrap();
        assert_eq!(node(&scan, "a.txt").states[0], FileState::Same);
    }

    #[test]
    fn three_way_states() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let middle = dir.path().join("middle");
        let right = dir.path().join("right");
        write(&left.join("local-only.txt"), "x");
        fs::create_dir_all(&middle).unwrap();
        fs::create_dir_all(&right).unwrap();
        write(&left.join("shared.txt"), "a");
        write(&middle.join("shared.txt"), "a");
        write(&right.join("shared.txt"), "b");

        let scan = scan(&[left, middle, right], &ScanOptions::default()).unwrap();
        assert_eq!(node(&scan, "local-only.txt").states[0], FileState::New);
        assert_eq!(node(&scan, "local-only.txt").states[1], FileState::Missing);
        assert_eq!(node(&scan, "local-only.txt").states[2], FileState::Missing);
        assert_eq!(node(&scan, "shared.txt").states[0], FileState::Modified);
        assert_eq!(node(&scan, "shared.txt").states[1], FileState::Modified);
        assert_eq!(node(&scan, "shared.txt").states[2], FileState::Modified);
    }

    #[test]
    fn glob_matches_shell_patterns() {
        assert!(glob_match("*.txt", "a.txt", false));
        assert!(!glob_match("*.txt", "a.py", false));
        assert!(glob_match("a?c", "abc", false));
        assert!(glob_match("[ab]x", "ax", false));
        assert!(glob_match("[!ab]x", "cx", false));
        assert!(!glob_match("[!ab]x", "ax", false));
        assert!(glob_match("[a-c]x", "bx", false));
        assert!(glob_match("{a,b}.py", "b.py", false));
        assert!(glob_match("*.TXT", "a.txt", true));
        assert!(glob_match("\\*.txt", "*.txt", false));
        assert!(!glob_match("\\*.txt", "a.txt", false));
    }

    #[test]
    fn excludes_skip_matching_files() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        write(&left.join("keep.txt"), "a");
        write(&right.join("keep.txt"), "b");
        write(&left.join("skip.log"), "x");
        write(&right.join("skip.log"), "y");

        let options = ScanOptions {
            excludes: vec!["*.log".to_owned()],
            ..ScanOptions::default()
        };
        let scan = scan(&[left, right], &options).unwrap();
        assert!(node(&scan, "keep.txt").present_count() == 2);
        assert!(scan.nodes.iter().all(|node| node.name != "skip.log"));
    }
}

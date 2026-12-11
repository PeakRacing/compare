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

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, btree_map::Entry};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

mod directory;
mod entry_identity;
mod patterns;
#[cfg(windows)]
mod recycle_windows;
pub use entry_identity::EntryIdentity;
use patterns::{Exclusions, match_case};
pub use patterns::{glob_match, parse_exclusion_patterns};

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
    /// The operation would follow a link or copy into its own source.
    #[error("unsafe filesystem operation: {0}")]
    Unsafe(PathBuf),
    /// The confirmed path or file contents changed before the copy could be committed.
    #[error("entry changed while copying: {0}")]
    CopyChanged(PathBuf),
    /// The caller cancelled the scan before a usable result was available.
    #[error("folder scan cancelled")]
    Cancelled,
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), FsError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        Err(FsError::Cancelled)
    } else {
        Ok(())
    }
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
    /// The same name refers to different kinds of entries.
    TypeConflict,
}

impl FileState {
    /// Bit position used by the folder filters and the paged tree protocol.
    pub fn filter_index(self) -> usize {
        match self {
            Self::Same | Self::SameFiltered => 0,
            Self::Modified => 1,
            Self::New => 2,
            Self::Missing => 3,
            Self::Error => 4,
            Self::TypeConflict => 5,
        }
    }
}

/// The actual filesystem kind on a single side of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryKind {
    /// Regular file.
    File,
    /// Directory, without following links.
    Directory,
    /// Symbolic link or Windows reparse point.
    Symlink,
    /// Other filesystem entry, for example a named pipe.
    Other,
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
    /// Actual kind on this side.
    pub kind: EntryKind,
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
    /// Actual relative spellings that differ from the merged lookup key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_paths: Option<Box<[Option<String>; MAX_ROOTS]>>,
    /// Whether this row is a directory.
    pub is_dir: bool,
    /// Metadata per side; `None` means the entry is absent on that side.
    pub entries: [Option<EntryInfo>; MAX_ROOTS],
    /// State per side.
    pub states: [FileState; MAX_ROOTS],
    /// Filter bits present on this directory or anywhere below it, across active sides.
    /// Leaves already carry their own states and omit this field in paged responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_states: Option<u8>,
    /// Child ids, directories first and case-insensitively sorted.
    pub children: Vec<u32>,
    /// Human-readable error, if reading or comparing failed.
    pub error: Option<String>,
}

impl Node {
    /// Set of filter categories on the row itself; inactive sides never contribute.
    pub fn state_mask(&self, sides: usize) -> u8 {
        self.states[..sides]
            .iter()
            .fold(0, |bits, state| bits | (1 << state.filter_index()))
    }

    /// Relative path for presentation. The stable lookup key remains in `path`.
    pub fn display_path(&self, side: usize) -> &str {
        self.side_paths
            .as_deref()
            .and_then(|paths| paths.get(side)?.as_deref())
            .unwrap_or(&self.path)
    }

    /// Use the merged row label on an absent side, whose path has no on-disk spelling.
    pub fn display_name(&self, side: usize) -> &str {
        if self.side_paths.is_some() && self.entries.get(side).is_some_and(Option::is_some) {
            self.display_path(side)
                .rsplit('/')
                .next()
                .unwrap_or(&self.name)
        } else {
            &self.name
        }
    }

    /// Include mixed-kind rows with a non-directory entry in a flattened listing.
    pub fn in_flat_list(&self) -> bool {
        !self.is_dir
            || self
                .entries
                .iter()
                .flatten()
                .any(|entry| entry.kind != EntryKind::Directory)
    }

    /// Number of sides where this entry exists.
    pub fn present_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_some()).count()
    }

    /// Sides that can be opened as ordinary files, in pane order.
    pub fn regular_file_sides(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries.iter().enumerate().filter_map(|(side, entry)| {
            entry
                .as_ref()
                .filter(|entry| entry.kind == EntryKind::File)
                .map(|_| side)
        })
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
    /// Modified rows that can open a regular file comparison.
    #[serde(default)]
    pub comparable_modified: u64,
    /// Files present on only one side.
    pub new: u64,
    /// Files missing on at least one side.
    pub missing: u64,
    /// Rows that could not be read or compared.
    pub errors: u64,
    /// Names that refer to different kinds of entries.
    pub type_conflicts: u64,
}

/// Non-overlapping wall-clock stages of a completed folder scan.
#[derive(Clone, Debug, Default)]
pub struct ScanTimings {
    /// Root validation and enumeration of names, metadata and link targets.
    pub walk: Duration,
    /// Merging per-side entries and building the parent/child tree.
    pub build: Duration,
    /// Per-side comparison, including full reads for same-size regular files.
    pub compare: Duration,
    /// Directory rollups, sorting, counters and paging indexes.
    pub index: Duration,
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
    /// Stage timings for local diagnostics.
    #[serde(skip)]
    pub timings: ScanTimings,
    /// A bounded list of diagnostics; nonempty means results are partial.
    pub problems: Vec<String>,
    #[serde(skip)]
    abs_paths: Vec<[Option<PathBuf>; MAX_ROOTS]>,
    #[serde(skip)]
    ignore_case: bool,
    #[serde(skip)]
    files: Vec<u32>,
    #[serde(skip)]
    differing: Vec<u32>,
}

impl FolderScan {
    /// Native path on a particular side, independent of the display key.
    pub fn entry_path(&self, id: u32, side: usize) -> Option<&Path> {
        self.abs_paths.get(id as usize)?.get(side)?.as_deref()
    }

    /// Obtain overrides only for a row being displayed. The full scan already
    /// retains the actual paths for file operations.
    pub fn display_paths(&self, node: &Node) -> Option<Box<[Option<String>; MAX_ROOTS]>> {
        if !self.ignore_case || node.id == self.root {
            return None;
        }
        let mut overrides: Option<Box<[Option<String>; MAX_ROOTS]>> = None;
        for (side, entry) in self.abs_paths.get(node.id as usize)?.iter().enumerate() {
            let Some(full) = entry else { continue };
            let Some(root) = self.entry_path(self.root, side) else {
                continue;
            };
            if let Ok(relative) = full.strip_prefix(root)
                && relative != Path::new(&node.path)
            {
                let spelling = relative.to_string_lossy();
                let spelling = if std::path::MAIN_SEPARATOR == '/' {
                    spelling.into_owned()
                } else {
                    spelling.replace(std::path::MAIN_SEPARATOR, "/")
                };
                overrides.get_or_insert_with(Default::default)[side] = Some(spelling);
            }
        }
        overrides
    }

    /// Flat file rows, optionally limited to content differences.
    pub fn file_ids(&self, differing_only: bool) -> &[u32] {
        if differing_only {
            &self.differing
        } else {
            &self.files
        }
    }

    /// Look up a row.
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    /// Find the union key used by a previous scan of the same roots.
    pub fn node_by_path(&self, path: &str) -> Option<&Node> {
        // Scans assign IDs in the union map's key order, with the empty root first.
        self.nodes
            .binary_search_by(|node| node.path.as_str().cmp(path))
            .ok()
            .map(|index| &self.nodes[index])
    }

    /// Find a regular file by its exact, native path in this scan.
    pub fn file_side(&self, path: &Path) -> Option<usize> {
        (0..MAX_ROOTS).find(|&side| {
            let Some(relative) = self
                .entry_path(self.root, side)
                .and_then(|root| path.strip_prefix(root).ok())
            else {
                return false;
            };
            let mut key = String::new();
            for component in relative.components() {
                let std::path::Component::Normal(name) = component else {
                    return false;
                };
                if !key.is_empty() {
                    key.push('/');
                }
                key.push_str(&match_case(&name.to_string_lossy(), self.ignore_case));
            }
            self.node_by_path(&key).is_some_and(|node| {
                node.entries[side]
                    .as_ref()
                    .is_some_and(|entry| entry.kind == EntryKind::File)
                    && self.entry_path(node.id, side) == Some(path)
            })
        })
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
    /// Exclude matching filenames, relative paths and directory subtrees.
    /// A trailing `/` limits a pattern to directories. A `**` path component
    /// matches zero or more levels.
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

struct RawEntry {
    name: String,
    abs: PathBuf,
    info: EntryInfo,
}

fn entry_info(meta: &fs::Metadata, kind: EntryKind, link_target: Option<String>) -> EntryInfo {
    EntryInfo {
        size: if kind == EntryKind::Directory {
            0
        } else {
            meta.len()
        },
        mtime_ms: meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_millis() as i64),
        mode: mode_of(meta),
        is_symlink: kind == EntryKind::Symlink,
        link_target,
        kind,
    }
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

#[derive(Default)]
struct Walked {
    entries: BTreeMap<String, RawEntry>,
    problems: Vec<String>,
    recheck_preview: bool,
}

fn report_problem(problems: &mut Vec<String>, problem: impl FnOnce() -> String) {
    if problems.len() < 8 {
        problems.push(problem());
    }
}

#[derive(Default)]
struct PendingWalk {
    walked: Walked,
    dirs: Vec<(String, PathBuf)>,
    leaf: Option<(String, BTreeMap<String, RawEntry>)>,
    directory_buffer: directory::DirectoryBuffer,
}

#[derive(Clone, Copy)]
struct WalkOptions<'a> {
    ignore_case: bool,
    ignore_symlinks: bool,
    max_entries: usize,
    excludes: &'a Exclusions,
}

impl PendingWalk {
    fn finish(
        mut self,
        root: &Path,
        options: WalkOptions<'_>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Walked, FsError> {
        while let Some((prefix, directory)) = self.dirs.pop() {
            check_cancelled(cancel)?;
            if let Some((_, entries)) = self.leaf.take_if(|(key, _)| key == &prefix) {
                if entries.len()
                    <= options
                        .max_entries
                        .saturating_sub(self.walked.entries.len())
                {
                    self.walked.entries.extend(entries);
                    continue;
                }
                // Apply the entry limit in the original enumeration order.
                self.walked.recheck_preview = true;
            }
            self.read_directory(root, &prefix, &directory, options, cancel)?;
        }
        self.walked.recheck_preview |= self.leaf.is_some();
        Ok(self.walked)
    }

    fn look_ahead(
        &mut self,
        root: &Path,
        key: &str,
        limited: WalkOptions<'_>,
        cancel: Option<&AtomicBool>,
    ) -> Result<bool, FsError> {
        let Some((_, directory)) = self.dirs.iter().find(|(dir, _)| dir == key) else {
            return Ok(true); // This side has no such directory.
        };
        let mut probe = Self::default();
        probe.read_directory(root, key, directory, limited, cancel)?;
        if !probe.dirs.is_empty() || !probe.walked.problems.is_empty() {
            return Ok(false);
        }
        self.leaf = Some((key.to_owned(), probe.walked.entries));
        Ok(true)
    }

    fn read_directory(
        &mut self,
        root: &Path,
        prefix: &str,
        directory: &Path,
        options: WalkOptions<'_>,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), FsError> {
        check_cancelled(cancel)?;
        let Self {
            walked: out,
            dirs,
            directory_buffer,
            ..
        } = self;
        let children = match directory::read_dir(directory, !prefix.is_empty(), directory_buffer) {
            Ok(entries) => entries,
            Err(source) if prefix.is_empty() => {
                return Err(FsError::Read {
                    path: directory.to_owned(),
                    source,
                });
            }
            Err(error) => {
                report_problem(&mut out.problems, || {
                    format!("{}: {error}", directory.display())
                });
                return Ok(());
            }
        };
        for entry in children {
            check_cancelled(cancel)?;
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    report_problem(&mut out.problems, || format!("{}: {err}", root.display()));
                    continue;
                }
            };
            let mut info = match entry.info {
                Ok(info) => info,
                Err(err) => {
                    report_problem(&mut out.problems, || {
                        format!("{}: {err}", directory.join(&entry.name).display())
                    });
                    continue;
                }
            };
            let kind = info.kind;
            if kind == EntryKind::Symlink && options.ignore_symlinks {
                continue;
            }
            let name = entry.name.to_string_lossy().into_owned();
            let component = match_case(&name, options.ignore_case);
            let is_directory = kind == EntryKind::Directory;
            if options.excludes.matches_name(&component, is_directory) {
                continue;
            }
            let key = if prefix.is_empty() {
                component.into_owned()
            } else {
                format!("{prefix}/{component}")
            };
            if options.excludes.matches_path(&key, is_directory) {
                continue;
            }
            if out.entries.len() >= options.max_entries {
                report_problem(&mut out.problems, || {
                    format!("{}: entry limit reached", root.display())
                });
                dirs.clear();
                return Ok(());
            }
            let abs = directory.join(entry.name);
            let slot = match out.entries.entry(key) {
                Entry::Vacant(slot) => slot,
                Entry::Occupied(_) => {
                    report_problem(&mut out.problems, || {
                        format!("{}: ambiguous name {name}", abs.display())
                    });
                    continue;
                }
            };
            if kind == EntryKind::Symlink {
                info.link_target = match fs::read_link(&abs) {
                    Ok(target) => Some(target.to_string_lossy().into_owned()),
                    Err(err) => {
                        report_problem(&mut out.problems, || format!("{}: {err}", abs.display()));
                        None
                    }
                };
            }
            if kind == EntryKind::Directory {
                dirs.push((slot.key().clone(), abs.clone()));
            }
            slot.insert(RawEntry { name, abs, info });
        }
        Ok(())
    }
}

/// An entry on the read-only opening page. Unknown states still need file I/O or descent.
#[derive(Clone, Debug)]
pub struct RootListingRow {
    /// Each side's actual spelling and type.
    pub entries: [Option<(String, EntryKind)>; MAX_ROOTS],
    /// Per-side status when the scanner has enough evidence.
    pub states: [Option<FileState>; MAX_ROOTS],
}

/// Root entries available before a scan has established writable row IDs.
#[derive(Clone, Debug)]
pub struct RootListing {
    /// True when all sides finished enumerating their immediate children without errors or limits.
    pub complete: bool,
    /// Number of distinct root entries observed across the requested sides.
    pub observed: usize,
    /// Folders first, then by folded display name and the union key, as in the final tree.
    /// Each present side carries its on-disk spelling and actual type.
    pub rows: Vec<RootListingRow>,
}

fn root_listing(walks: &[PendingWalk], limit: usize, options: &ScanOptions) -> RootListing {
    let mut first = std::collections::BinaryHeap::new();
    let mut observed = 0;
    // The maps already share the same ordering. Consume each root entry once,
    // even when the page only displays a small part of a wide directory.
    let mut streams: Vec<_> = walks
        .iter()
        .map(|walk| walk.walked.entries.iter().peekable())
        .collect();
    while let Some((key, entry)) = streams
        .iter_mut()
        .filter_map(|s| s.peek().copied())
        .min_by_key(|(key, _)| *key)
    {
        observed += 1;
        let mut directory = false;
        for stream in &mut streams {
            if let Some((_, peer)) = stream.next_if(|(candidate, _)| *candidate == key) {
                directory |= peer.info.kind == EntryKind::Directory;
            }
        }
        let folded = if options.ignore_case {
            Cow::Borrowed(key.as_str())
        } else {
            match_case(&entry.name, true)
        };
        let rank = (!directory, folded, key);
        if first.len() < limit {
            first.push(rank);
        } else if let Some(mut last) = first.peek_mut()
            && rank < *last
        {
            *last = rank;
        }
    }
    let complete = walks.iter().all(|walk| walk.walked.problems.is_empty());
    let rows = first
        .into_sorted_vec()
        .into_iter()
        .map(|(_, _, key)| {
            let raw: [_; MAX_ROOTS] =
                std::array::from_fn(|side| walks.get(side)?.walked.entries.get(key));
            let info = raw.map(|r| r.map(|r| &r.info));
            let plan = classify(info, options);
            let aggregate = info
                .iter()
                .flatten()
                .all(|e| e.kind == EntryKind::Directory)
                && info.iter().flatten().count() > 1;
            RootListingRow {
                entries: raw.map(|r| r.map(|r| (r.name.clone(), r.info.kind))),
                states: std::array::from_fn(|side| {
                    if !complete || side >= walks.len() {
                        None
                    } else if info[side].is_none() {
                        Some(FileState::Missing)
                    } else if plan.read_mask == 0 && !aggregate {
                        Some(plan.state)
                    } else {
                        None
                    }
                }),
            }
        })
        .collect();
    RootListing {
        complete,
        observed,
        rows,
    }
}

/// Recognize a symlink or Windows reparse point without following it.
pub fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

const BUFFER_SIZE: usize = 64 * 1024;

fn read_block(file: &mut fs::File, buffer: &mut [u8], remaining: u64) -> std::io::Result<()> {
    if remaining >= BUFFER_SIZE as u64 {
        return file.read_exact(&mut buffer[..BUFFER_SIZE]);
    }
    // One read normally includes the entire tail. Allow short reads and
    // detect a changed length rather than comparing stale buffer contents.
    let expected = remaining as usize;
    let mut used = 0;
    loop {
        match file.read(&mut buffer[used..=expected]) {
            Ok(n) if used + n == expected => return Ok(()),
            Ok(0) => break,
            Ok(n) if used + n < expected => used += n,
            Ok(_) => break,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::other("file size changed during scan"))
}

fn chunked_equal(
    reference: &Path,
    targets: [Option<&Path>; MAX_ROOTS - 1],
    size: u64,
    buffers: &mut (Vec<u8>, Vec<u8>),
    cancel: Option<&AtomicBool>,
) -> Result<bool, FsError> {
    let read_error = |path: &Path, source| FsError::Read {
        path: path.to_owned(),
        source,
    };
    let open = |path: &Path| {
        check_cancelled(cancel)?;
        fs::File::open(path).map_err(|error| read_error(path, error))
    };
    let read = |file: &mut fs::File, path: &Path, buffer: &mut [u8], remaining| {
        check_cancelled(cancel)?;
        read_block(file, buffer, remaining).map_err(|error| read_error(path, error))
    };
    let (left_buf, right_buf) = buffers;
    let needed = size.saturating_add(1).min(BUFFER_SIZE as u64) as usize;
    if left_buf.len() < needed {
        left_buf.resize(needed, 0);
        right_buf.resize(needed, 0);
    }
    let mut left = open(reference)?;
    let mut remaining = size;
    let mut paths = targets.into_iter().flatten();
    let second = paths.next().expect("at least one comparison target");
    let mut right = open(second)?;
    let Some(third) = paths.next() else {
        // Keep the two-file path direct: there is no third handle to track
        // or second result to check after the first mismatch.
        loop {
            let len = remaining.min(BUFFER_SIZE as u64) as usize;
            read(&mut left, reference, left_buf, remaining)?;
            read(&mut right, second, right_buf, remaining)?;
            if left_buf[..len] != right_buf[..len] {
                return Ok(false);
            }
            if remaining < BUFFER_SIZE as u64 {
                return Ok(true);
            }
            remaining -= BUFFER_SIZE as u64;
        }
    };
    let mut equal = true;
    let mut peers = [Some(right), Some(open(third)?)];
    loop {
        let len = remaining.min(BUFFER_SIZE as u64) as usize;
        read(&mut left, reference, left_buf, remaining)?;
        for (peer, path) in peers.iter_mut().zip([second, third]) {
            if let Some(file) = peer {
                read(file, path, right_buf, remaining)?;
                if left_buf[..len] != right_buf[..len] {
                    equal = false;
                    *peer = None;
                }
            }
        }
        if remaining < BUFFER_SIZE as u64 || peers.iter().all(Option::is_none) {
            return Ok(equal);
        }
        remaining -= BUFFER_SIZE as u64;
    }
}

struct ComparisonPlan {
    first: usize,
    state: FileState,
    read_mask: u8,
}

fn classify(entries: [Option<&EntryInfo>; MAX_ROOTS], options: &ScanOptions) -> ComparisonPlan {
    let (first, base) = entries
        .iter()
        .enumerate()
        .find_map(|(i, e)| e.map(|e| (i, e)))
        .expect("merged row has a present side");
    let mut plan = ComparisonPlan {
        first,
        state: FileState::Same,
        read_mask: 0,
    };
    if entries.iter().flatten().any(|e| e.kind != base.kind) {
        plan.state = FileState::TypeConflict;
    } else if base.kind == EntryKind::Other {
        plan.state = FileState::Error;
    } else if entries.iter().flatten().count() == 1 {
        plan.state = FileState::New;
    } else if base.kind != EntryKind::Directory {
        for (side, other) in entries.iter().enumerate().skip(first + 1) {
            let Some(other) = other else { continue };
            let equal = if base.kind == EntryKind::Symlink {
                base.link_target == other.link_target
            } else if base.size != other.size {
                false
            } else if options.shallow {
                base.mtime_ms.abs_diff(other.mtime_ms) <= options.time_resolution_ms.max(0) as u64
            } else if base.size == 0 {
                true
            } else {
                plan.read_mask |= 1 << side;
                continue;
            };
            if !equal {
                plan.state = FileState::Modified;
            }
        }
    }
    plan
}

struct RowComparison {
    states: [FileState; MAX_ROOTS],
    error: Option<String>,
}

fn compare_entries(
    key: &str,
    entries: [Option<&EntryInfo>; MAX_ROOTS],
    paths: [Option<&Path>; MAX_ROOTS],
    active: usize,
    options: &ScanOptions,
    buffers: &mut (Vec<u8>, Vec<u8>),
    cancel: Option<&AtomicBool>,
) -> Result<RowComparison, FsError> {
    check_cancelled(cancel)?;
    let plan = classify(entries, options);
    let mut status = plan.state;
    let mut error =
        (status == FileState::Error).then(|| format!("unsupported filesystem entry: {key}"));
    if plan.read_mask != 0 {
        let mut targets = [None; MAX_ROOTS - 1];
        for side in plan.first + 1..active {
            if plan.read_mask & (1 << side) != 0 {
                targets[side - plan.first - 1] = paths[side];
            }
        }
        match chunked_equal(
            paths[plan.first].expect("present"),
            targets,
            entries[plan.first].expect("present").size,
            buffers,
            cancel,
        ) {
            Ok(false) => status = FileState::Modified,
            Ok(true) => {}
            Err(FsError::Cancelled) => return Err(FsError::Cancelled),
            Err(err) => {
                error = Some(err.to_string());
                status = FileState::Error;
            }
        }
    }
    let states = std::array::from_fn(|side| match (side < active, entries[side].is_some()) {
        (false, _) => FileState::Same,
        (true, false) => FileState::Missing,
        (true, true) => status,
    });
    Ok(RowComparison { states, error })
}

fn directory_state(children: impl Iterator<Item = FileState>) -> FileState {
    let mut result = FileState::Same;
    for state in children {
        match state {
            FileState::Same => {}
            FileState::Error => return FileState::Error,
            _ => result = FileState::Modified,
        }
    }
    result
}

fn roll_up_states(nodes: &mut [Node], index: usize, active: usize) {
    if nodes[index].present_count() > 1 && !nodes[index].states.contains(&FileState::TypeConflict) {
        let states = std::array::from_fn(|side| {
            if side >= active || nodes[index].entries[side].is_none() {
                return nodes[index].states[side];
            }
            directory_state(
                nodes[index]
                    .children
                    .iter()
                    .map(|&child| nodes[child as usize].states[side]),
            )
        });
        nodes[index].states = states;
    }
}

struct PendingRootRow {
    row: usize,
    node: usize,
    descendants: std::ops::Range<usize>,
}

#[derive(Default)]
struct EarlyComparisons {
    rows: Vec<(String, RowComparison)>,
    compare_time: Duration,
}

impl EarlyComparisons {
    // A visible leaf directory can be confirmed before walking unrelated roots.
    // Its enumeration stays in the normal walk, and its bytes are compared once.
    fn read_directory(
        walks: &mut [PendingWalk],
        roots: &[PathBuf],
        options: &ScanOptions,
        walk_options: WalkOptions<'_>,
        page: &mut RootListing,
        cancel: Option<&AtomicBool>,
    ) -> Result<Option<Self>, FsError> {
        let active = roots.len();
        let Some(row) = page.rows.iter_mut().find(|row| {
            row.states[..active].contains(&None)
                && row
                    .entries
                    .iter()
                    .flatten()
                    .all(|(_, kind)| *kind == EntryKind::Directory)
        }) else {
            return Ok(None);
        };
        let name = &row.entries.iter().flatten().next().expect("present root").0;
        let key = if options.ignore_case {
            name.to_lowercase()
        } else {
            name.clone()
        };
        const CHILD_LIMIT: usize = 256;
        let probe_options = WalkOptions {
            max_entries: CHILD_LIMIT.min(walk_options.max_entries),
            ..walk_options
        };
        let found_leaf = walks
            .par_iter_mut()
            .zip(roots)
            .map(|(walk, root)| walk.look_ahead(root, &key, probe_options, cancel))
            .try_reduce(|| true, |a, b| Ok(a && b))?;
        if !found_leaf {
            return Ok(None);
        }
        let mut entries = BTreeMap::<&str, [Option<&RawEntry>; MAX_ROOTS]>::new();
        let mut bytes = 0u64;
        for (side, walk) in walks.iter().enumerate() {
            let Some((_, leaf)) = &walk.leaf else {
                continue;
            };
            if leaf.len() + walk.walked.entries.len() > walk_options.max_entries {
                return Ok(None);
            }
            for (path, entry) in leaf {
                bytes = bytes.saturating_add(entry.info.size);
                if bytes > 8 * 1024 * 1024 {
                    return Ok(None);
                }
                entries.entry(path.as_str()).or_default()[side] = Some(entry);
                if entries.len() > CHILD_LIMIT {
                    return Ok(None);
                }
            }
        }
        let started = Instant::now();
        let ordered: Vec<_> = entries.into_iter().collect();
        let children: Vec<_> = ordered
            .into_par_iter()
            .map_init(
                || (Vec::new(), Vec::new()),
                |buffers, (path, raw)| {
                    let comparison = compare_entries(
                        path,
                        raw.map(|entry| entry.map(|e| &e.info)),
                        raw.map(|entry| entry.map(|e| e.abs.as_path())),
                        active,
                        options,
                        buffers,
                        cancel,
                    )?;
                    Ok((path.to_owned(), comparison))
                },
            )
            .collect::<Result<_, FsError>>()?;
        for side in 0..active {
            if row.entries[side].is_some() {
                row.states[side] = Some(directory_state(
                    children.iter().map(|(_, result)| result.states[side]),
                ));
            }
        }
        Ok(Some(Self {
            rows: children,
            compare_time: started.elapsed(),
        }))
    }

    fn read_visible_files(
        walks: &[PendingWalk],
        options: &ScanOptions,
        page: &mut RootListing,
        cancel: Option<&AtomicBool>,
    ) -> Result<Option<Self>, FsError> {
        // Publish a bounded batch before traversing unrelated subtrees. Large
        // files retain the normal parallel comparison path.
        const FILE_LIMIT: usize = 16;
        // A flat directory that fits on one page goes straight to the final
        // comparison. In wide flat directories, confirm visible files before
        // building nodes for all the off-screen entries.
        if page.observed <= page.rows.len() && walks.iter().all(|walk| walk.dirs.is_empty()) {
            return Ok(None);
        }
        let mut bytes_left = 1024 * 1024;
        let mut batch = Vec::new();
        let started = Instant::now();
        for (index, row) in page.rows.iter().enumerate() {
            if !row.states[..walks.len()].contains(&None)
                || !row
                    .entries
                    .iter()
                    .flatten()
                    .all(|(_, kind)| *kind == EntryKind::File)
            {
                continue;
            }
            let name = &row.entries.iter().flatten().next().expect("present file").0;
            let key = if options.ignore_case {
                name.to_lowercase()
            } else {
                name.clone()
            };
            let raw: [_; MAX_ROOTS] =
                std::array::from_fn(|side| walks.get(side)?.walked.entries.get(&key));
            let size = raw
                .iter()
                .flatten()
                .fold(0u64, |sum, e| sum.saturating_add(e.info.size));
            if size <= bytes_left {
                bytes_left -= size;
                batch.push((index, key, raw));
                if batch.len() == FILE_LIMIT {
                    break;
                }
            }
        }
        if batch.is_empty() {
            return Ok(None);
        }
        let results: Vec<_> = batch
            .into_par_iter()
            .map_init(
                || (Vec::new(), Vec::new()),
                |buffers, (index, key, raw)| {
                    let result = compare_entries(
                        &key,
                        raw.map(|e| e.map(|r| &r.info)),
                        raw.map(|e| e.map(|r| r.abs.as_path())),
                        walks.len(),
                        options,
                        buffers,
                        cancel,
                    )?;
                    Ok((index, key, result))
                },
            )
            .collect::<Result<_, FsError>>()?;
        let mut rows = Vec::with_capacity(results.len());
        for (index, key, result) in results {
            for side in 0..walks.len() {
                page.rows[index].states[side] = Some(result.states[side]);
            }
            rows.push((key, result));
        }
        Ok(Some(Self {
            rows,
            compare_time: started.elapsed(),
        }))
    }

    fn install(self, nodes: &mut [Node]) -> Vec<std::ops::Range<usize>> {
        let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
        let mut next = 1;
        for (path, result) in self.rows {
            if nodes[next].path != path {
                next += nodes[next..]
                    .binary_search_by(|node| node.path.cmp(&path))
                    .expect("enumerated file");
            }
            let node = &mut nodes[next];
            node.states = result.states;
            node.error = result.error;
            if let Some(last) = ranges.last_mut()
                && last.end == next
            {
                last.end += 1;
            } else {
                ranges.push(next..next + 1);
            }
            next += 1;
        }
        ranges
    }
}

fn pending_root_rows(
    page: &RootListing,
    nodes: &[Node],
    active: usize,
    options: &ScanOptions,
) -> Vec<PendingRootRow> {
    let mut pending = Vec::new();
    for (index, row) in page.rows.iter().enumerate() {
        if row.states[..active].iter().all(Option::is_some) {
            continue;
        }
        let Some((name, _)) = row.entries.iter().flatten().next() else {
            continue;
        };
        let folded;
        let key = if options.ignore_case {
            folded = name.to_lowercase();
            &folded
        } else {
            name
        };
        let Ok(offset) = nodes[1..].binary_search_by(|n| n.path.cmp(key)) else {
            continue;
        };
        let id = offset + 1;
        let descendants = if let Some(&first) = nodes[id].children.first() {
            // IDs still follow lexical paths here. A sibling like "a.txt"
            // can lie between "a" and "a/child", but never inside "a/".
            let first = first as usize;
            let prefix = format!("{key}/");
            let count = nodes[first..].partition_point(|node| node.path.starts_with(&prefix));
            first..first + count
        } else {
            id + 1..id + 1
        };
        pending.push(PendingRootRow {
            row: index,
            node: id,
            descendants,
        });
    }
    pending.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.descendants.end));
    pending
}

impl PendingRootRow {
    fn publish(self, nodes: &mut [Node], page: &mut RootListing, active: usize) {
        for i in self.descendants.rev() {
            if nodes[i].is_dir {
                roll_up_states(nodes, i, active);
            }
        }
        if nodes[self.node].is_dir {
            roll_up_states(nodes, self.node, active);
        }
        for (side, state) in page.rows[self.row].states[..active].iter_mut().enumerate() {
            *state = Some(nodes[self.node].states[side]);
        }
    }
}

/// Scan and compare up to three roots. Missing data is reported as a partial scan.
pub fn scan(roots: &[PathBuf], options: &ScanOptions) -> Result<FolderScan, FsError> {
    scan_with_first_page(roots, options, None)
}

/// Scan without previews and stop at the next work boundary after cancellation.
pub fn scan_cancellable(
    roots: &[PathBuf],
    options: &ScanOptions,
    cancel: &AtomicBool,
) -> Result<FolderScan, FsError> {
    scan_roots(roots, options, None, false, Some(cancel))
}

/// Enumerate a bounded root page before opening descendants or comparing file contents.
/// The callback receives names, types and states decidable from directory metadata.
pub fn scan_with_first_page(
    roots: &[PathBuf],
    options: &ScanOptions,
    first_page: Option<(usize, &mut dyn FnMut(RootListing))>,
) -> Result<FolderScan, FsError> {
    scan_roots(roots, options, first_page, false, None)
}

/// Publish the opening page and, for large trees, updated pages as more comparisons
/// finish. These pages carry neither a session nor writable row IDs.
pub fn scan_with_root_updates(
    roots: &[PathBuf],
    options: &ScanOptions,
    limit: usize,
    publish: &mut dyn FnMut(RootListing),
) -> Result<FolderScan, FsError> {
    scan_roots(roots, options, Some((limit, publish)), true, None)
}

/// Publish read-only previews and stop at the next work boundary after cancellation.
/// A cancelled scan returns no usable scan or row IDs.
pub fn scan_with_cancellable_root_updates(
    roots: &[PathBuf],
    options: &ScanOptions,
    limit: usize,
    cancel: &AtomicBool,
    publish: &mut dyn FnMut(RootListing),
) -> Result<FolderScan, FsError> {
    scan_roots(roots, options, Some((limit, publish)), true, Some(cancel))
}

fn scan_roots(
    roots: &[PathBuf],
    options: &ScanOptions,
    mut first_page: Option<(usize, &mut dyn FnMut(RootListing))>,
    updates: bool,
    cancel: Option<&AtomicBool>,
) -> Result<FolderScan, FsError> {
    check_cancelled(cancel)?;
    if roots.is_empty() {
        return Err(FsError::NoRoots);
    }
    if roots.len() > MAX_ROOTS {
        return Err(FsError::TooManyRoots);
    }
    let started = Instant::now();
    let active = roots.len();
    let mut root_entries = std::array::from_fn(|_| None);
    let mut root_paths = std::array::from_fn(|_| None);
    for (side, root) in roots.iter().enumerate() {
        check_cancelled(cancel)?;
        let metadata = fs::metadata(root).map_err(|source| FsError::Read {
            path: root.clone(),
            source,
        })?;
        if !metadata.is_dir() {
            return Err(FsError::NotADirectory(root.clone()));
        }
        root_entries[side] = Some(entry_info(&metadata, EntryKind::Directory, None));
        root_paths[side] = Some(root.clone());
    }
    let mut excludes = Exclusions::default();
    for pattern in &options.excludes {
        check_cancelled(cancel)?;
        excludes.extend(pattern, options.ignore_case);
    }
    let walk_options = WalkOptions {
        ignore_case: options.ignore_case,
        ignore_symlinks: options.ignore_symlinks,
        max_entries: options.max_entries.min(default_max_entries()),
        excludes: &excludes,
    };
    let begin = |root: &PathBuf| {
        let mut walk = PendingWalk::default();
        walk.read_directory(root, "", root, walk_options, cancel)?;
        Ok(walk)
    };
    let mut opening = None;
    let mut early = EarlyComparisons::default();
    let walks: Vec<_> = if let Some((limit, publish)) = first_page.as_mut() {
        let mut pending = roots
            .par_iter()
            .map(begin)
            .collect::<Result<Vec<_>, FsError>>()?;
        let page = root_listing(&pending, *limit, options);
        if updates
            && page.complete
            && page
                .rows
                .iter()
                .any(|row| (0..active).any(|side| row.states[side].is_none()))
        {
            opening = Some(page.clone());
        }
        check_cancelled(cancel)?;
        publish(page);
        check_cancelled(cancel)?;
        if let Some(page) = opening.as_mut() {
            if let Some(directory) = EarlyComparisons::read_directory(
                &mut pending,
                roots,
                options,
                walk_options,
                page,
                cancel,
            )? {
                early = directory;
                publish(page.clone());
                check_cancelled(cancel)?;
            }
            if let Some(files) =
                EarlyComparisons::read_visible_files(&pending, options, page, cancel)?
            {
                early.compare_time += files.compare_time;
                early.rows.extend(files.rows);
                early.rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                publish(page.clone());
                check_cancelled(cancel)?;
            }
        }
        pending
            .into_par_iter()
            .zip(roots.par_iter())
            .map(|(walk, root)| walk.finish(root, walk_options, cancel))
            .collect()
    } else {
        roots
            .par_iter()
            .map(|root| begin(root)?.finish(root, walk_options, cancel))
            .collect()
    };
    let walked_at = Instant::now();
    let mut problems = Vec::new();
    let mut streams = Vec::with_capacity(active);
    let mut largest_root = 0;
    for walked in walks {
        let walked = walked?;
        if walked.recheck_preview {
            early.rows.clear();
        }
        for problem in walked.problems {
            report_problem(&mut problems, || problem);
        }
        largest_root = largest_root.max(walked.entries.len());
        streams.push(walked.entries.into_iter().peekable());
    }
    let mut nodes = Vec::with_capacity(largest_root + 1);
    let mut abs_paths = Vec::with_capacity(largest_root + 1);
    let mut dir_ids = std::collections::HashMap::new();
    nodes.push(Node {
        id: 0,
        parent: None,
        name: roots[0]
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path: String::new(),
        side_paths: None,
        is_dir: true,
        entries: root_entries,
        states: [FileState::Same; MAX_ROOTS],
        tree_states: None,
        children: Vec::new(),
        error: None,
    });
    abs_paths.push(root_paths);
    // Each walk already sorts by relative path. Consume equal heads together,
    // preserving lexical row IDs without building a second tree of every path.
    while let Some(first) = streams
        .iter_mut()
        .enumerate()
        .filter_map(|(side, stream)| stream.peek().map(|(path, _)| (side, path)))
        .min_by(|a, b| a.1.cmp(b.1))
        .map(|(side, _)| side)
    {
        check_cancelled(cancel)?;
        let (path, first_entry) = streams[first].next().expect("peeked entry");
        let mut slots: [Option<RawEntry>; MAX_ROOTS] = Default::default();
        slots[first] = Some(first_entry);
        for (side, stream) in streams.iter_mut().enumerate().skip(first + 1) {
            slots[side] = stream
                .next_if(|(key, _)| *key == path)
                .map(|(_, entry)| entry);
        }
        // One side-only name should not double both full-size row arrays.
        if nodes.len() == nodes.capacity() {
            let remaining = 1 + streams.iter().map(ExactSizeIterator::len).sum::<usize>();
            let extra = remaining.min(nodes.len());
            nodes.reserve_exact(extra);
            abs_paths.reserve_exact(extra);
        }
        let parent = path
            .rsplit_once('/')
            .and_then(|(prefix, _)| dir_ids.get(prefix).copied())
            .unwrap_or(0u32);
        let id = nodes.len() as u32;
        let mut entries = std::array::from_fn(|_| None);
        let mut paths = std::array::from_fn(|_| None);
        let mut name = None;
        let mut states = [FileState::Same; MAX_ROOTS];
        let mut is_dir = false;
        for (side, entry) in slots.into_iter().enumerate().take(active) {
            if let Some(entry) = entry {
                is_dir |= entry.info.kind == EntryKind::Directory;
                name = name.or(Some(entry.name));
                paths[side] = Some(entry.abs);
                entries[side] = Some(entry.info);
            } else {
                states[side] = FileState::Missing;
            }
        }
        nodes[parent as usize].children.push(id);
        if is_dir {
            dir_ids.insert(path.clone(), id);
        }
        nodes.push(Node {
            id,
            parent: Some(parent),
            name: name.unwrap_or_default(),
            path,
            side_paths: None,
            is_dir,
            entries,
            states,
            tree_states: None,
            children: Vec::new(),
            error: None,
        });
        abs_paths.push(paths);
    }
    drop(dir_ids);
    let early_time = early.compare_time;
    let completed = early.install(&mut nodes);
    let built_at = Instant::now();
    let compare = |nodes: &mut [Node], start: usize, end: usize| -> Result<(), FsError> {
        let mut run = |range: std::ops::Range<usize>| {
            nodes[range.clone()]
                .par_iter_mut()
                .zip(abs_paths[range].par_iter())
                .try_for_each_init(
                    || (Vec::new(), Vec::new()),
                    |buffers, (node, paths)| {
                        let result = compare_entries(
                            &node.path,
                            node.entries.each_ref().map(Option::as_ref),
                            paths.each_ref().map(Option::as_deref),
                            active,
                            options,
                            buffers,
                            cancel,
                        )?;
                        node.states = result.states;
                        node.error = result.error;
                        Ok(())
                    },
                )
        };
        let mut cursor = start;
        for skip in &completed {
            if skip.start >= end {
                break;
            }
            if cursor < skip.start {
                run(cursor..skip.start)?;
            }
            cursor = cursor.max(skip.end);
        }
        if cursor < end {
            run(cursor..end)?;
        }
        Ok(())
    };
    let mut start = 1;
    if problems.is_empty()
        && let Some(mut page) = opening
        && let Some((_, publish)) = first_page
    {
        let mut pending = pending_root_rows(&page, &nodes, active, options);
        let mut batch = if completed.is_empty() { 1usize } else { 512 };
        while let Some(next) = pending.last() {
            let end = next.descendants.end.max(start + batch);
            if end >= nodes.len() || (batch >= 512 && nodes.len() - end < 512) {
                break;
            }
            compare(&mut nodes, start, end)?;
            start = end;
            while pending
                .last()
                .is_some_and(|entry| entry.descendants.end <= end)
            {
                pending
                    .pop()
                    .unwrap()
                    .publish(&mut nodes, &mut page, active);
            }
            check_cancelled(cancel)?;
            publish(page.clone());
            // Deliver the first result immediately, then coalesce later ones.
            batch = (batch * 2).max(512);
        }
    }
    let len = nodes.len();
    compare(&mut nodes, start, len)?;
    check_cancelled(cancel)?;
    let compared_at = Instant::now();
    for index in (0..nodes.len()).rev() {
        if !nodes[index].is_dir {
            continue;
        }
        roll_up_states(&mut nodes, index, active);
        let node = &nodes[index];
        let mask = node
            .children
            .iter()
            .fold(node.state_mask(active), |bits, &id| {
                let child = &nodes[id as usize];
                bits | child
                    .tree_states
                    .unwrap_or_else(|| child.state_mask(active))
            });
        nodes[index].tree_states = Some(mask);
    }
    order_children(&mut nodes, options.ignore_case);
    let mut counts = FolderCounts::default();
    let mut files = Vec::new();
    let mut differing = Vec::new();
    for node in &nodes[1..] {
        let states = &node.states[..active];
        if states.contains(&FileState::Error) && node.error.is_some() {
            counts.errors += 1;
            report_problem(&mut problems, || node.error.clone().unwrap());
        }
        if states.contains(&FileState::TypeConflict) {
            counts.type_conflicts += 1;
        }
        if node.in_flat_list() {
            files.push(node.id);
        }
        if node.is_dir {
            counts.dirs += 1;
            continue;
        }
        counts.files += 1;
        if states.contains(&FileState::Error) || states.contains(&FileState::TypeConflict) {
            continue;
        }
        if states.contains(&FileState::Modified) {
            counts.modified += 1;
            if node.regular_file_sides().nth(1).is_some() {
                counts.comparable_modified += 1;
            }
            differing.push(node.id);
        } else if states.contains(&FileState::New) {
            counts.new += 1;
        } else if states.contains(&FileState::Missing) {
            counts.missing += 1;
        } else {
            counts.same += 1;
        }
    }
    check_cancelled(cancel)?;
    let finished = Instant::now();
    Ok(FolderScan {
        ignore_case: options.ignore_case,
        root: 0,
        nodes,
        counts,
        problems,
        abs_paths,
        files,
        differing,
        elapsed_ms: (finished - started).as_millis() as u64,
        timings: ScanTimings {
            walk: walked_at - started - early_time,
            build: built_at - walked_at,
            compare: compared_at - built_at + early_time,
            index: finished - compared_at,
        },
    })
}

fn order_children(nodes: &mut [Node], ignore_case: bool) {
    for parent in 0..nodes.len() {
        if nodes[parent].children.len() < 2 {
            continue;
        }
        let mut children = std::mem::take(&mut nodes[parent].children);
        let order = |&id: &u32| {
            let child = &nodes[id as usize];
            let folded = if ignore_case {
                Cow::Borrowed(child.path.rsplit('/').next().expect("child name"))
            } else {
                match_case(&child.name, true)
            };
            (!child.is_dir, folded, id)
        };
        // The union appends children by path. Most siblings are already in
        // display order, and only a sibling list needing changes gets sort keys.
        if !children.iter().map(&order).is_sorted() {
            children.sort_by_cached_key(order);
        }
        nodes[parent].children = children;
    }
}

const COPY_BUFFER: usize = 64 * 1024;

/// A confirmed regular file's byte length and raw SHA-256.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CopyFingerprint {
    /// Number of bytes in the file.
    pub bytes: u64,
    /// Digest of the raw contents.
    pub sha256: [u8; 32],
}

/// A source entry captured before a confirmed copy starts.
pub enum CopySource {
    /// Regular file with the exact contents to be copied.
    File(CopyFingerprint),
    /// Directory with the exact entries approved for traversal.
    Directory(Vec<OsString>),
}

/// An existing destination captured by the overwrite check.
pub struct CopyTarget {
    /// Filesystem identity of the approved entry, when available.
    pub identity: Option<EntryIdentity>,
    /// Actual destination basename, including its on-disk spelling.
    pub name: OsString,
    /// File contents, or no fingerprint for a directory.
    pub file: Option<CopyFingerprint>,
}

/// Entries and bytes approved for a folder copy. Keys are actual source paths.
#[derive(Default)]
pub struct CopyPlan {
    /// All source entries in the selected subtree.
    pub sources: HashMap<PathBuf, CopySource>,
    /// Existing destinations. A missing key requires exclusive creation.
    pub targets: HashMap<PathBuf, CopyTarget>,
}

/// Read the raw fingerprint of a file whose length has already been recorded.
pub fn copy_fingerprint(
    input: &mut fs::File,
    bytes: u64,
    buffer: &mut [u8; COPY_BUFFER],
) -> io::Result<CopyFingerprint> {
    hash_copy(input, &mut io::sink(), bytes, buffer)
}

fn hash_copy(
    input: &mut fs::File,
    output: &mut impl Write,
    expected: u64,
    buffer: &mut [u8; COPY_BUFFER],
) -> io::Result<CopyFingerprint> {
    let mut digest = Sha256::new();
    let mut bytes = 0;
    let mut input = input.take(expected.saturating_add(1));
    loop {
        let count = match input.read(buffer) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            break;
        }
        bytes += count as u64;
        if bytes > expected {
            break;
        }
        let chunk = &buffer[..count];
        output.write_all(chunk)?;
        digest.update(chunk);
    }
    if bytes != expected {
        return Err(io::Error::other("file length changed while reading"));
    }
    Ok(CopyFingerprint {
        bytes,
        sha256: digest.finalize().into(),
    })
}

/// Copy a file or directory tree from `from` to `to`, creating parents.
pub fn copy_path(from: &Path, to: &Path) -> Result<(), FsError> {
    check_copy_overlap(from, to)?;
    copy_entry(from, to, None, &mut [0; COPY_BUFFER])
}

/// Copy confirmed entries within the original roots. Check the streamed
/// source bytes and recheck each file destination after staging its replacement.
pub fn copy_confirmed_path(
    from: &Path,
    to: &Path,
    source_root: &Path,
    target_root: &Path,
    plan: &CopyPlan,
) -> Result<(), FsError> {
    check_write_path(source_root, from)?;
    check_write_path(target_root, to)?;
    check_copy_overlap(from, to)?;
    copy_entry(
        from,
        to,
        Some(ConfirmedCopy {
            source_root,
            target_root,
            plan,
        }),
        &mut [0; COPY_BUFFER],
    )
}

#[derive(Clone, Copy)]
struct ConfirmedCopy<'a> {
    source_root: &'a Path,
    target_root: &'a Path,
    plan: &'a CopyPlan,
}

fn check_copy_overlap(from: &Path, to: &Path) -> Result<(), FsError> {
    let source = from.canonicalize().map_err(|source| FsError::Read {
        path: from.to_owned(),
        source,
    })?;
    let mut ancestor = to;
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
    }
    let canonical = ancestor.canonicalize().map_err(|source| FsError::Read {
        path: ancestor.to_owned(),
        source,
    })?;
    let destination = if ancestor == Path::new(".") && !to.starts_with(ancestor) {
        canonical.join(to)
    } else {
        canonical.join(to.strip_prefix(ancestor).unwrap_or(Path::new("")))
    };
    if destination.starts_with(&source) || source.starts_with(&destination) {
        return Err(FsError::Unsafe(to.to_owned()));
    }
    Ok(())
}

fn copy_entry(
    from: &Path,
    to: &Path,
    confirmed: Option<ConfirmedCopy<'_>>,
    buffer: &mut [u8; COPY_BUFFER],
) -> Result<(), FsError> {
    let approved_source = if let Some(copy) = confirmed {
        check_write_path(copy.source_root, from)?;
        check_write_path(copy.target_root, to)?;
        Some(
            copy.plan
                .sources
                .get(from)
                .ok_or_else(|| FsError::CopyChanged(from.to_owned()))?,
        )
    } else {
        None
    };
    let approved_target = confirmed.and_then(|copy| copy.plan.targets.get(from));
    let metadata = std::fs::symlink_metadata(from).map_err(|source| FsError::Read {
        path: from.to_path_buf(),
        source,
    })?;
    let target = fs::symlink_metadata(to);
    if is_link(&metadata) || target.as_ref().is_ok_and(is_link) {
        return Err(FsError::Unsafe(to.to_owned()));
    }
    if approved_source.is_some_and(|source| {
        matches!(source, CopySource::Directory(_)) != metadata.is_dir()
            || matches!(source, CopySource::File(_)) != metadata.is_file()
    }) {
        return Err(FsError::CopyChanged(from.to_owned()));
    }
    let write_err = |source| FsError::Write {
        path: to.to_owned(),
        source,
    };
    if let Some(approved) = approved_target {
        let target = target.map_err(write_err)?;
        if target.is_dir() != approved.file.is_none()
            || target.is_file() != approved.file.is_some()
            || metadata.is_dir() != target.is_dir()
            || (target.is_dir()
                && EntryIdentity::for_copy_target(to, None).map_err(write_err)?
                    != approved.identity)
        {
            return Err(FsError::CopyChanged(to.to_owned()));
        }
    } else if confirmed.is_some() && target.is_ok() {
        return Err(FsError::CopyChanged(to.to_owned()));
    }
    let parent = to
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if metadata.is_dir() {
        match confirmed {
            Some(_) if approved_target.is_some() => {}
            Some(_) => {
                fs::create_dir_all(parent).map_err(write_err)?;
                fs::create_dir(to).map_err(write_err)?;
            }
            None => fs::create_dir_all(to).map_err(write_err)?,
        }
        if let Some(CopySource::Directory(children)) = approved_source {
            let copy = confirmed.expect("source entry belongs to a confirmed copy");
            for name in children {
                let child = from.join(name);
                let target_name = copy
                    .plan
                    .targets
                    .get(&child)
                    .map_or(name, |target| &target.name);
                copy_entry(&child, &to.join(target_name), confirmed, buffer)?;
            }
            return Ok(());
        }
        let entries = std::fs::read_dir(from).map_err(|source| FsError::Read {
            path: from.to_path_buf(),
            source,
        })?;
        for entry in entries {
            let entry = entry.map_err(|source| FsError::Read {
                path: from.to_path_buf(),
                source,
            })?;
            copy_entry(&entry.path(), &to.join(entry.file_name()), None, buffer)?;
        }
        return Ok(());
    }
    if !metadata.is_file() {
        return Err(FsError::Unsafe(from.to_owned()));
    }
    fs::create_dir_all(parent).map_err(write_err)?;
    if let Some(copy) = confirmed {
        check_write_path(copy.target_root, to)?;
    }
    let mut output = tempfile::NamedTempFile::new_in(parent).map_err(write_err)?;
    let mut input = fs::File::open(from).map_err(|source| FsError::Read {
        path: from.to_owned(),
        source,
    })?;
    if let Some(CopySource::File(approved)) = approved_source {
        let actual =
            hash_copy(&mut input, &mut output, approved.bytes, buffer).map_err(write_err)?;
        if actual != *approved {
            return Err(FsError::CopyChanged(from.to_owned()));
        }
    } else {
        io::copy(&mut input, &mut output).map_err(write_err)?;
    }
    output
        .as_file()
        .set_permissions(metadata.permissions())
        .map_err(write_err)?;
    replace_copy(output, from, to, confirmed, buffer)
}

fn replace_copy(
    output: tempfile::NamedTempFile,
    from: &Path,
    to: &Path,
    confirmed: Option<ConfirmedCopy<'_>>,
    buffer: &mut [u8; COPY_BUFFER],
) -> Result<(), FsError> {
    let overwrite = if let Some(copy) = confirmed {
        let expected = copy.plan.targets.get(from);
        check_write_path(copy.target_root, to)?;
        let checked_target = if let Some(approved) = expected {
            let Some(fingerprint) = approved.file else {
                return Err(FsError::CopyChanged(to.to_owned()));
            };
            let io_err = |source| FsError::Read {
                path: to.to_owned(),
                source,
            };
            let current = fs::File::open(to).map_err(io_err)?;
            let metadata = current.metadata().map_err(io_err)?;
            if !metadata.is_file()
                || metadata.len() != fingerprint.bytes
                || EntryIdentity::for_copy_target(to, Some(&current)).map_err(io_err)?
                    != approved.identity
            {
                return Err(FsError::CopyChanged(to.to_owned()));
            }
            let mut current = same_file::Handle::from_file(current).map_err(io_err)?;
            let matches = copy_fingerprint(current.as_file_mut(), fingerprint.bytes, buffer)
                .is_ok_and(|actual| actual == fingerprint);
            if !matches {
                return Err(FsError::CopyChanged(to.to_owned()));
            }
            Some((current, metadata))
        } else {
            None
        };
        check_write_path(copy.source_root, from)?;
        check_write_path(copy.target_root, to)?;
        let bound = if expected.is_some() {
            to
        } else {
            to.parent().ok_or_else(|| FsError::Unsafe(to.to_owned()))?
        };
        if bound.canonicalize().ok().as_deref() != Some(bound) {
            return Err(FsError::CopyChanged(to.to_owned()));
        }
        if let Some((checked, before)) = checked_target {
            check_copied_file_binding(to, &checked, &before)?;
        }
        expected.is_some()
    } else {
        true
    };
    let result = if overwrite {
        output.persist(to)
    } else {
        output.persist_noclobber(to)
    };
    result.map_err(|err| FsError::Write {
        path: to.to_owned(),
        source: err.error,
    })?;
    Ok(())
}

fn check_copied_file_binding(
    path: &Path,
    checked: &same_file::Handle,
    before: &fs::Metadata,
) -> Result<(), FsError> {
    // The path can be replaced while the digest is read from an open handle.
    let changed = |_| FsError::CopyChanged(path.to_owned());
    let named = same_file::Handle::from_path(path).map_err(changed)?;
    let after = named.as_file().metadata().map_err(changed)?;
    if *checked != named
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
    {
        return Err(FsError::CopyChanged(path.to_owned()));
    }
    Ok(())
}

/// Check that a scanned path is still inside the original root and that none
/// of its components has become a link. Missing trailing components are allowed.
pub fn check_write_path(root: &Path, path: &Path) -> Result<(), FsError> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| FsError::Unsafe(path.to_owned()))?;
    if relative.as_os_str().is_empty() || root.canonicalize().ok().as_deref() != Some(root) {
        return Err(FsError::Unsafe(path.to_owned()));
    }
    let mut current = root.to_owned();
    for part in relative.components() {
        let std::path::Component::Normal(part) = part else {
            return Err(FsError::Unsafe(path.to_owned()));
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if is_link(&meta) => return Err(FsError::Unsafe(current)),
            Ok(_) => {
                // A case-insensitive APFS lookup can still resolve a name that
                // changed after the user confirmed the displayed destination.
                #[cfg(target_os = "macos")]
                {
                    let parent = current.parent().expect("normal component has a parent");
                    let entries = fs::read_dir(parent).map_err(|source| FsError::Read {
                        path: parent.to_owned(),
                        source,
                    })?;
                    let mut found = false;
                    for entry in entries {
                        let entry = entry.map_err(|source| FsError::Read {
                            path: parent.to_owned(),
                            source,
                        })?;
                        if entry.file_name() == part {
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        return Err(FsError::Unsafe(current));
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(FsError::Read {
                    path: current,
                    source,
                });
            }
        }
    }
    Ok(())
}

/// Move a file or directory to the platform trash.
pub fn trash_path(path: &Path) -> Result<(), FsError> {
    trash_entry(path, None)
}

/// Recheck the identity of the entry immediately before asking the trash service to move it.
pub fn trash_confirmed_path(path: &Path, expected: EntryIdentity) -> Result<(), FsError> {
    trash_entry(path, Some(expected))
}

fn trash_entry(path: &Path, expected: Option<EntryIdentity>) -> Result<(), FsError> {
    #[cfg(windows)]
    let windows_target = windows_trash_target(path)?;
    #[cfg(windows)]
    let target = windows_target.as_path();
    #[cfg(not(windows))]
    let target = path;
    if let Some(expected) = expected {
        let current = EntryIdentity::at(target).map_err(|source| FsError::Read {
            path: path.to_owned(),
            source,
        })?;
        if current != expected {
            return Err(FsError::Trash {
                path: path.to_owned(),
                message: "the entry changed after confirmation".into(),
            });
        }
    }
    #[cfg(windows)]
    let result = recycle_windows::recycle(target);
    #[cfg(not(windows))]
    let result = trash::delete(target).map_err(|err| err.to_string());
    result.map_err(|message| FsError::Trash {
        path: path.to_owned(),
        message,
    })
}

#[cfg(windows)]
fn windows_trash_target(path: &Path) -> Result<PathBuf, FsError> {
    let unsupported = || FsError::Trash {
        path: path.to_owned(),
        message: "the Windows Recycle Bin cannot safely identify this exact path".into(),
    };
    let Some((name, parent)) = path.file_name().zip(path.parent()) else {
        return Err(unsupported());
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    // Resolve the containing directory while preserving the final entry.
    // The Shell parses a non-verbatim name and could target a sibling
    // when that spelling changes the original path.
    let target = parent
        .canonicalize()
        .map_err(|source| FsError::Read {
            path: parent.to_owned(),
            source,
        })?
        .join(name);
    if target
        .to_str()
        .and_then(ccmp_io::ordinary_windows_path)
        .is_none()
    {
        return Err(unsupported());
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_trash_target_preserves_literal_siblings_and_ancestors() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ordinary = root.join("entry");
        let with_dot = root.join("entry.");
        let with_space = root.join("entry ");
        let directory = root.join("directory.");
        fs::create_dir(&directory).unwrap();
        let in_directory = directory.join("child.txt");
        for file in [&ordinary, &with_dot, &with_space, &in_directory] {
            fs::write(file, file.file_name().unwrap().to_str().unwrap()).unwrap();
        }
        assert_eq!(windows_trash_target(&ordinary).unwrap(), ordinary);
        for file in [&with_dot, &with_space, &in_directory] {
            assert!(matches!(
                windows_trash_target(file),
                Err(FsError::Trash { .. })
            ));
            assert_eq!(
                fs::read(file).unwrap(),
                file.file_name().unwrap().to_str().unwrap().as_bytes()
            );
            fs::remove_file(file).unwrap();
        }
        assert_eq!(fs::read(ordinary).unwrap(), b"entry");
        fs::remove_dir(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the Windows Recycle Bin on the test volume"]
    fn windows_recycles_and_restores_only_the_confirmed_entries() {
        let temp = tempfile::Builder::new()
            .prefix("ccmp-recycle-proof-")
            .tempdir()
            .unwrap();
        let root = temp.path().canonicalize().unwrap();
        let file = root.join("待回收 🧪.txt");
        let directory = root.join("待回收目录 🧪");
        let sibling = root.join("保留.txt");
        let nested = directory.join("child.txt");
        fs::write(&file, b"test file").unwrap();
        fs::create_dir(&directory).unwrap();
        fs::write(&nested, b"test child").unwrap();
        fs::write(&sibling, b"keep").unwrap();

        for target in [&file, &directory] {
            let identity = EntryIdentity::at(target).unwrap();
            trash_confirmed_path(target, identity).unwrap();
            assert!(!target.exists());
            assert_eq!(fs::read(&sibling).unwrap(), b"keep");
            let mut items: Vec<_> = trash::os_limited::list()
                .unwrap()
                .into_iter()
                .filter(|item| {
                    Some(item.name.as_os_str()) == target.file_name()
                        && item.original_parent.canonicalize().ok().as_ref() == Some(&root)
                })
                .collect();
            assert_eq!(items.len(), 1);
            trash::os_limited::restore_all(items.drain(..)).unwrap();
        }
        assert_eq!(fs::read(file).unwrap(), b"test file");
        assert_eq!(fs::read(nested).unwrap(), b"test child");
        assert_eq!(fs::read(sibling).unwrap(), b"keep");
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn confirmed_trash_never_moves_a_replaced_path() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("item");
        let detached = tmp.path().join("original");
        fs::write(&path, b"same bytes").unwrap();
        let identity = EntryIdentity::at(&path).unwrap();
        fs::rename(&path, &detached).unwrap();
        fs::write(&path, b"same bytes").unwrap();
        assert_ne!(EntryIdentity::at(&path).unwrap(), identity);

        let error = trash_confirmed_path(&path, identity).unwrap_err();
        assert!(error.to_string().contains("changed after confirmation"));
        assert_eq!(fs::read(path).unwrap(), b"same bytes");
        assert_eq!(fs::read(detached).unwrap(), b"same bytes");
    }

    fn approved_file(path: &Path) -> CopyFingerprint {
        let mut file = fs::File::open(path).unwrap();
        let bytes = file.metadata().unwrap().len();
        copy_fingerprint(&mut file, bytes, &mut [0; COPY_BUFFER]).unwrap()
    }

    #[test]
    fn confirmed_copy_keeps_a_file_or_directory_that_appeared_late() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let source = root.join("source");
        let destination = root.join("destination");
        fs::write(&source, b"incoming").unwrap();
        fs::write(&destination, b"concurrent edit").unwrap();
        let mut plan = CopyPlan::default();
        plan.sources
            .insert(source.clone(), CopySource::File(approved_file(&source)));
        assert!(copy_confirmed_path(&source, &destination, &root, &root, &plan).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"concurrent edit");

        let directory = root.join("tree");
        let target = root.join("new tree");
        fs::create_dir(&directory).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(directory.join("incoming.txt"), b"incoming").unwrap();
        fs::write(target.join("local.txt"), b"created while copying").unwrap();
        let incoming = directory.join("incoming.txt");
        plan.sources.insert(
            directory.clone(),
            CopySource::Directory(vec!["incoming.txt".into()]),
        );
        plan.sources
            .insert(incoming.clone(), CopySource::File(approved_file(&incoming)));
        assert!(copy_confirmed_path(&directory, &target, &root, &root, &plan).is_err());
        assert!(!target.join("incoming.txt").exists());
        assert_eq!(
            fs::read(target.join("local.txt")).unwrap(),
            b"created while copying"
        );
    }

    #[test]
    fn confirmed_copy_rechecks_existing_bytes_after_staging() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let source = root.join("source");
        let target = root.join("target");
        fs::write(&source, b"replacement").unwrap();
        fs::write(&target, b"first edit").unwrap();
        let mut plan = CopyPlan::default();
        plan.sources
            .insert(source.clone(), CopySource::File(approved_file(&source)));
        plan.targets.insert(
            source.clone(),
            CopyTarget {
                name: "target".into(),
                file: Some(approved_file(&target)),
                identity: EntryIdentity::for_copy_target(&target, None).unwrap(),
            },
        );

        let mut temp = tempfile::NamedTempFile::new_in(&root).unwrap();
        temp.write_all(b"replacement").unwrap();
        let staged_path = temp.path().to_owned();
        fs::write(&target, b"later edit").unwrap();
        let copy = ConfirmedCopy {
            source_root: &root,
            target_root: &root,
            plan: &plan,
        };
        let error = replace_copy(temp, &source, &target, Some(copy), &mut [0; COPY_BUFFER]);
        assert!(matches!(error, Err(FsError::CopyChanged(path)) if path == target));
        assert_eq!(fs::read(&target).unwrap(), b"later edit");
        assert!(!staged_path.exists());

        plan.targets.get_mut(&source).unwrap().file = Some(approved_file(&target));
        let previous = root.join("detached");
        fs::rename(&target, &previous).unwrap();
        fs::write(&target, b"later edit").unwrap();
        if plan.targets[&source].identity.is_some() {
            assert!(matches!(
                copy_confirmed_path(&source, &target, &root, &root, &plan),
                Err(FsError::CopyChanged(path)) if path == target
            ));
            assert_eq!(fs::read(&target).unwrap(), b"later edit");
        }
        plan.targets.get_mut(&source).unwrap().identity =
            EntryIdentity::for_copy_target(&target, None).unwrap();
        copy_confirmed_path(&source, &target, &root, &root, &plan).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"replacement");
    }

    #[test]
    fn confirmed_copy_rejects_a_path_replaced_while_its_handle_was_open() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        fs::write(&target, b"original").unwrap();
        let handle = same_file::Handle::from_path(&target).unwrap();
        let metadata = handle.as_file().metadata().unwrap();
        let original = tmp.path().join("previous");
        fs::rename(&target, &original).unwrap();
        fs::write(&target, b"original").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .unwrap()
            .set_modified(metadata.modified().unwrap())
            .unwrap();
        let error = check_copied_file_binding(&target, &handle, &metadata);
        assert!(matches!(error, Err(FsError::CopyChanged(path)) if path == target));
        assert_eq!(fs::read(original).unwrap(), b"original");
        assert_eq!(fs::read(&target).unwrap(), b"original");
    }

    #[test]
    fn confirmed_copy_uses_the_approved_tree_and_checks_streamed_source_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let source = root.join("source");
        let target = root.join("target");
        fs::create_dir(&source).unwrap();
        let entry = source.join("approved");
        fs::write(&entry, b"approved").unwrap();
        let mut plan = CopyPlan::default();
        plan.sources.insert(
            source.clone(),
            CopySource::Directory(vec!["approved".into()]),
        );
        plan.sources
            .insert(entry.clone(), CopySource::File(approved_file(&entry)));
        fs::write(source.join("added"), b"created after confirmation").unwrap();
        copy_confirmed_path(&source, &target, &root, &root, &plan).unwrap();
        let output = target.join("approved");
        assert_eq!(fs::read(&output).unwrap(), b"approved");
        assert!(!target.join("added").exists());

        plan.targets.insert(
            source.clone(),
            CopyTarget {
                name: "target".into(),
                file: None,
                identity: EntryIdentity::for_copy_target(&target, None).unwrap(),
            },
        );
        plan.targets.insert(
            entry.clone(),
            CopyTarget {
                name: "approved".into(),
                file: Some(approved_file(&output)),
                identity: EntryIdentity::for_copy_target(&output, None).unwrap(),
            },
        );
        fs::write(&entry, b"replaced").unwrap();
        let error = copy_confirmed_path(&source, &target, &root, &root, &plan);
        assert!(matches!(error, Err(FsError::CopyChanged(path)) if path == entry));
        assert_eq!(fs::read(&output).unwrap(), b"approved");
    }

    #[test]
    fn streamed_comparisons_share_small_buffers_and_check_remaining_peers() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b, c] = ["base", "left", "right"].map(|name| dir.path().join(name));
        let mut buffers = (Vec::new(), Vec::new());
        for size in [
            1,
            BUFFER_SIZE - 1,
            BUFFER_SIZE,
            BUFFER_SIZE + 1,
            2 * BUFFER_SIZE,
        ] {
            let bytes = vec![17u8; size];
            for path in [&a, &b, &c] {
                fs::write(path, &bytes).unwrap();
            }
            let compare = |buffers: &mut _| {
                chunked_equal(&a, [Some(&b), Some(&c)], size as u64, buffers, None)
            };
            assert!(compare(&mut buffers).unwrap());
            assert_eq!(buffers.0.len(), (size + 1).min(BUFFER_SIZE));
            let mut changed = bytes.clone();
            changed[size - 1] ^= 1;
            fs::write(&c, &changed).unwrap();
            assert!(!compare(&mut buffers).unwrap());
            assert!(chunked_equal(&a, [None, Some(&b)], size as u64, &mut buffers, None).unwrap());
            changed = bytes;
            changed.push(18);
            fs::write(&c, &changed).unwrap();
            assert!(matches!(compare(&mut buffers), Err(FsError::Read { path, .. }) if path == c));
            assert!(matches!(
                chunked_equal(&a, [None, Some(&c)], size as u64, &mut buffers, None),
                Err(FsError::Read { path, .. }) if path == c
            ));
        }

        let size = 2 * BUFFER_SIZE;
        fs::write(&b, vec![18; size]).unwrap(); // differs in the first block
        fs::write(&c, vec![17; BUFFER_SIZE]).unwrap(); // fails in the next one
        let compare =
            |buffers: &mut _| chunked_equal(&a, [Some(&b), Some(&c)], size as u64, buffers, None);
        assert!(matches!(compare(&mut buffers), Err(FsError::Read { path, .. }) if path == c));
        fs::write(&a, vec![17; 1]).unwrap();
        assert!(matches!(compare(&mut buffers), Err(FsError::Read { path, .. }) if path == a));
    }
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
    fn cancelled_root_updates_stop_at_the_preview_and_leave_the_next_scan_usable() {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for (root, contents) in roots.iter().zip(["one", "two"]) {
            write(&root.join("same-length.txt"), contents);
            write(&root.join("subdir/shared.txt"), "shared");
        }
        let cancel = AtomicBool::new(false);
        let mut pages = 0;
        let result = scan_with_cancellable_root_updates(
            &roots,
            &ScanOptions::default(),
            256,
            &cancel,
            &mut |_| {
                pages += 1;
                cancel.store(true, Ordering::Relaxed);
            },
        );
        assert!(matches!(result, Err(FsError::Cancelled)));
        assert_eq!(pages, 1);

        let result = scan_with_cancellable_root_updates(
            &roots,
            &ScanOptions::default(),
            256,
            &cancel,
            &mut |_| panic!("a pre-cancelled scan published a listing"),
        );
        assert!(matches!(result, Err(FsError::Cancelled)));
        let scan = scan(&roots, &ScanOptions::default()).unwrap();
        assert_eq!(scan.counts.modified, 1);
        assert!(scan.problems.is_empty());
    }

    #[test]
    fn root_listing_precedes_descent_and_comparison_and_matches_final_order() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|side| tmp.path().join(side));
        for root in &roots {
            write(&root.join("nested/before"), "one");
        }
        write(&roots[0].join("A"), "left");
        write(&roots[1].join("a/child"), "dir");
        write(&roots[2].join("b"), "third");
        write(&roots[1].join("root.txt"), "one");
        write(&roots[2].join("root.txt"), "one");
        write(&roots[1].join("ignored.bak"), "filtered");
        let options = ScanOptions {
            ignore_case: true,
            excludes: vec!["*.bak".into()],
            ..Default::default()
        };
        let mut calls = 0;
        let scan = scan_with_first_page(
            &roots,
            &options,
            Some((3, &mut |page| {
                calls += 1;
                assert_eq!(page.observed, 4);
                assert_eq!(page.rows.len(), 3);
                assert_eq!(
                    page.rows[0].entries,
                    [
                        Some(("A".into(), EntryKind::File)),
                        Some(("a".into(), EntryKind::Directory)),
                        None
                    ]
                );
                assert!(
                    page.rows[1]
                        .entries
                        .iter()
                        .all(|e| e.as_ref().unwrap().0 == "nested")
                );
                assert_eq!(
                    page.rows[2].entries,
                    [None, None, Some(("b".into(), EntryKind::File))]
                );
                write(&roots[2].join("nested/after"), "late");
                write(&roots[2].join("root.txt"), "two");
            })),
        )
        .unwrap();
        assert_eq!(calls, 1);
        let children: Vec<_> = scan
            .children(scan.root)
            .iter()
            .map(|&id| scan.node(id).unwrap().name.as_str())
            .collect();
        assert_eq!(children, ["A", "nested", "b", "root.txt"]);
        assert_eq!(node(&scan, "root.txt").states[2], FileState::Modified);
        assert_eq!(node(&scan, "nested/after").states[2], FileState::New);
        assert!(scan.problems.is_empty());
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn root_preview_does_not_follow_a_replaced_child_directory() {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for root in &roots {
            write(&root.join("child/same.txt"), "original");
        }
        let outside = temp.path().join("outside");
        write(&outside.join("outside-only.txt"), "outside");
        let retired = temp.path().join("retired");
        let left_child = roots[0].join("child");
        let mut replaced = false;
        let scan = scan_with_root_updates(&roots, &ScanOptions::default(), 256, &mut |page| {
            if replaced {
                return;
            }
            assert!(page.complete);
            assert_eq!(
                page.rows[0].entries[0].as_ref().unwrap().1,
                EntryKind::Directory
            );
            fs::rename(&left_child, &retired).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&outside, &left_child).unwrap();
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let result = std::process::Command::new("cmd.exe")
                    .current_dir(&roots[0])
                    .args(["/d", "/c", "mklink", "/J", "child", "..\\outside"])
                    .creation_flags(0x0800_0000)
                    .output()
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
            replaced = true;
        })
        .unwrap();
        assert!(replaced);
        assert!(scan.problems.iter().any(|error| error.contains("child")));
        assert!(
            !scan
                .nodes
                .iter()
                .any(|node| node.name == "outside-only.txt")
        );
        assert_eq!(node(&scan, "child/same.txt").states[0], FileState::Missing);
        assert_eq!(fs::read(retired.join("same.txt")).unwrap(), b"original");
    }

    #[test]
    fn opening_pages_publish_only_proven_states_and_never_roll_up_a_partial_directory() {
        use FileState::*;
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["L", "M", "R"].map(|side| tmp.path().join(side));
        for root in &roots {
            write(&root.join("a/child"), "a");
            write(&root.join("equal"), "x");
            write(&root.join("empty"), "");
            write(&root.join("size"), "x");
            write(&root.join("z/9999"), "x");
        }
        write(&roots[1].join("size"), "longer");
        write(&roots[2].join("size"), "longer");
        write(&roots[1].join("a/child"), "b");
        write(&roots[0].join("one"), "only");
        write(&roots[1].join("kind"), "file");
        write(&roots[2].join("kind/inside"), "dir");
        for i in 0..1050 {
            write(&roots[0].join(format!("z/{i:04}")), "x");
        }
        let mut pages = Vec::new();
        let scan = scan_with_root_updates(&roots, &ScanOptions::default(), 256, &mut |page| {
            if pages.len() == 2 {
                write(&roots[0].join("z/after-file-preview"), "late");
            }
            pages.push(page);
        })
        .unwrap();
        assert_eq!(pages.len(), 3);
        assert_eq!(node(&scan, "z/after-file-preview").states[0], New);
        let states = |page: &RootListing, name: &str| {
            page.rows
                .iter()
                .find(|row| row.entries.iter().flatten().any(|(n, _)| n == name))
                .unwrap()
                .states
        };
        assert_eq!(
            states(&pages[0], "one"),
            [Some(New), Some(Missing), Some(Missing)]
        );
        assert_eq!(
            states(&pages[0], "kind"),
            [Some(Missing), Some(TypeConflict), Some(TypeConflict)]
        );
        assert_eq!(states(&pages[0], "size"), [Some(Modified); 3]);
        assert_eq!(states(&pages[0], "empty"), [Some(Same); 3]);
        assert_eq!(states(&pages[0], "equal"), [None; 3]);
        assert_eq!(states(&pages[0], "a"), [None; 3]);
        assert_eq!(states(&pages[1], "a"), [Some(Modified); 3]);
        assert_eq!(states(&pages[1], "equal"), [None; 3]);
        assert_eq!(states(&pages[2], "equal"), [Some(Same); 3]);
        assert_eq!(states(&pages[2], "z"), [None; 3]);
        for page in &pages {
            for row in &page.rows {
                let name = &row.entries.iter().flatten().next().unwrap().0;
                let final_row = node(&scan, name);
                for (side, known) in row.states.iter().enumerate() {
                    if let Some(state) = known {
                        assert_eq!(*state, final_row.states[side]);
                    }
                }
            }
        }
    }

    #[test]
    fn small_tree_publishes_the_complete_visible_subtree_before_reading_other_files() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            for path in ["a/sub/last", "a/sub!", "a.txt", "z.txt"] {
                write(&root.join(path), "x");
            }
        }
        write(&roots[1].join("a/sub/last"), "y");
        let mut updates = 0;
        let scan = scan_with_root_updates(&roots, &ScanOptions::default(), 1, &mut |page| {
            assert_eq!(page.rows.len(), 1);
            let row = &page.rows[0];
            assert_eq!(row.entries[0].as_ref().unwrap().0, "a");
            if updates == 0 {
                assert_eq!(row.states, [None; 3]);
            } else {
                assert_eq!(
                    row.states,
                    [Some(FileState::Modified), Some(FileState::Modified), None]
                );
                // The completed subtree must not be reread. The later file
                // is still pending and must see its new, equal-length bytes.
                write(&roots[1].join("a/sub/last"), "x");
                write(&roots[1].join("z.txt"), "y");
            }
            updates += 1;
        })
        .unwrap();
        assert_eq!(updates, 2);
        for key in ["a", "a/sub", "a/sub/last", "z.txt"] {
            assert_eq!(node(&scan, key).states[..2], [FileState::Modified; 2]);
        }
        assert_eq!(node(&scan, "a.txt").states[..2], [FileState::Same; 2]);
    }

    #[test]
    fn visible_files_are_confirmed_before_walking_deep_neighbors() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|side| tmp.path().join(side));
        for root in &roots {
            write(&root.join("project/nested/source.txt"), "source");
            write(&root.join("same"), "x");
        }
        write(&roots[0].join("ReadMe"), "x");
        write(&roots[2].join("README"), "y");
        let options = ScanOptions {
            ignore_case: true,
            ..Default::default()
        };
        let mut confirmed = false;
        let scan = scan_with_root_updates(&roots, &options, 3, &mut |page| {
            let row = page
                .rows
                .iter()
                .find(|r| r.entries[0].as_ref().unwrap().0 == "ReadMe")
                .unwrap();
            if !confirmed && row.states[0].is_some() {
                assert_eq!(
                    row.states,
                    [
                        Some(FileState::Modified),
                        Some(FileState::Missing),
                        Some(FileState::Modified)
                    ]
                );
                confirmed = true;
                write(&roots[2].join("README"), "x");
                write(&roots[1].join("project/nested/after-preview"), "new");
            }
        })
        .unwrap();
        assert!(confirmed);
        assert_eq!(node(&scan, "readme").states[0], FileState::Modified);
        assert_eq!(
            node(&scan, "project/nested/after-preview").states[1],
            FileState::New
        );
        assert!(scan.problems.is_empty());
    }

    #[test]
    fn first_leaf_directory_is_confirmed_before_other_roots_are_walked() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            write(&root.join("z/old"), "keep");
        }
        write(&roots[0].join("A/Entry.txt"), "x");
        write(&roots[1].join("a/ENTRY.TXT"), "y");
        write(&roots[1].join("a/extra"), "middle");
        let options = ScanOptions {
            ignore_case: true,
            ..Default::default()
        };
        let mut pages = Vec::new();
        let scan = scan_with_root_updates(&roots, &options, 1, &mut |page| {
            assert_eq!(page.rows.len(), 1);
            let state = page.rows[0].states;
            if state[0].is_some() {
                assert_eq!(
                    state,
                    [
                        Some(FileState::Modified),
                        Some(FileState::Modified),
                        Some(FileState::Missing)
                    ]
                );
                write(&roots[1].join("a/ENTRY.TXT"), "x");
                write(&roots[2].join("z/new-during-preview"), "later");
            }
            pages.push(state);
        })
        .unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0], [None, None, Some(FileState::Missing)]);
        assert_eq!(
            node(&scan, "a/entry.txt").states,
            [FileState::Modified, FileState::Modified, FileState::Missing]
        );
        assert_eq!(
            node(&scan, "z/new-during-preview").states[2],
            FileState::New
        );
    }

    #[test]
    fn wide_flat_roots_confirm_the_visible_batch_before_reading_offscreen_files() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right", "third"].map(|side| tmp.path().join(side));
        for root in &roots {
            for i in 0..48 {
                write(&root.join(format!("{i:02}.txt")), "one");
            }
        }
        write(&roots[1].join("00.txt"), "two");
        let mut reports = 0;
        let scan = scan_with_root_updates(&roots, &ScanOptions::default(), 17, &mut |page| {
            assert_eq!(page.observed, 48);
            assert_eq!(page.rows.len(), 17);
            if reports == 0 {
                assert!(page.rows.iter().all(|row| row.states == [None; 3]));
            } else if reports == 1 {
                assert_eq!(page.rows[0].states, [Some(FileState::Modified); 3]);
                assert!(
                    page.rows[1..16]
                        .iter()
                        .all(|row| row.states == [Some(FileState::Same); 3])
                );
                assert_eq!(page.rows[16].states, [None; 3]);
                write(&roots[2].join("47.txt"), "two");
            }
            reports += 1;
        })
        .unwrap();
        assert!(reports >= 2);
        assert!(scan.problems.is_empty());
        assert_eq!(scan.counts.modified, 2);
        assert_eq!(node(&scan, "47.txt").states, [FileState::Modified; 3]);
    }

    #[test]
    fn bounded_root_pages_match_final_tree_order_across_names_and_types() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|side| tmp.path().join(side));
        for (side, name) in ["É.TXT", "é.txt", "É.txt"].iter().enumerate() {
            write(&roots[side].join(name), "data");
        }
        write(&roots[1].join("alpha"), "file");
        write(&roots[2].join("alpha/child"), "child");
        write(&roots[1].join("中文.txt"), "");
        write(&roots[0].join("Z"), "z");
        for ignore_case in [false, true] {
            let options = ScanOptions {
                ignore_case,
                ..Default::default()
            };
            let full = scan(&roots, &options).unwrap();
            let names: Vec<_> = full
                .children(full.root)
                .iter()
                .map(|&id| full.node(id).unwrap().name.as_str())
                .collect();
            for limit in [0, 1, 3, 100] {
                scan_with_first_page(
                    &roots,
                    &options,
                    Some((limit, &mut |page| {
                        assert!(page.complete);
                        assert_eq!(page.observed, names.len());
                        let visible: Vec<_> = page
                            .rows
                            .iter()
                            .map(|row| row.entries.iter().flatten().next().unwrap().0.as_str())
                            .collect();
                        assert_eq!(visible, names[..limit.min(names.len())]);
                    })),
                )
                .unwrap();
            }
        }
    }

    #[test]
    fn opening_file_comparisons_bound_bytes_and_rows_without_skipping_the_final_read() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| tmp.path().join(side));
        for root in &roots {
            write(&root.join("project/deep/source"), "x");
            for (name, bytes) in [
                ("a-large", 600_000),
                ("b-fits", 500_000),
                ("c-over", 30_000),
            ] {
                fs::File::create(root.join(name))
                    .unwrap()
                    .set_len(bytes)
                    .unwrap();
            }
            for index in 0..16 {
                write(&root.join(format!("z{index:02}")), "x");
            }
        }
        let mut inspected = false;
        let scan = scan_with_root_updates(&roots, &ScanOptions::default(), 32, &mut |page| {
            let state = |name: &str| {
                page.rows
                    .iter()
                    .find(|r| r.entries[0].as_ref().unwrap().0 == name)
                    .unwrap()
                    .states[0]
            };
            if !inspected && state("b-fits").is_some() {
                assert_eq!(state("b-fits"), Some(FileState::Same));
                assert_eq!(state("a-large"), None);
                assert_eq!(state("c-over"), None);
                assert_eq!(state("z14"), Some(FileState::Same));
                assert_eq!(state("z15"), None);
                inspected = true;
                write(&roots[0].join("z14"), "y");
                write(&roots[0].join("z15"), "y");
            }
        })
        .unwrap();
        assert!(inspected);
        assert_eq!(node(&scan, "z14").states[0], FileState::Same);
        assert_eq!(node(&scan, "z15").states[0], FileState::Modified);
        assert!(scan.problems.is_empty());
    }

    #[test]
    fn early_directory_bounds_limit_file_count_and_bytes_across_all_sides() {
        for (count, size, early) in [
            (256, 1, true),
            (257, 1, false),
            (1, 4 * 1024 * 1024, true),
            (1, 4 * 1024 * 1024 + 1, false),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let roots = ["left", "right"].map(|name| tmp.path().join(name));
            for root in &roots {
                fs::create_dir_all(root.join("a")).unwrap();
                write(&root.join("z/existing"), "x");
                for index in 0..count {
                    fs::File::create(root.join("a").join(index.to_string()))
                        .unwrap()
                        .set_len(size)
                        .unwrap();
                }
            }
            let mut confirmed = false;
            let scan = scan_with_root_updates(&roots, &ScanOptions::default(), 1, &mut |page| {
                if page.rows[0].states[0] == Some(FileState::Same) {
                    confirmed = true;
                    write(&roots[0].join("z/after-confirmation"), "new");
                }
            })
            .unwrap();
            assert!(confirmed);
            assert_eq!(
                scan.nodes
                    .iter()
                    .any(|node| node.path == "z/after-confirmation"),
                early
            );
            assert!(scan.problems.is_empty());
        }
    }

    #[test]
    fn root_previews_keep_the_same_partial_tree_at_each_entry_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            for dir in ["a", "b", "c"] {
                for child in ["16", "1", "8", "2"] {
                    write(&root.join(dir).join(child), child);
                }
            }
        }
        for limit in [2, 4, 7, 9, 12, 14, 15] {
            let options = ScanOptions {
                max_entries: limit,
                ..Default::default()
            };
            let plain = scan(&roots, &options).unwrap();
            let preview = scan_with_root_updates(&roots, &options, 3, &mut |_| {}).unwrap();
            assert_eq!(preview.problems, plain.problems);
            let rows = |scan: FolderScan| {
                scan.nodes
                    .into_iter()
                    .map(|n| (n.path, n.states))
                    .collect::<Vec<_>>()
            };
            assert_eq!(rows(preview), rows(plain), "entry limit {limit}");
        }
    }

    #[test]
    fn preview_and_full_tree_keep_folder_first_unicode_order_in_both_case_modes() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for path in [
            "z-src/Zebra.txt",
            "z-src/alpha.txt",
            "z-src/İnput.txt",
            "a.txt",
            "Alpha.txt",
            "Ωmega.txt",
            "bin",
        ] {
            write(&roots[0].join(path), "left");
        }
        for path in [
            "z-src/ALPHA.txt",
            "z-src/b.txt",
            "z-src/aFolder/t.txt",
            "alpha.txt",
            "Z.txt",
            "bin/x.txt",
        ] {
            write(&roots[1].join(path), "rite");
        }
        for ignore_case in [false, true] {
            let options = ScanOptions {
                ignore_case,
                ..ScanOptions::default()
            };
            let mut preview = None;
            let scan = scan_with_first_page(
                &roots,
                &options,
                Some((5, &mut |page| preview = Some(page))),
            )
            .unwrap();
            assert!(scan.problems.is_empty());
            for parent in &scan.nodes {
                let mut expected: Vec<_> = scan
                    .nodes
                    .iter()
                    .filter(|child| child.parent == Some(parent.id))
                    .collect();
                expected.sort_by_key(|child| (!child.is_dir, child.name.to_lowercase(), child.id));
                assert_eq!(
                    parent.children,
                    expected.iter().map(|child| child.id).collect::<Vec<_>>(),
                    "{} with ignore_case={ignore_case}",
                    parent.path,
                );
            }
            let first_names: Vec<_> = scan.nodes[0]
                .children
                .iter()
                .take(5)
                .map(|&id| scan.nodes[id as usize].name.as_str())
                .collect();
            let preview = preview.unwrap();
            let preview_names: Vec<_> = preview
                .rows
                .iter()
                .map(|row| row.entries.iter().flatten().next().unwrap().0.as_str())
                .collect();
            assert!(preview.complete);
            assert_eq!(preview.observed, scan.nodes[0].children.len());
            assert_eq!(preview_names, first_names);
        }
    }

    #[test]
    fn merged_walks_keep_row_order_parents_and_side_paths_for_one_to_three_roots() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|side| dir.path().join(side));
        for (side, root) in roots.iter().enumerate() {
            write(&root.join(["A/file", "a/File", "A/FILE"][side]), "same");
            write(&root.join("a-first/child"), "same");
            write(&root.join(format!("side-{side}")), "one side");
        }
        write(&roots[2].join("A/last"), "third only");
        for sides in 1..=3 {
            let scan = scan(
                &roots[..sides],
                &ScanOptions {
                    ignore_case: true,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(scan.problems.is_empty());
            assert!(
                scan.nodes
                    .windows(2)
                    .all(|pair| pair[0].path < pair[1].path)
            );
            assert_eq!(scan.nodes.len(), 5 + sides + usize::from(sides == 3));
            for n in &scan.nodes[1..] {
                let parent = scan.node(n.parent.unwrap()).unwrap();
                assert!(parent.children.contains(&n.id));
                assert_eq!(parent.path, n.path.rsplit_once('/').map_or("", |p| p.0));
                for (side, root) in roots[..sides].iter().enumerate() {
                    let expected = if n.path == "a/file" {
                        ["A/file", "a/File", "A/FILE"][side]
                    } else if n.path == "a" {
                        ["A", "a", "A"][side]
                    } else if n.path == "a/last" {
                        "A/last"
                    } else {
                        &n.path
                    };
                    let actual = root.join(expected);
                    assert_eq!(
                        scan.entry_path(n.id, side),
                        actual.exists().then_some(actual.as_path())
                    );
                }
            }
        }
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
    fn matching_names_preserve_each_entry_type_and_actual_path() {
        let tmp = tempfile::tempdir().unwrap();
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        write(&left.join("Match"), "a file");
        fs::create_dir_all(right.join("MATCH")).unwrap();
        let options = ScanOptions {
            ignore_case: true,
            ..Default::default()
        };
        let scan = scan(&[left, right], &options).unwrap();
        let row = node(&scan, "match");
        assert_eq!(&row.states[..2], &[FileState::TypeConflict; 2]);
        assert_eq!(row.entries[0].as_ref().unwrap().kind, EntryKind::File);
        assert_eq!(row.entries[1].as_ref().unwrap().kind, EntryKind::Directory);
        assert!(scan.entry_path(row.id, 0).unwrap().ends_with("Match"));
        assert!(scan.entry_path(row.id, 1).unwrap().ends_with("MATCH"));
    }

    #[test]
    fn recursive_copy_cannot_copy_a_directory_into_itself() {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("file.txt"), "unchanged");
        let dest = tmp.path().join("nested");
        assert!(matches!(
            copy_path(tmp.path(), &dest),
            Err(FsError::Unsafe(_))
        ));
        assert!(!dest.exists());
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
        assert!(glob_match(r"{note\,1,备份}.txt", "note,1.txt", false));
        assert!(glob_match(r"{note\,1,备份}.txt", "备份.txt", false));
        assert!(glob_match("[{,}]{1,2}.txt", ",2.txt", false));
        assert!(glob_match("*.TXT", "a.txt", true));
        assert!(glob_match("\\*.txt", "*.txt", false));
        assert!(!glob_match("\\*.txt", "a.txt", false));
    }

    #[test]
    fn glob_retries_the_latest_star_without_enumerating_every_combination() {
        let pattern = format!("{}*b", "*a".repeat(20));
        let name = "a".repeat(96);
        assert!(!glob_match(&pattern, &name, false));
        assert!(glob_match(&pattern, &format!("{name}b"), false));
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

    #[test]
    fn excluded_directories_are_pruned_before_the_entry_limit_and_preview() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| tmp.path().join(side));
        for (root, source, contents) in [(&roots[0], "Src", "a"), (&roots[1], "src", "b")] {
            for dir in [
                root.join(".GIT"),
                root.join("BUILD"),
                root.join(source).join("deep/Generated"),
                root.join(source).join("cache"),
            ] {
                for index in 0..12 {
                    write(&dir.join(format!("{index}.txt")), "excluded");
                }
            }
            write(&root.join(source).join("keep.txt"), contents);
            write(&root.join("cache"), "a regular file");
            write(&root.join(source).join("skip.LOG"), "excluded");
        }
        let options = ScanOptions {
            ignore_case: true,
            excludes: parse_exclusion_patterns(
                ".git/, **/build/**, cache/, *.{log,tmp}, {src,lib}/{DEEP,FAST}/{Generated,Output}/",
            ),
            max_entries: 4,
            ..Default::default()
        };
        let mut previews = 0;
        let scan = scan_with_root_updates(&roots, &options, 8, &mut |page| {
            previews += 1;
            assert!(page.complete);
            assert_eq!(page.rows.len(), 2);
            assert!(page.rows.iter().all(|row| {
                row.entries
                    .iter()
                    .flatten()
                    .all(|(name, _)| name.eq_ignore_ascii_case("src") || name == "cache")
            }));
        })
        .unwrap();
        assert!(previews > 0);
        assert!(scan.problems.is_empty(), "{:?}", scan.problems);
        assert_eq!(scan.len(), 5);
        assert_eq!(
            node(&scan, "src/keep.txt").states[..2],
            [FileState::Modified; 2]
        );
        assert_eq!(node(&scan, "cache").states[..2], [FileState::Same; 2]);
    }

    #[test]
    fn relative_exclusions_scope_single_stars_and_directory_only_rules() {
        let mut rules = Exclusions::default();
        for pattern in [
            "src/*/skip.dat",
            "src/**/[Cc]ache/",
            "{src,文档}/**/temp.tmp",
        ] {
            rules.extend(pattern, false);
        }
        assert!(rules.matches_path("src/one/skip.dat", false));
        assert!(!rules.matches_path("src/one/two/skip.dat", false));
        assert!(!rules.matches_path("vendor/src/one/skip.dat", false));
        assert!(rules.matches_path("src/cache", true));
        assert!(rules.matches_path("src/one/two/Cache", true));
        assert!(!rules.matches_path("src/cache", false));
        assert!(rules.matches_path("文档/temp.tmp", false));
        assert!(rules.matches_path("文档/😀/nested/temp.tmp", false));
        assert!(!rules.matches_path("docs/temp.tmp", false));
    }

    #[test]
    fn preview_and_completed_scan_use_the_same_compiled_exclusions() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| dir.path().join(side));
        for (root, (folder, kept, contents)) in roots
            .iter()
            .zip([("Source", "Keep.RS", "a"), ("source", "keep.rs", "b")])
        {
            let folder = root.join(folder);
            for file in ["note1.LOG", "B2.bak", "报表甲.tmp"] {
                write(&folder.join(file), "excluded");
            }
            write(&folder.join(kept), contents);
        }
        let options = ScanOptions {
            ignore_case: true,
            excludes: vec!["{note*.log,[ab]?.BAK}".into(), "报表?.tmp".into()],
            ..Default::default()
        };
        let mut confirmations = Vec::new();
        let scan = scan_with_root_updates(&roots, &options, 8, &mut |page| {
            assert!(page.complete);
            assert_eq!(page.rows.len(), 1);
            confirmations.push(page.rows[0].states[0]);
        })
        .unwrap();
        assert_eq!(confirmations, [None, Some(FileState::Modified)]);
        assert_eq!(scan.counts.files, 1);
        let kept = node(&scan, "source/keep.rs");
        assert_eq!(kept.states[..2], [FileState::Modified; 2]);
        assert_eq!(scan.len(), 3);
    }
}

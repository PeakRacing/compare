//! Per-tab folder scans. Row identifiers are valid only for one revision.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Instant, SystemTime};

use ccmp_fs::{EntryIdentity, EntryKind, FileState, FolderCounts, FolderScan, Node, ScanOptions};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::InputAccess;

#[cfg(test)]
mod archive_refresh_tests;

pub const FOLDER_ENTRY_CHANGED: &str =
    "an entry changed after confirmation was requested; refresh and preview again";
pub const FOLDER_TARGET_APPEARED: &str =
    "the copy destination appeared on disk; refresh the comparison";
pub const FOLDER_CONFIRMATION_EXPIRED: &str =
    "folder confirmation expired; preview the operation again";
pub const FOLDER_TYPE_CONFLICT: &str =
    "file and directory types conflict; resolve the conflict first";
pub const FOLDER_PAGE_SIZE: usize = 256;
pub const FOLDER_COMPARISON_LIMIT: usize = 40;
pub const FOLDER_ALL_STATES: u8 = 0b11_1111;

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        Err(ccmp_fs::FsError::Cancelled.to_string())
    } else {
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct FolderComparisonBatch {
    pub total: usize,
    pub limit: usize,
    /// Row ID and checked native paths. Empty if the entire batch exceeds the limit.
    pub comparisons: Vec<(u32, Vec<PathBuf>)>,
}

/// Recognize a supported archive name without extracting it.
pub fn is_archive_path(path: &Path) -> bool {
    ccmp_archive::is_archive(&path.to_string_lossy())
}

#[derive(Debug, Serialize)]
pub struct FolderSummary {
    #[serde(rename = "sessionId")]
    pub session_id: u64,
    #[serde(rename = "scanRevision")]
    pub scan_revision: u64,
    pub roots: Vec<String>,
    /// Zero-based sides whose selected source is an archive file.
    pub archive_sides: Vec<usize>,
    pub root: u32,
    pub children: Vec<Node>,
    pub child_count: usize,
    pub counts: FolderCounts,
    pub state_counts: BTreeMap<&'static str, usize>,
    pub flat_state_counts: BTreeMap<&'static str, usize>,
    pub node_count: usize,
    pub elapsed_ms: u64,
    /// Backend stage durations for in-process diagnostics on the same scan.
    #[serde(skip)]
    pub timings: ccmp_fs::ScanTimings,
    pub total_ms: u64,
    pub readonly: bool,
    pub temporary_roots: bool,
    pub problems: Vec<String>,
    pub action_error: Option<String>,
}

#[derive(Serialize)]
pub struct FolderPage {
    pub rows: Vec<Node>,
    pub total: usize,
    pub next: Option<usize>,
}

/// Page containing a row. `parent: None` is the flat file list.
#[derive(Debug, PartialEq, Eq)]
pub struct FolderPageLocation {
    pub parent: Option<u32>,
    pub offset: usize,
}

#[derive(Serialize)]
pub struct FolderPreview {
    pub source: String,
    pub target: Option<String>,
    pub overwrite: bool,
    #[serde(rename = "confirmationId")]
    pub confirmation_id: u64,
}

#[derive(Default)]
pub struct FolderStore {
    sessions: Mutex<HashMap<u64, Arc<FolderSession>>>,
    extractions: Mutex<HashMap<PathBuf, Weak<tempfile::TempDir>>>,
    next_id: AtomicU64,
    next_confirmation: AtomicU64,
}

struct FolderSession {
    id: u64,
    display: Vec<String>,
    archive_inputs: Vec<(usize, PathBuf)>,
    source_leases: Vec<Arc<dyn Send + Sync>>,
    snapshot: Mutex<Snapshot>,
    operation: Mutex<()>,
    confirmation: Mutex<Option<PendingWrite>>,
}

struct PendingWrite {
    id: u64,
    revision: u64,
    node: u32,
    side: usize,
    destination: Option<usize>,
    source: EntryStamp,
    target: Option<EntryStamp>,
}

#[derive(PartialEq, Eq)]
struct EntryStamp {
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    digest: ccmp_io::FileFingerprint,
    identity: Option<EntryIdentity>,
}

/// The path and on-disk contents that a destructive action was shown for.
#[derive(PartialEq, Eq)]
pub struct RemovalSnapshot {
    path: PathBuf,
    stamp: Option<EntryStamp>,
}

impl RemovalSnapshot {
    /// Record an existing entry or its absence. A final symlink is recorded
    /// as a link; ancestors inside the root must be ordinary directories.
    pub fn capture(root: &Path, relative: &Path) -> Result<Self, String> {
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            || (cfg!(windows) && relative.to_string_lossy().contains(':'))
        {
            return Err(format!(
                "invalid path within the root: {}",
                relative.display()
            ));
        }
        let root = root
            .canonicalize()
            .map_err(|error| format!("{}: {error}", root.display()))?;
        let path = root.join(relative);
        if let Some(parent) = path.parent().filter(|parent| *parent != root.as_path()) {
            ccmp_fs::check_write_path(&root, parent).map_err(|error| error.to_string())?;
        }
        let metadata = match fs::symlink_metadata(&path) {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self { path, stamp: None });
            }
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        let path = if ccmp_fs::is_link(&metadata) {
            path
        } else {
            let actual = path
                .canonicalize()
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if !actual.starts_with(&root) || actual == root {
                return Err(format!("entry leaves the root: {}", path.display()));
            }
            actual
        };
        let stamp = EntryStamp::read_known(&path, &metadata, StampMode::Delete, None)?;
        Ok(Self {
            path,
            stamp: Some(stamp),
        })
    }

    /// Whether the entry existed at the time it was sampled.
    pub fn exists(&self) -> bool {
        self.stamp.is_some()
    }

    /// Native path in the same display format used by folder confirmations.
    pub fn display_path(&self) -> String {
        display_path(&self.path)
    }
}

#[derive(Clone, Copy)]
enum StampMode<'a> {
    Delete,
    CopySource { ignore_case: bool },
    CopyTarget { source: &'a Path, ignore_case: bool },
}

impl EntryStamp {
    fn read(path: &Path, mode: StampMode<'_>) -> Result<Self, String> {
        Self::read_with_plan(path, mode, None)
    }

    fn read_with_plan(
        path: &Path,
        mode: StampMode<'_>,
        plan: Option<&mut ccmp_fs::CopyPlan>,
    ) -> Result<Self, String> {
        let metadata =
            std::fs::symlink_metadata(path).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::read_known(path, &metadata, mode, plan)
    }

    fn read_known(
        path: &Path,
        metadata: &fs::Metadata,
        mode: StampMode<'_>,
        plan: Option<&mut ccmp_fs::CopyPlan>,
    ) -> Result<Self, String> {
        let (digest, identity) = confirmation_digest(path, mode, plan)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        Ok(Self {
            // A merged directory can gain unrelated children without affecting the copy.
            modified: if metadata.is_dir() && matches!(mode, StampMode::CopyTarget { .. }) {
                None
            } else {
                Some(
                    metadata
                        .modified()
                        .map_err(|err| format!("{}: {err}", path.display()))?,
                )
            },
            created: metadata.created().ok(),
            digest,
            identity,
        })
    }
}

struct ExpectedTarget {
    source: PathBuf,
    directory: bool,
    exists: bool,
}

fn name_key(name: &OsStr, ignore_case: bool) -> OsString {
    if ignore_case {
        name.to_string_lossy().to_lowercase().into()
    } else {
        name.to_owned()
    }
}

// Only preview and confirm read these bytes. Ordinary scans, list paging and
// selecting a row keep their metadata/quick-compare paths. Include entries
// hidden by display filters: recursive copy and trash act on them too.
fn confirmation_digest(
    root: &Path,
    mode: StampMode<'_>,
    mut plan: Option<&mut ccmp_fs::CopyPlan>,
) -> std::io::Result<(ccmp_io::FileFingerprint, Option<EntryIdentity>)> {
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let deleting = matches!(mode, StampMode::Delete);
    let mut selected_identity = None;
    // Copy targets are walked using the source's names and types. Unrelated
    // target children are neither read nor overwritten by the merge.
    let mut pending = vec![(root.to_owned(), None)];
    while let Some((path, expected)) = pending.pop() {
        let relative = path
            .strip_prefix(root)
            .expect("descendant of the selected path");
        let name = relative.as_os_str().as_encoded_bytes();
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(name);
        let found = fs::symlink_metadata(&path);
        if expected
            .as_ref()
            .is_some_and(|target: &ExpectedTarget| !target.exists)
        {
            match found {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    digest.update(b"N");
                    continue;
                }
                Err(err) => return Err(err),
                Ok(_) => {
                    return Err(std::io::Error::other(format!(
                        "a destination uses a different spelling or appeared on disk: {}",
                        path.display()
                    )));
                }
            }
        }
        let meta = found?;
        let link = ccmp_fs::is_link(&meta);
        if !deleting && (link || !(meta.is_file() || meta.is_dir())) {
            return Err(std::io::Error::other(format!(
                "cannot copy a link or special entry: {}",
                path.display()
            )));
        }
        if expected
            .as_ref()
            .is_some_and(|target| target.directory != meta.is_dir())
        {
            return Err(std::io::Error::other(format!(
                "file and directory types conflict: {}",
                path.display()
            )));
        }
        let mut opened = None;
        if deleting {
            let identity = if meta.is_file() && !link {
                let (file, identity) = EntryIdentity::open_regular(&path)?;
                opened = Some(file);
                identity
            } else {
                EntryIdentity::at(&path)?
            };
            digest.update(identity.bytes());
            if relative.as_os_str().is_empty() {
                selected_identity = Some(identity);
            }
        }
        if link {
            digest.update(b"L");
            let target = fs::read_link(&path)?;
            let target = target.as_os_str().as_encoded_bytes();
            digest.update((target.len() as u64).to_le_bytes());
            digest.update(target);
        } else if meta.is_dir() {
            digest.update(b"D");
            let start = pending.len();
            if let StampMode::CopyTarget {
                source,
                ignore_case,
            } = mode
            {
                let corresponding = expected
                    .as_ref()
                    .map_or(source, |target| target.source.as_path());
                let identity = EntryIdentity::for_copy_target(&path, None)?;
                digest.update(identity.map(EntryIdentity::bytes).unwrap_or_default());
                collect_copy_targets(corresponding, &path, ignore_case, &mut pending)?;
                if let Some(plan) = plan.as_deref_mut() {
                    plan.targets.insert(
                        corresponding.to_owned(),
                        ccmp_fs::CopyTarget {
                            identity,
                            name: path.file_name().expect("selected entry").to_owned(),
                            file: None,
                        },
                    );
                }
            } else {
                let mut keys =
                    matches!(mode, StampMode::CopySource { ignore_case: true }).then(HashSet::new);
                for child in fs::read_dir(&path)? {
                    let child = child?;
                    if keys
                        .as_mut()
                        .is_some_and(|keys| !keys.insert(name_key(&child.file_name(), true)))
                    {
                        return Err(std::io::Error::other(format!(
                            "source directory contains ambiguous names: {}",
                            path.display()
                        )));
                    }
                    pending.push((child.path(), None));
                }
            }
            // Directory enumeration order is not stable between previews.
            pending[start..].sort_unstable_by(|left, right| left.0.cmp(&right.0));
            if matches!(mode, StampMode::CopySource { .. })
                && let Some(plan) = plan.as_deref_mut()
            {
                let children = pending[start..]
                    .iter()
                    .map(|(child, _)| child.file_name().expect("directory entry").to_owned())
                    .collect();
                plan.sources
                    .insert(path, ccmp_fs::CopySource::Directory(children));
            }
        } else if meta.is_file() {
            digest.update(b"F");
            digest.update(meta.len().to_le_bytes());
            let mut file = match opened {
                Some(file) => file,
                None => fs::File::open(&path)?,
            };
            let target_id = if matches!(mode, StampMode::CopyTarget { .. }) {
                let identity = EntryIdentity::for_copy_target(&path, Some(&file))?;
                digest.update(identity.map(EntryIdentity::bytes).unwrap_or_default());
                identity
            } else {
                None
            };
            let contents = ccmp_fs::copy_fingerprint(&mut file, meta.len(), &mut buffer)?;
            digest.update(contents.sha256);
            if let Some(plan) = plan.as_deref_mut() {
                match mode {
                    StampMode::CopySource { .. } => {
                        plan.sources
                            .insert(path, ccmp_fs::CopySource::File(contents));
                    }
                    StampMode::CopyTarget { source, .. } => {
                        let corresponding =
                            expected.as_ref().map_or(source, |target| &target.source);
                        plan.targets.insert(
                            corresponding.to_owned(),
                            ccmp_fs::CopyTarget {
                                identity: target_id,
                                name: path.file_name().expect("selected entry").to_owned(),
                                file: Some(contents),
                            },
                        );
                    }
                    StampMode::Delete => {}
                }
            }
        } else {
            digest.update(b"S");
        }
    }
    Ok((digest.finalize().into(), selected_identity))
}

fn collect_copy_targets(
    source: &Path,
    target: &Path,
    ignore_case: bool,
    pending: &mut Vec<(PathBuf, Option<ExpectedTarget>)>,
) -> std::io::Result<()> {
    let source_meta = fs::symlink_metadata(source)?;
    if !source_meta.is_dir() || ccmp_fs::is_link(&source_meta) {
        return Err(std::io::Error::other(format!(
            "source directory changed: {}",
            source.display()
        )));
    }
    let mut names = HashMap::new();
    for entry in fs::read_dir(target)? {
        let name = entry?.file_name();
        names
            .entry(name_key(&name, ignore_case))
            .and_modify(|matched| *matched = None)
            .or_insert(Some(name));
    }
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let source_path = entry.path();
        let name = entry.file_name();
        let actual = names.get(&name_key(&name, ignore_case));
        let (dest, exists) = match actual {
            Some(Some(actual)) => (target.join(actual), true),
            Some(None) => {
                return Err(std::io::Error::other(format!(
                    "ambiguous copy destination: {}",
                    target.join(name).display()
                )));
            }
            None => (target.join(name), false),
        };
        pending.push((
            dest,
            Some(ExpectedTarget {
                source: source_path,
                directory: entry.file_type()?.is_dir(),
                exists,
            }),
        ));
    }
    Ok(())
}

#[derive(Clone)]
struct Snapshot {
    roots: Arc<ScanRoots>,
    scan: Arc<FolderScan>,
    filters: Arc<FolderFilters>,
    revision: u64,
    options: ScanOptions,
    failed_refresh: Option<String>,
}

struct ScanRoots {
    paths: Vec<PathBuf>,
    extractions: Vec<(PathBuf, Arc<tempfile::TempDir>)>,
}

fn extract_archive(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<(PathBuf, Arc<tempfile::TempDir>), String> {
    check_cancelled(cancel)?;
    let dir = tempfile::Builder::new()
        .prefix("ccmp-archive-")
        .tempdir()
        .map_err(|err| err.to_string())?;
    ccmp_archive::extract_with_cancel(path, dir.path(), cancel).map_err(|err| match err {
        ccmp_archive::ArchiveError::Cancelled => ccmp_fs::FsError::Cancelled.to_string(),
        ccmp_archive::ArchiveError::Helper { message, .. } => {
            format!("{}: {message}", display_path(path))
        }
        err => format!("{}: {err}", display_path(path)),
    })?;
    let root = dir.path().canonicalize().map_err(|err| err.to_string())?;
    Ok((root, Arc::new(dir)))
}

fn scan_roots(
    roots: &ScanRoots,
    options: &ScanOptions,
    cancel: Option<&AtomicBool>,
) -> Result<FolderScan, ccmp_fs::FsError> {
    match cancel {
        Some(cancel) => ccmp_fs::scan_cancellable(&roots.paths, options, cancel),
        None => ccmp_fs::scan(&roots.paths, options),
    }
}

struct FolderFilters {
    // State of the row itself, and state of the subtree for tree listings.
    masks: Vec<[u8; 2]>,
    tree_counts: [usize; 6],
    flat_counts: [usize; 6],
    flat_page_index: PageIndex<u8>,
    tree_page_index: PageIndex<(u32, u8)>,
}

#[derive(Default)]
struct PageIndex<K>(Mutex<Option<(K, Arc<[u32]>)>>);

impl<K: PartialEq> PageIndex<K> {
    fn get(&self, key: K, rows: impl Iterator<Item = u32>) -> Arc<[u32]> {
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, ids)) = cache.as_ref().filter(|(cached, _)| *cached == key) {
            return Arc::clone(ids);
        }
        let ids: Arc<[u32]> = rows.collect();
        *cache = Some((key, Arc::clone(&ids)));
        ids
    }
}

impl FolderFilters {
    fn new(scan: &FolderScan, sides: usize) -> Self {
        let mut filters = Self {
            masks: Vec::with_capacity(scan.nodes.len()),
            tree_counts: [0; 6],
            flat_counts: [0; 6],
            flat_page_index: PageIndex::default(),
            tree_page_index: PageIndex::default(),
        };
        for node in &scan.nodes {
            let row = node.state_mask(sides);
            filters.masks.push([row, node.tree_states.unwrap_or(row)]);
            if node.id == scan.root {
                continue;
            }
            let flat = usize::from(node.in_flat_list());
            let mut mask = row;
            while mask != 0 {
                let index = mask.trailing_zeros() as usize;
                filters.tree_counts[index] += 1;
                filters.flat_counts[index] += flat;
                mask &= mask - 1;
            }
        }
        filters
    }

    fn visible(&self, id: u32, flat: bool, mask: u8) -> bool {
        self.masks[id as usize][usize::from(!flat)] & mask != 0
    }

    fn flat_index(&self, scan: &FolderScan, mask: u8) -> Arc<[u32]> {
        self.flat_page_index.get(
            mask,
            scan.file_ids(false)
                .iter()
                .copied()
                .filter(|id| self.visible(*id, true, mask)),
        )
    }
}

impl FolderStore {
    fn find(&self, id: u64) -> Result<Arc<FolderSession>, String> {
        self.sessions
            .lock()
            .map_err(|_| "folder store unavailable")?
            .get(&id)
            .cloned()
            .ok_or_else(|| "folder comparison is closed".into())
    }

    pub fn inputs_readonly(&self, id: Option<u64>) -> Result<bool, String> {
        let Some(id) = id else {
            return Ok(false);
        };
        let session = self.find(id)?;
        let snapshot = session
            .snapshot
            .lock()
            .map_err(|_| "folder comparison unavailable")?;
        Ok(session.readonly(&snapshot))
    }

    /// Verify the native paths returned by `file_path` or `comparison_batch`,
    /// and retain the matching extractions after refreshing or closing the tab.
    pub fn inputs_at<'a>(
        &self,
        at: FolderRevision,
        paths: impl IntoIterator<Item = &'a Path>,
    ) -> Result<Vec<InputAccess>, String> {
        let session = self.find(at.session_id)?;
        let snapshot = session.get(at.scan_revision)?;
        let protected = session.readonly(&snapshot);
        paths
            .into_iter()
            .map(|path| {
                let side = snapshot
                    .scan
                    .file_side(path)
                    .ok_or("file is not in the current folder comparison")?;
                ccmp_fs::check_write_path(&snapshot.roots.paths[side], path)
                    .map_err(|err| err.to_string())?;
                check_kind(path, EntryKind::File)?;
                Ok(InputAccess {
                    protected,
                    lease: self.lease_for_resolved(path)?,
                    ..InputAccess::default()
                })
            })
            .collect()
    }

    /// Keep a manually selected file inside a live extraction readable after its folder tab closes.
    pub fn lease_for_file(&self, path: &Path) -> Result<Option<Arc<dyn Send + Sync>>, String> {
        let lock_roots = || {
            self.extractions
                .lock()
                .map_err(|_| "archive registry unavailable".to_owned())
        };
        if lock_roots()?.is_empty() {
            return Ok(None);
        }
        let resolved = path
            .canonicalize()
            .map_err(|err| format!("{}: {err}", path.display()))?;
        self.lease_for_resolved(&resolved)
    }

    pub(crate) fn lease_for_resolved(
        &self,
        resolved: &Path,
    ) -> Result<Option<Arc<dyn Send + Sync>>, String> {
        let roots = self
            .extractions
            .lock()
            .map_err(|_| "archive registry unavailable")?;
        if roots.is_empty() {
            return Ok(None);
        }
        Ok(resolved
            .ancestors()
            .find_map(|p| roots.get(p).and_then(Weak::upgrade))
            .map(|dir| dir as Arc<dyn Send + Sync>))
    }

    fn insert(&self, session: FolderSession, started: Instant) -> Result<FolderSummary, String> {
        let snapshot = session.get(1)?;
        let summary = session.summary(&snapshot, started, None);
        self.register_extractions(&snapshot.roots)?;
        self.sessions
            .lock()
            .map_err(|_| "folder store unavailable")?
            .insert(session.id, Arc::new(session));
        Ok(summary)
    }

    fn register_extractions(&self, snapshot_roots: &ScanRoots) -> Result<(), String> {
        let mut roots = self
            .extractions
            .lock()
            .map_err(|_| "archive registry unavailable")?;
        roots.retain(|_, dir| dir.strong_count() > 0);
        roots.extend(
            snapshot_roots
                .extractions
                .iter()
                .map(|(path, dir)| (path.clone(), Arc::downgrade(dir))),
        );
        Ok(())
    }
}

impl FolderSession {
    fn readonly(&self, snapshot: &Snapshot) -> bool {
        !snapshot.roots.extractions.is_empty()
            || !self.source_leases.is_empty()
            || !snapshot.scan.problems.is_empty()
            || snapshot.failed_refresh.is_some()
    }
    fn open(
        id: u64,
        paths: Vec<PathBuf>,
        options: ScanOptions,
        publish: Option<&mut dyn FnMut(ccmp_fs::RootListing)>,
        updates: bool,
        cancel: Option<&AtomicBool>,
    ) -> Result<Self, String> {
        if !(2..=ccmp_fs::MAX_ROOTS).contains(&paths.len()) {
            return Err("expected two or three folders".into());
        }
        let display: Vec<_> = paths.iter().map(|path| display_path(path)).collect();
        let mut root_paths = Vec::with_capacity(paths.len());
        let mut extractions = Vec::new();
        let mut archive_inputs = Vec::new();
        for (side, (path, raw)) in paths.iter().zip(&display).enumerate() {
            check_cancelled(cancel)?;
            let path = path.as_path();
            if path.is_dir() {
                root_paths.push(path.canonicalize().map_err(|err| format!("{raw}: {err}"))?);
            } else if path.is_file() && ccmp_archive::is_archive(raw) {
                let source = std::path::absolute(path).map_err(|err| format!("{raw}: {err}"))?;
                let extraction = extract_archive(&source, cancel)?;
                root_paths.push(extraction.0.clone());
                extractions.push(extraction);
                archive_inputs.push((side, source));
            } else {
                return Err(format!("not a folder or supported archive: {raw}"));
            }
        }
        let scan = Arc::new(
            match (publish, updates, cancel) {
                (Some(send), true, Some(cancel)) => ccmp_fs::scan_with_cancellable_root_updates(
                    &root_paths,
                    &options,
                    FOLDER_PAGE_SIZE,
                    cancel,
                    send,
                ),
                (Some(send), true, None) => {
                    ccmp_fs::scan_with_root_updates(&root_paths, &options, FOLDER_PAGE_SIZE, send)
                }
                (page, _, _) => ccmp_fs::scan_with_first_page(
                    &root_paths,
                    &options,
                    page.map(|send| (FOLDER_PAGE_SIZE, send)),
                ),
            }
            .map_err(|err| err.to_string())?,
        );
        let filters = Arc::new(FolderFilters::new(&scan, root_paths.len()));
        Ok(Self {
            id,
            display,
            archive_inputs,
            source_leases: Vec::new(),
            snapshot: Mutex::new(Snapshot {
                roots: Arc::new(ScanRoots {
                    paths: root_paths,
                    extractions,
                }),
                scan,
                filters,
                revision: 1,
                options,
                failed_refresh: None,
            }),
            operation: Mutex::new(()),
            confirmation: Mutex::default(),
        })
    }

    fn get(&self, revision: u64) -> Result<Snapshot, String> {
        let snapshot = self
            .snapshot
            .lock()
            .map_err(|_| "folder comparison unavailable")?;
        if revision != snapshot.revision {
            return Err("folder comparison changed; select the row again".into());
        }
        Ok(snapshot.clone())
    }

    fn summary(
        &self,
        snapshot: &Snapshot,
        started: Instant,
        action_error: Option<String>,
    ) -> FolderSummary {
        let scan = &snapshot.scan;
        let page = page(scan, scan.children(scan.root), 0);
        let mut problems = scan.problems.clone();
        problems.extend(snapshot.failed_refresh.iter().cloned());
        // Filters describe each side, so a one-sided entry is both new and
        // missing. Keep the original exclusive file totals for compatibility.
        let categories = [
            (FileState::Same, "same"),
            (FileState::Modified, "modified"),
            (FileState::New, "new"),
            (FileState::Missing, "missing"),
            (FileState::Error, "error"),
            (FileState::TypeConflict, "type-conflict"),
        ];
        let named_counts = |counts: [usize; 6]| {
            categories
                .map(|(state, key)| (key, counts[state.filter_index()]))
                .into_iter()
                .collect()
        };
        FolderSummary {
            session_id: self.id,
            scan_revision: snapshot.revision,
            roots: self.display.clone(),
            archive_sides: self.archive_inputs.iter().map(|(side, _)| *side).collect(),
            root: scan.root,
            children: page.rows,
            child_count: page.total,
            counts: scan.counts.clone(),
            state_counts: named_counts(snapshot.filters.tree_counts),
            flat_state_counts: named_counts(snapshot.filters.flat_counts),
            node_count: scan.len(),
            elapsed_ms: scan.elapsed_ms,
            timings: scan.timings.clone(),
            total_ms: started.elapsed().as_millis() as u64,
            readonly: self.readonly(snapshot),
            temporary_roots: !self.source_leases.is_empty(),
            problems,
            action_error,
        }
    }

    fn rescan(
        &self,
        previous: Snapshot,
        options: ScanOptions,
        started: Instant,
        error: Option<String>,
        cancel: Option<&AtomicBool>,
    ) -> Result<FolderSummary, String> {
        let scan = scan_roots(&previous.roots, &options, cancel);
        let (scan, filters, failed_refresh) = match scan {
            Ok(scan) => {
                let filters = Arc::new(FolderFilters::new(&scan, previous.roots.paths.len()));
                (Arc::new(scan), filters, None)
            }
            Err(err @ ccmp_fs::FsError::Cancelled) => return Err(err.to_string()),
            Err(err) => (previous.scan, previous.filters, Some(err.to_string())),
        };
        let snapshot = Snapshot {
            roots: previous.roots,
            revision: previous.revision + 1,
            scan,
            filters,
            options,
            failed_refresh,
        };
        let summary = self.summary(&snapshot, started, error);
        self.publish(&snapshot, cancel)?;
        Ok(summary)
    }

    fn publish(&self, snapshot: &Snapshot, cancel: Option<&AtomicBool>) -> Result<(), String> {
        let previous = {
            let mut current = self
                .snapshot
                .lock()
                .map_err(|_| "folder comparison unavailable")?;
            check_cancelled(cancel)?;
            std::mem::replace(&mut *current, snapshot.clone())
        };
        drop(previous);
        Ok(())
    }

    fn write_paths(
        &self,
        snapshot: &Snapshot,
        node_id: u32,
        side: usize,
        destination: Option<usize>,
    ) -> Result<(PathBuf, Option<PathBuf>, bool), String> {
        if self.readonly(snapshot) {
            return Err("archive or incomplete comparisons are read-only".into());
        }
        let node = snapshot
            .scan
            .node(node_id)
            .ok_or("folder row no longer exists")?;
        let source_root = snapshot
            .roots
            .paths
            .get(side)
            .ok_or("invalid folder side")?;
        let source = snapshot
            .scan
            .entry_path(node_id, side)
            .ok_or("entry is missing on this side")?;
        let kind = node.entries[side].as_ref().ok_or("entry is missing")?.kind;
        if !matches!(kind, EntryKind::File | EntryKind::Directory) {
            return Err("cannot write a link or special entry".into());
        }
        ccmp_fs::check_write_path(source_root, source).map_err(|err| err.to_string())?;
        check_write_kind(source, kind)?;
        let Some(dest_side) = destination else {
            return Ok((source.to_owned(), None, false));
        };
        if side == dest_side {
            return Err("select a different destination side".into());
        }
        let target_root = snapshot
            .roots
            .paths
            .get(dest_side)
            .ok_or("invalid destination side")?;
        let present = snapshot.scan.entry_path(node_id, dest_side);
        let target = if let Some(path) = present {
            if node.entries[dest_side].as_ref().map(|entry| entry.kind) != Some(kind) {
                return Err(FOLDER_TYPE_CONFLICT.into());
            }
            path.to_owned()
        } else {
            // Use the real spelling of the nearest matching ancestor on the destination.
            let mut parent = node.parent.unwrap_or(0);
            loop {
                if let (Some(from_parent), Some(to_parent)) = (
                    snapshot.scan.entry_path(parent, side),
                    snapshot.scan.entry_path(parent, dest_side),
                ) {
                    break to_parent.join(
                        source
                            .strip_prefix(from_parent)
                            .map_err(|_| "invalid row path")?,
                    );
                }
                parent = snapshot
                    .scan
                    .node(parent)
                    .and_then(|row| row.parent)
                    .ok_or("invalid row parent")?;
            }
        };
        ccmp_fs::check_write_path(target_root, &target).map_err(|err| err.to_string())?;
        if present.is_some() {
            check_write_kind(&target, kind)?;
        } else {
            match std::fs::symlink_metadata(&target) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                _ => {
                    return Err(FOLDER_TARGET_APPEARED.into());
                }
            }
        }
        Ok((source.to_owned(), Some(target), present.is_some()))
    }
}

fn check_kind(path: &Path, kind: EntryKind) -> Result<(), String> {
    let meta =
        std::fs::symlink_metadata(path).map_err(|err| format!("{}: {err}", path.display()))?;
    if (kind == EntryKind::Directory && meta.is_dir())
        || (kind == EntryKind::File && meta.is_file())
    {
        Ok(())
    } else {
        Err(format!(
            "{} changed type; refresh the comparison",
            path.display()
        ))
    }
}

fn check_write_kind(path: &Path, kind: EntryKind) -> Result<(), String> {
    check_kind(path, kind)?;
    #[cfg(windows)]
    if path
        .canonicalize()
        .map_err(|err| format!("{}: {err}", path.display()))?
        != path
    {
        return Err(format!(
            "{} changed spelling; refresh the comparison",
            path.display()
        ));
    }
    Ok(())
}

fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if cfg!(windows) {
        if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            return rest.to_owned();
        }
    }
    raw.into_owned()
}

fn browse_node(scan: &FolderScan, node: &Node) -> Node {
    Node {
        id: node.id,
        parent: node.parent,
        name: node.name.clone(),
        path: node.path.clone(),
        side_paths: scan.display_paths(node),
        is_dir: node.is_dir,
        entries: node.entries.clone(),
        states: node.states,
        tree_states: node.tree_states,
        // Child IDs are paged separately. A single directory may have thousands.
        children: Vec::new(),
        error: node.error.clone(),
    }
}

fn page(scan: &FolderScan, ids: &[u32], offset: usize) -> FolderPage {
    let rows: Vec<_> = ids
        .iter()
        .skip(offset)
        .take(FOLDER_PAGE_SIZE)
        .filter_map(|id| scan.node(*id))
        .map(|node| browse_node(scan, node))
        .collect();
    let end = offset.saturating_add(rows.len());
    FolderPage {
        total: ids.len(),
        rows,
        next: (end < ids.len()).then_some(end),
    }
}

fn filtered_page(
    snapshot: &Snapshot,
    ids: &[u32],
    offset: usize,
    flat: bool,
    mask: u8,
) -> FolderPage {
    let mask = mask & FOLDER_ALL_STATES;
    if mask == FOLDER_ALL_STATES {
        return page(&snapshot.scan, ids, offset);
    }
    if mask == 0 {
        return page(&snapshot.scan, &[], 0);
    }
    let mut total = 0;
    let mut rows = Vec::new();
    let range = offset..offset.saturating_add(FOLDER_PAGE_SIZE);
    for &id in ids {
        if snapshot.filters.visible(id, flat, mask) {
            if range.contains(&total) {
                rows.push(browse_node(
                    &snapshot.scan,
                    &snapshot.scan.nodes[id as usize],
                ));
            }
            total += 1;
        }
    }
    let end = offset.saturating_add(rows.len());
    FolderPage {
        rows,
        total,
        next: (end < total).then_some(end),
    }
}

/// A row ID is valid only with this comparison and scan revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderRevision {
    pub session_id: u64,
    pub scan_revision: u64,
}

impl FolderSummary {
    pub fn revision(&self) -> FolderRevision {
        FolderRevision {
            session_id: self.session_id,
            scan_revision: self.scan_revision,
        }
    }
}

impl FolderStore {
    pub fn open(&self, paths: Vec<PathBuf>, options: ScanOptions) -> Result<FolderSummary, String> {
        self.open_with_first_page(paths, options, None)
    }

    /// Publish a read-only listing before content comparison. Only the returned
    /// summary registers a session that accepts page queries and write operations.
    pub fn open_with_first_page(
        &self,
        paths: Vec<PathBuf>,
        options: ScanOptions,
        publish: Option<&mut dyn FnMut(ccmp_fs::RootListing)>,
    ) -> Result<FolderSummary, String> {
        self.open_folder(paths, options, publish, false, None)
    }

    /// Publish provisional states as well as the initial read-only root listing.
    pub fn open_with_root_updates(
        &self,
        paths: Vec<PathBuf>,
        options: ScanOptions,
        publish: &mut dyn FnMut(ccmp_fs::RootListing),
    ) -> Result<FolderSummary, String> {
        self.open_folder(paths, options, Some(publish), true, None)
    }

    /// Publish read-only previews for a cancellable initial scan. Cancellation
    /// discards the scan without registering a session for paging or writes.
    pub fn open_with_cancellable_root_updates(
        &self,
        paths: Vec<PathBuf>,
        options: ScanOptions,
        cancel: &AtomicBool,
        publish: &mut dyn FnMut(ccmp_fs::RootListing),
    ) -> Result<FolderSummary, String> {
        self.open_folder(paths, options, Some(publish), true, Some(cancel))
    }

    fn open_folder(
        &self,
        paths: Vec<PathBuf>,
        options: ScanOptions,
        publish: Option<&mut dyn FnMut(ccmp_fs::RootListing)>,
        updates: bool,
        cancel: Option<&AtomicBool>,
    ) -> Result<FolderSummary, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let started = Instant::now();
        let mut source_leases = Vec::new();
        for path in &paths {
            check_cancelled(cancel)?;
            if let Some(lease) = self.lease_for_file(path)? {
                source_leases.push(lease);
            }
        }
        let mut session = FolderSession::open(id, paths, options, publish, updates, cancel)?;
        check_cancelled(cancel)?;
        session.source_leases = source_leases;
        self.insert(session, started)
    }

    /// Remove the comparison immediately. The caller may drop the returned
    /// lease on a worker so a large archive is cleaned up away from the UI.
    pub fn detach(&self, id: u64) -> Result<Option<Arc<dyn Send + Sync>>, String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "folder store unavailable")?
            .remove(&id);
        Ok(session.map(|session| session as Arc<dyn Send + Sync>))
    }

    pub fn refresh(
        &self,
        at: FolderRevision,
        options: Option<ScanOptions>,
    ) -> Result<FolderSummary, String> {
        self.refresh_scan(at, options, false, None)
    }

    /// Refresh an existing comparison while preserving its published snapshot
    /// and revision if cancellation is observed before the new scan is committed.
    pub fn refresh_cancellable(
        &self,
        at: FolderRevision,
        options: Option<ScanOptions>,
        cancel: &AtomicBool,
    ) -> Result<FolderSummary, String> {
        self.refresh_scan(at, options, false, Some(cancel))
    }

    /// Refresh from disk, rereading original archives on archive sides.
    pub fn refresh_sources(
        &self,
        at: FolderRevision,
        options: Option<ScanOptions>,
    ) -> Result<FolderSummary, String> {
        self.refresh_scan(at, options, true, None)
    }

    /// A cancelled reload leaves the published scan and its extractions intact.
    pub fn refresh_sources_cancellable(
        &self,
        at: FolderRevision,
        options: Option<ScanOptions>,
        cancel: &AtomicBool,
    ) -> Result<FolderSummary, String> {
        self.refresh_scan(at, options, true, Some(cancel))
    }

    fn refresh_scan(
        &self,
        at: FolderRevision,
        options: Option<ScanOptions>,
        reload_archives: bool,
        cancel: Option<&AtomicBool>,
    ) -> Result<FolderSummary, String> {
        let session = self.find(at.session_id)?;
        let _operation = session
            .operation
            .try_lock()
            .map_err(|_| "folder operation in progress")?;
        let started = Instant::now();
        let previous = session.get(at.scan_revision)?;
        let options = options.unwrap_or_else(|| previous.options.clone());
        if !reload_archives || session.archive_inputs.is_empty() {
            return session.rescan(previous, options, started, None, cancel);
        }

        let mut roots = ScanRoots {
            paths: previous.roots.paths.clone(),
            extractions: Vec::with_capacity(session.archive_inputs.len()),
        };
        for (side, source) in &session.archive_inputs {
            let extraction = extract_archive(source, cancel)?;
            roots.paths[*side] = extraction.0.clone();
            roots.extractions.push(extraction);
        }
        let scan = scan_roots(&roots, &options, cancel).map_err(|err| err.to_string())?;
        let snapshot = Snapshot {
            filters: Arc::new(FolderFilters::new(&scan, roots.paths.len())),
            roots: Arc::new(roots),
            scan: Arc::new(scan),
            revision: previous.revision + 1,
            options,
            failed_refresh: None,
        };
        let summary = session.summary(&snapshot, started, None);
        // Check the session is still registered before publishing the new roots.
        // The previous snapshot keeps large drops out of the registry lock.
        let sessions = self
            .sessions
            .lock()
            .map_err(|_| "folder store unavailable")?;
        if !sessions
            .get(&at.session_id)
            .is_some_and(|current| Arc::ptr_eq(current, &session))
        {
            return Err("folder comparison is closed".into());
        }
        check_cancelled(cancel)?;
        self.register_extractions(&snapshot.roots)?;
        session.publish(&snapshot, cancel)?;
        drop(sessions);
        drop(previous);
        Ok(summary)
    }

    pub fn children(
        &self,
        at: FolderRevision,
        parent: u32,
        offset: usize,
    ) -> Result<FolderPage, String> {
        self.filtered_children(at, parent, offset, FOLDER_ALL_STATES)
    }

    /// Page in filtered row order. A directory remains visible if a descendant matches.
    pub fn filtered_children(
        &self,
        at: FolderRevision,
        parent: u32,
        offset: usize,
        mask: u8,
    ) -> Result<FolderPage, String> {
        let snapshot = self.find(at.session_id)?.get(at.scan_revision)?;
        if snapshot.scan.node(parent).is_none() {
            return Err("folder row no longer exists".into());
        }
        let children = snapshot.scan.children(parent);
        let mask = mask & FOLDER_ALL_STATES;
        if children.len() > FOLDER_PAGE_SIZE && mask != 0 && mask != FOLDER_ALL_STATES {
            let ids = snapshot.filters.tree_page_index.get(
                (parent, mask),
                children
                    .iter()
                    .copied()
                    .filter(|id| snapshot.filters.visible(*id, false, mask)),
            );
            return Ok(page(&snapshot.scan, &ids, offset));
        }
        Ok(filtered_page(&snapshot, children, offset, false, mask))
    }

    pub fn flat(
        &self,
        at: FolderRevision,
        offset: usize,
        differing_only: bool,
    ) -> Result<FolderPage, String> {
        self.filtered_flat(at, offset, differing_only, FOLDER_ALL_STATES)
    }

    /// Page in filtered row order using the states of the flat rows themselves.
    pub fn filtered_flat(
        &self,
        at: FolderRevision,
        offset: usize,
        differing_only: bool,
        mask: u8,
    ) -> Result<FolderPage, String> {
        let snapshot = self.find(at.session_id)?.get(at.scan_revision)?;
        let mask = mask & FOLDER_ALL_STATES;
        if !differing_only && mask != 0 && mask != FOLDER_ALL_STATES {
            return Ok(page(
                &snapshot.scan,
                &snapshot.filters.flat_index(&snapshot.scan, mask),
                offset,
            ));
        }
        Ok(filtered_page(
            &snapshot,
            snapshot.scan.file_ids(differing_only),
            offset,
            true,
            mask,
        ))
    }

    /// Resolve saved relative paths against one scan, returning fresh row IDs.
    pub fn lookup_paths(
        &self,
        at: FolderRevision,
        paths: &[&str],
    ) -> Result<Vec<Option<Node>>, String> {
        let snapshot = self.find(at.session_id)?.get(at.scan_revision)?;
        Ok(paths
            .iter()
            .map(|path| {
                snapshot
                    .scan
                    .node_by_path(path)
                    .map(|n| browse_node(&snapshot.scan, n))
            })
            .collect())
    }

    /// Locate a row without transferring skipped pages. Tree locations run from
    /// the root listing down to the requested row; flat locations have one page.
    pub fn page_locations(
        &self,
        at: FolderRevision,
        id: u32,
        flat: bool,
    ) -> Result<Vec<FolderPageLocation>, String> {
        self.filtered_page_locations(at, id, flat, FOLDER_ALL_STATES)
    }

    pub fn filtered_page_locations(
        &self,
        at: FolderRevision,
        mut id: u32,
        flat: bool,
        mask: u8,
    ) -> Result<Vec<FolderPageLocation>, String> {
        let snapshot = self.find(at.session_id)?.get(at.scan_revision)?;
        let scan = &snapshot.scan;
        let mask = mask & FOLDER_ALL_STATES;
        let visible = |id| mask == FOLDER_ALL_STATES || snapshot.filters.visible(id, flat, mask);
        let offset = |index| index / FOLDER_PAGE_SIZE * FOLDER_PAGE_SIZE;
        if flat {
            let files = scan.file_ids(false);
            let index = files
                .binary_search(&id)
                .map_err(|_| "folder file row no longer exists")?;
            if !visible(id) {
                return Err("folder row is hidden by the status filters".into());
            }
            let index = if mask == FOLDER_ALL_STATES {
                index
            } else {
                snapshot
                    .filters
                    .flat_index(scan, mask)
                    .binary_search(&id)
                    .map_err(|_| "folder row has no filtered listing")?
            };
            return Ok(vec![FolderPageLocation {
                parent: None,
                offset: offset(index),
            }]);
        }
        let mut pages = Vec::new();
        while let Some(parent) = scan.node(id).ok_or("folder row no longer exists")?.parent {
            let index = scan
                .children(parent)
                .iter()
                .filter(|&&child| visible(child))
                .position(|child| *child == id)
                .ok_or("folder row has no listing")?;
            pages.push(FolderPageLocation {
                parent: Some(parent),
                offset: offset(index),
            });
            id = parent;
        }
        pages.reverse();
        Ok(pages)
    }

    pub fn file_path(
        &self,
        at: FolderRevision,
        node_id: u32,
        side: usize,
    ) -> Result<PathBuf, String> {
        let session = self.find(at.session_id)?;
        let snapshot = session.get(at.scan_revision)?;
        let path = Self::checked_file_path(&snapshot, node_id, side)?;
        self.find(at.session_id)?.get(at.scan_revision)?;
        Ok(path)
    }

    fn checked_file_path(
        snapshot: &Snapshot,
        node_id: u32,
        side: usize,
    ) -> Result<PathBuf, String> {
        let scan = &snapshot.scan;
        let node = scan.node(node_id).ok_or("folder row no longer exists")?;
        let kind = node
            .entries
            .get(side)
            .and_then(Option::as_ref)
            .map(|entry| entry.kind);
        if kind != Some(EntryKind::File) {
            return Err("select a regular file to compare".into());
        }
        let path = scan
            .entry_path(node_id, side)
            .ok_or("file is missing on this side")?;
        ccmp_fs::check_write_path(&snapshot.roots.paths[side], path)
            .map_err(|err| err.to_string())?;
        check_kind(path, EntryKind::File)?;
        Ok(path.to_owned())
    }

    /// Resolve the marked rows, or all known content differences, from one scan.
    /// Check the complete selection before returning any paths to the UI.
    pub fn comparison_batch(
        &self,
        at: FolderRevision,
        marked: Option<&[u32]>,
    ) -> Result<FolderComparisonBatch, String> {
        let session = self.find(at.session_id)?;
        let snapshot = session.get(at.scan_revision)?;
        let scan = &snapshot.scan;
        if marked.is_none() && scan.counts.comparable_modified > FOLDER_COMPARISON_LIMIT as u64 {
            return Ok(FolderComparisonBatch {
                total: scan.counts.comparable_modified as usize,
                limit: FOLDER_COMPARISON_LIMIT,
                comparisons: Vec::new(),
            });
        }
        let mut seen = std::collections::HashSet::new();
        let mut candidates = Vec::new();
        let mut total = 0;
        for &id in marked.unwrap_or_else(|| scan.file_ids(true)) {
            if marked.is_some() && !seen.insert(id) {
                continue;
            }
            let node = scan.node(id).ok_or("folder row no longer exists")?;
            if node.regular_file_sides().nth(1).is_some() {
                total += 1;
                if total <= FOLDER_COMPARISON_LIMIT {
                    candidates.push(node);
                }
            }
        }
        let mut comparisons = Vec::new();
        if total <= FOLDER_COMPARISON_LIMIT {
            for node in candidates {
                let paths = node
                    .regular_file_sides()
                    .map(|side| Self::checked_file_path(&snapshot, node.id, side))
                    .collect::<Result<_, _>>()?;
                comparisons.push((node.id, paths));
            }
        }
        self.find(at.session_id)?.get(at.scan_revision)?;
        Ok(FolderComparisonBatch {
            total,
            limit: FOLDER_COMPARISON_LIMIT,
            comparisons,
        })
    }

    pub fn preview(
        &self,
        at: FolderRevision,
        node_id: u32,
        side: usize,
        destination: Option<usize>,
    ) -> Result<FolderPreview, String> {
        let session = self.find(at.session_id)?;
        let _operation = session
            .operation
            .try_lock()
            .map_err(|_| "folder operation in progress")?;
        let snapshot = session.get(at.scan_revision)?;
        let mut confirmation = session
            .confirmation
            .lock()
            .map_err(|_| "folder confirmation unavailable")?;
        *confirmation = None;
        let (source, target, overwrite) =
            session.write_paths(&snapshot, node_id, side, destination)?;
        let ignore_case = snapshot.options.ignore_case;
        let source_stamp = EntryStamp::read(
            &source,
            if target.is_some() {
                StampMode::CopySource { ignore_case }
            } else {
                StampMode::Delete
            },
        )?;
        let target_stamp = if overwrite {
            target
                .as_deref()
                .map(|path| {
                    EntryStamp::read(
                        path,
                        StampMode::CopyTarget {
                            source: &source,
                            ignore_case,
                        },
                    )
                })
                .transpose()?
        } else {
            None
        };
        let id = self.next_confirmation.fetch_add(1, Ordering::Relaxed) + 1;
        *confirmation = Some(PendingWrite {
            id,
            revision: at.scan_revision,
            node: node_id,
            side,
            destination,
            source: source_stamp,
            target: target_stamp,
        });
        Ok(FolderPreview {
            source: display_path(&source),
            target: target.as_deref().map(display_path),
            overwrite,
            confirmation_id: id,
        })
    }

    pub fn copy(
        &self,
        at: FolderRevision,
        node_id: u32,
        from: usize,
        to: usize,
        overwrite: bool,
        confirmation_id: u64,
    ) -> Result<FolderSummary, String> {
        let session = self.find(at.session_id)?;
        mutate(
            &session,
            at.scan_revision,
            node_id,
            from,
            Some(to),
            overwrite,
            confirmation_id,
        )
    }

    pub fn delete(
        &self,
        at: FolderRevision,
        node_id: u32,
        side: usize,
        confirmation_id: u64,
    ) -> Result<FolderSummary, String> {
        let session = self.find(at.session_id)?;
        mutate(
            &session,
            at.scan_revision,
            node_id,
            side,
            None,
            false,
            confirmation_id,
        )
    }
}

fn mutate(
    session: &FolderSession,
    revision: u64,
    node_id: u32,
    side: usize,
    destination: Option<usize>,
    overwrite: bool,
    confirmation_id: u64,
) -> Result<FolderSummary, String> {
    let _operation = session
        .operation
        .try_lock()
        .map_err(|_| "folder operation in progress")?;
    let started = Instant::now();
    let snapshot = session.get(revision)?;
    // Separate sessions can address the same tree, including through nested roots.
    // Serialize the final filesystem checks and the write, then scan independently.
    static FOLDER_WRITE: Mutex<()> = Mutex::new(());
    let write_guard = FOLDER_WRITE
        .lock()
        .map_err(|_| "folder write lock unavailable")?;
    let pending = {
        let mut confirmations = session
            .confirmation
            .lock()
            .map_err(|_| "folder confirmation unavailable")?;
        if !confirmations.as_ref().is_some_and(|pending| {
            pending.id == confirmation_id
                && pending.revision == revision
                && pending.node == node_id
                && pending.side == side
                && pending.destination == destination
        }) {
            return Err(FOLDER_CONFIRMATION_EXPIRED.into());
        }
        confirmations.take().unwrap()
    };
    let (source, target, existing) = session.write_paths(&snapshot, node_id, side, destination)?;
    if target.is_some() && existing && !overwrite {
        return Err("the copy would overwrite an existing entry".into());
    }
    let ignore_case = snapshot.options.ignore_case;
    let mut plan = ccmp_fs::CopyPlan::default();
    let current_target = if existing {
        target
            .as_deref()
            .map(|path| {
                EntryStamp::read_with_plan(
                    path,
                    StampMode::CopyTarget {
                        source: &source,
                        ignore_case,
                    },
                    Some(&mut plan),
                )
            })
            .transpose()?
    } else {
        None
    };
    let mode = if target.is_some() {
        StampMode::CopySource { ignore_case }
    } else {
        StampMode::Delete
    };
    if pending.target != current_target
        || pending.source
            != EntryStamp::read_with_plan(&source, mode, target.is_some().then_some(&mut plan))?
    {
        return Err(FOLDER_ENTRY_CHANGED.into());
    }
    let error = match destination.zip(target) {
        Some((to, target)) => ccmp_fs::copy_confirmed_path(
            &source,
            &target,
            &snapshot.roots.paths[side],
            &snapshot.roots.paths[to],
            &plan,
        ),
        None => {
            let identity = pending.source.identity.ok_or("missing deletion identity")?;
            ccmp_fs::check_write_path(&snapshot.roots.paths[side], &source)
                .and_then(|()| ccmp_fs::trash_confirmed_path(&source, identity))
        }
    }
    .err()
    .map(|err| err.to_string());
    drop(write_guard);
    let options = snapshot.options.clone();
    session.rescan(snapshot, options, started, error, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_snapshot_tracks_nested_bytes_and_absent_relative_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let directory = Path::new("work");
        let nested = directory.join("nested");
        let child = nested.join("entry.txt");
        fs::create_dir_all(root.join(&nested)).unwrap();
        assert!(RemovalSnapshot::capture(root, Path::new("../outside")).is_err());
        assert!(RemovalSnapshot::capture(root, root).is_err());

        let missing = RemovalSnapshot::capture(root, &child).unwrap();
        assert!(!missing.exists());
        fs::write(root.join(&child), "existing").unwrap();
        let existing = RemovalSnapshot::capture(root, &child).unwrap();
        assert!(existing.exists() && existing != missing);
        let before = RemovalSnapshot::capture(root, directory).unwrap();
        assert!(RemovalSnapshot::capture(root, directory).unwrap() == before);
        fs::write(root.join(&child), "modified").unwrap();
        assert!(RemovalSnapshot::capture(root, directory).unwrap() != before);
    }

    #[test]
    fn exclusion_input_preserves_patterns_when_the_saved_list_is_reopened() {
        let samples: Vec<(String, Vec<String>)> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/folder-exclusions.json"
        ))
        .unwrap();
        for (input, patterns) in samples {
            assert_eq!(crate::parse_exclusion_patterns(&input), patterns, "{input}");
            assert_eq!(
                crate::parse_exclusion_patterns(&patterns.join(", ")),
                patterns,
                "{input}"
            );
        }
    }

    #[test]
    fn cancelled_folder_open_does_not_register_a_writable_session() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| dir.path().join(side));
        for (root, text) in roots.iter().zip(["one", "two"]) {
            fs::create_dir(root).unwrap();
            fs::write(root.join("test.txt"), text).unwrap();
        }
        let store = FolderStore::default();
        let cancel = AtomicBool::new(false);
        let result = store.open_with_cancellable_root_updates(
            roots.to_vec(),
            ScanOptions::default(),
            &cancel,
            &mut |_| cancel.store(true, Ordering::Relaxed),
        );
        assert_eq!(result.unwrap_err(), ccmp_fs::FsError::Cancelled.to_string());
        assert!(store.sessions.lock().unwrap().is_empty());
        let retry = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        assert_eq!(retry.counts.modified, 1);
        assert!(!retry.readonly);
    }

    #[test]
    fn cancelled_refresh_keeps_the_published_scan_and_its_options() {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for (root, text) in roots.iter().zip(["one", "two"]) {
            fs::create_dir(root).unwrap();
            fs::write(root.join("test.txt"), text).unwrap();
        }
        let store = FolderStore::default();
        let before = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let at = before.revision();
        let options = ScanOptions {
            excludes: vec!["*.txt".into()],
            ..Default::default()
        };
        let cancel = AtomicBool::new(true);
        let error = store
            .refresh_cancellable(at, Some(options.clone()), &cancel)
            .unwrap_err();
        assert_eq!(error, ccmp_fs::FsError::Cancelled.to_string());
        assert_eq!(store.flat(at, 0, false).unwrap().total, 1);
        assert!(!store.inputs_readonly(Some(at.session_id)).unwrap());
        let session = store.find(at.session_id).unwrap();
        assert!(
            session
                .get(at.scan_revision)
                .unwrap()
                .options
                .excludes
                .is_empty()
        );

        cancel.store(false, Ordering::Relaxed);
        let after = store
            .refresh_cancellable(at, Some(options), &cancel)
            .unwrap();
        assert_eq!(after.session_id, at.session_id);
        assert_eq!(after.scan_revision, at.scan_revision + 1);
        assert_eq!(store.flat(after.revision(), 0, false).unwrap().total, 0);
        assert!(store.flat(at, 0, false).is_err());
    }

    #[test]
    fn partial_first_page_has_no_writable_session_and_preserves_the_completed_tab() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| dir.path().join(side));
        for root in &roots {
            fs::create_dir(root).unwrap();
            for name in ["one", "two"] {
                fs::write(root.join(name), "disk").unwrap();
            }
        }
        let store = FolderStore::default();
        let previous = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let next = FolderRevision {
            session_id: previous.session_id + 1,
            scan_revision: 1,
        };
        let limited = store
            .open_with_first_page(
                roots.to_vec(),
                ScanOptions {
                    max_entries: 1,
                    ..Default::default()
                },
                Some(&mut |page| {
                    assert!(!page.complete && !page.rows.is_empty());
                    assert!(page.rows.iter().all(|row| row.states == [None; 3]));
                    assert!(store.children(next, 0, 0).is_err());
                    assert!(store.preview(next, 1, 0, None).is_err());
                    assert_eq!(
                        store
                            .children(previous.revision(), 0, 0)
                            .unwrap()
                            .rows
                            .len(),
                        2
                    );
                }),
            )
            .unwrap();
        assert_eq!(limited.revision(), next);
        assert!(limited.readonly && !limited.problems.is_empty());
        assert!(
            store
                .preview(next, limited.children[0].id, 0, None)
                .is_err()
        );
        assert_eq!(fs::read(roots[0].join("one")).unwrap(), b"disk");
    }

    #[test]
    #[cfg(windows)]
    fn a_content_share_violation_blocks_writes_until_refresh() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| dir.path().join(name));
        for (root, contents) in roots.iter().zip([b"left", b"rght"]) {
            fs::create_dir(root).unwrap();
            fs::write(root.join("held.txt"), b"same length").unwrap();
            fs::write(root.join("other.txt"), contents).unwrap();
        }
        let store = FolderStore::default();
        let original = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let initial = original.revision();
        let selected = original
            .children
            .iter()
            .find(|row| row.name == "other.txt")
            .unwrap()
            .id;
        let pending = store.preview(initial, selected, 0, Some(1)).unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(roots[1].join("held.txt"))
            .unwrap();
        let incomplete = store.refresh(initial, None).unwrap();
        let at = incomplete.revision();
        let unreadable = incomplete
            .children
            .iter()
            .find(|row| row.name == "held.txt")
            .unwrap();
        let other = incomplete
            .children
            .iter()
            .find(|row| row.name == "other.txt")
            .unwrap();
        assert!(incomplete.readonly);
        assert!(
            incomplete
                .problems
                .iter()
                .any(|problem| problem.contains("held.txt"))
        );
        assert_eq!(unreadable.states[..2], [FileState::Error; 2]);
        assert_eq!(other.states[..2], [FileState::Modified; 2]);
        assert!(store.preview(at, other.id, 0, Some(1)).is_err());
        assert!(store.preview(at, other.id, 0, None).is_err());
        assert!(
            store
                .copy(initial, selected, 0, 1, true, pending.confirmation_id)
                .is_err()
        );
        assert!(
            store
                .copy(at, other.id, 0, 1, true, pending.confirmation_id)
                .is_err()
        );
        assert!(
            store
                .delete(at, other.id, 0, pending.confirmation_id)
                .is_err()
        );
        assert_eq!(fs::read(roots[0].join("other.txt")).unwrap(), b"left");
        assert_eq!(fs::read(roots[1].join("other.txt")).unwrap(), b"rght");

        drop(held);
        let complete = store.refresh(at, None).unwrap();
        assert!(!complete.readonly && complete.problems.is_empty());
        assert!(store.preview(at, other.id, 0, Some(1)).is_err());
        let at = complete.revision();
        let other = complete
            .children
            .iter()
            .find(|row| row.name == "other.txt")
            .unwrap();
        let copy = store.preview(at, other.id, 0, Some(1)).unwrap();
        assert!(copy.overwrite);
        store
            .copy(at, other.id, 0, 1, copy.overwrite, copy.confirmation_id)
            .unwrap();
        assert_eq!(fs::read(roots[1].join("other.txt")).unwrap(), b"left");
    }

    #[test]
    fn batch_limit_counts_regular_file_pairs_and_resolves_the_whole_revision() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| dir.path().join(name));
        for (i, root) in roots.iter().enumerate() {
            fs::create_dir(root).unwrap();
            for n in 0..FOLDER_COMPARISON_LIMIT {
                fs::write(root.join(format!("{n:02}.txt")), [i as u8]).unwrap();
            }
            let target = dir.path().join(format!("target{i}"));
            fs::create_dir(&target).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, root.join("link")).unwrap();
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // Local NTFS junctions exercise link differences without symlink privileges.
                let out = std::process::Command::new("cmd.exe")
                    .current_dir(root)
                    .args([
                        "/d",
                        "/c",
                        "mklink",
                        "/J",
                        "link",
                        &format!("..\\target{i}"),
                    ])
                    .creation_flags(0x0800_0000)
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
        fs::write(roots[0].join("only-left"), b"left").unwrap();
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let at = summary.revision();
        let id = |name: &str| {
            summary
                .children
                .iter()
                .find(|node| node.name == name)
                .unwrap()
                .id
        };
        assert_eq!(summary.counts.modified, FOLDER_COMPARISON_LIMIT as u64 + 1);
        assert_eq!(
            summary.counts.comparable_modified,
            FOLDER_COMPARISON_LIMIT as u64
        );
        assert_eq!(
            store.flat(at, 0, true).unwrap().total,
            FOLDER_COMPARISON_LIMIT + 1
        );
        let all = store.comparison_batch(at, None).unwrap();
        assert_eq!((all.total, all.comparisons.len()), (all.limit, all.limit));
        let ordered = [
            id("01.txt"),
            id("link"),
            id("only-left"),
            id("00.txt"),
            id("01.txt"),
        ];
        let selected = store.comparison_batch(at, Some(&ordered)).unwrap();
        assert_eq!(selected.total, 2);
        assert_eq!(selected.comparisons.len(), 2);
        for ((row, paths), name) in selected.comparisons.iter().zip(["01.txt", "00.txt"]) {
            assert_eq!(*row, id(name));
            assert_eq!(paths.len(), roots.len());
            for (side, path) in paths.iter().enumerate() {
                assert_eq!(
                    path.canonicalize().unwrap(),
                    roots[side].join(name).canonicalize().unwrap()
                );
                assert_eq!(fs::read(path).unwrap(), [side as u8]);
            }
        }
        assert!(
            store
                .comparison_batch(at, Some(&[id("00.txt"), u32::MAX]))
                .is_err()
        );
        fs::remove_file(roots[1].join("00.txt")).unwrap();
        assert!(store.comparison_batch(at, Some(&ordered)).is_err());
        fs::write(roots[1].join("00.txt"), b"right").unwrap();
        for (i, root) in roots.iter().enumerate() {
            fs::write(root.join("extra"), [i as u8]).unwrap();
        }
        let next = store.refresh(at, None).unwrap().revision();
        assert!(store.comparison_batch(at, None).is_err());
        let over = store.comparison_batch(next, None).unwrap();
        assert_eq!(over.total, over.limit + 1);
        assert!(over.comparisons.is_empty());
    }

    #[test]
    fn recursive_copy_checks_nested_source_and_target_before_writing_any_file() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| dir.path().join(name));
        let nested = roots.each_ref().map(|root| root.join("src/模块/deep.txt"));
        for (i, path) in nested.iter().enumerate() {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, if i == 0 { b"left" } else { b"base" }).unwrap();
            fs::write(roots[i].join("src/other.txt"), [i as u8]).unwrap();
        }
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let at = summary.revision();
        let row = summary.children[0].id;
        for side in [0, 1] {
            let token = store.preview(at, row, 0, Some(1)).unwrap().confirmation_id;
            fs::write(&nested[side], if side == 0 { b"next" } else { b"edit" }).unwrap();
            assert!(
                store
                    .copy(at, row, 0, 1, true, token)
                    .unwrap_err()
                    .contains("changed")
            );
            assert_eq!(
                fs::read(&nested[1]).unwrap(),
                if side == 0 { b"base" } else { b"edit" }
            );
            assert_eq!(fs::read(roots[1].join("src/other.txt")).unwrap(), [1]);
        }
        let token = store.preview(at, row, 0, Some(1)).unwrap().confirmation_id;
        fs::create_dir(roots[1].join("src/target-only")).unwrap();
        let retained = roots[1].join("src/target-only/local.txt");
        fs::write(&retained, b"keep this file").unwrap();
        store.copy(at, row, 0, 1, true, token).unwrap();
        assert_eq!(fs::read(&nested[1]).unwrap(), b"next");
        assert_eq!(fs::read(roots[1].join("src/other.txt")).unwrap(), [0]);
        assert_eq!(fs::read(retained).unwrap(), b"keep this file");
    }

    #[test]
    fn recursive_copy_preserves_existing_names_in_ignore_case_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        let source = roots[0].join("src/MODULE");
        let target = roots[1].join("src/Module");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(source.join("README.md"), b"new content").unwrap();
        fs::write(source.join("新File.txt"), b"create this").unwrap();
        fs::write(target.join("ReadMe.md"), b"previous").unwrap();
        fs::write(target.join("local.txt"), b"keep this").unwrap();

        let store = FolderStore::default();
        if target.join("README.md").exists() {
            let strict = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
            let error = store
                .preview(strict.revision(), strict.children[0].id, 0, Some(1))
                .err()
                .unwrap();
            assert!(error.contains("different spelling"), "{error}");
            assert_eq!(fs::read(target.join("ReadMe.md")).unwrap(), b"previous");
        }
        let summary = store
            .open(
                roots.to_vec(),
                ScanOptions {
                    ignore_case: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let revision = summary.revision();
        let folder = summary.children[0].id;
        let preview = store.preview(revision, folder, 0, Some(1)).unwrap();
        assert_eq!(
            preview.target.as_deref(),
            Some(display_path(&roots[1].canonicalize().unwrap().join("src")).as_str())
        );
        fs::rename(target.join("ReadMe.md"), target.join("move-for-test")).unwrap();
        fs::rename(target.join("move-for-test"), target.join("readme.md")).unwrap();
        let stale = store
            .copy(revision, folder, 0, 1, true, preview.confirmation_id)
            .unwrap_err();
        assert!(stale.contains("changed"), "{stale}");
        assert_eq!(fs::read(target.join("readme.md")).unwrap(), b"previous");
        let preview = store.preview(revision, folder, 0, Some(1)).unwrap();
        let next = store
            .copy(revision, folder, 0, 1, true, preview.confirmation_id)
            .unwrap();
        assert!(next.action_error.is_none(), "{:?}", next.action_error);
        assert!(!next.readonly, "{:?}", next.problems);
        assert_eq!(next.counts.modified, 0);
        let names = |directory: &Path| {
            let mut names = fs::read_dir(directory)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            names.sort_unstable();
            names
        };
        assert_eq!(names(&roots[1]), ["src"]);
        assert_eq!(names(&roots[1].join("src")), ["Module"]);
        assert_eq!(names(&target), ["local.txt", "readme.md", "新File.txt"]);
        assert_eq!(fs::read(target.join("readme.md")).unwrap(), b"new content");
        assert_eq!(fs::read(target.join("local.txt")).unwrap(), b"keep this");
        assert_eq!(fs::read(target.join("新File.txt")).unwrap(), b"create this");
    }

    #[test]
    fn renaming_the_selected_copy_target_requires_a_new_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for path in &roots {
            fs::create_dir(path).unwrap();
        }
        fs::write(roots[0].join("readme.txt"), b"source").unwrap();
        let original = roots[1].join("ReadMe.txt");
        fs::write(&original, b"target").unwrap();
        let store = FolderStore::default();
        let summary = store
            .open(
                roots.to_vec(),
                ScanOptions {
                    ignore_case: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let revision = summary.revision();
        let file = summary.children[0].id;
        let preview = store.preview(revision, file, 0, Some(1)).unwrap();
        let intermediate = roots[1].join("move-for-test");
        let renamed = roots[1].join("README.txt");
        fs::rename(&original, &intermediate).unwrap();
        fs::rename(&intermediate, &renamed).unwrap();
        assert!(
            store
                .copy(revision, file, 0, 1, true, preview.confirmation_id)
                .is_err()
        );
        assert_eq!(fs::read(&renamed).unwrap(), b"target");
        let next = store.refresh(revision, None).unwrap();
        let file = next.children[0].id;
        let preview = store.preview(next.revision(), file, 0, Some(1)).unwrap();
        let expected = roots[1].canonicalize().unwrap().join("README.txt");
        assert_eq!(
            preview.target.as_deref(),
            Some(display_path(&expected).as_str())
        );
        let result = store
            .copy(next.revision(), file, 0, 1, true, preview.confirmation_id)
            .unwrap();
        assert!(result.action_error.is_none());
        assert_eq!(
            fs::read_dir(&roots[1])
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .file_name(),
            "README.txt"
        );
        assert_eq!(fs::read(&renamed).unwrap(), b"source");
    }

    #[test]
    fn nested_copy_type_conflict_is_reported_before_any_sibling_is_written() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir_all(root.join("src")).unwrap();
        }
        fs::write(roots[0].join("src/a.txt"), b"source").unwrap();
        fs::write(roots[1].join("src/a.txt"), b"original").unwrap();
        fs::write(roots[0].join("src/z"), []).unwrap();
        fs::create_dir(roots[1].join("src/z")).unwrap();
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let row = summary.children[0].id;
        for (from, to) in [(0, 1), (1, 0)] {
            let error = store
                .preview(summary.revision(), row, from, Some(to))
                .err()
                .unwrap();
            assert!(error.contains("types conflict"), "{error}");
        }
        assert_eq!(fs::read(roots[1].join("src/a.txt")).unwrap(), b"original");
    }

    #[test]
    fn confirmation_detects_large_same_size_rewrite_with_restored_mtime() {
        use std::io::{Seek, SeekFrom, Write};
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| dir.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        fs::write(roots[0].join("large.bin"), b"replacement").unwrap();
        let path = roots[1].join("large.bin");
        fs::File::create(&path)
            .unwrap()
            .set_len(4 * 1024 * 1024 + 1)
            .unwrap();
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let at = summary.revision();
        let row = summary.children[0].id;
        let token = store.preview(at, row, 0, Some(1)).unwrap().confirmation_id;
        let time = fs::metadata(&path).unwrap().modified().unwrap();
        let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::End(-1)).unwrap();
        file.write_all(&[42]).unwrap();
        file.set_modified(time).unwrap();
        drop(file);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), time);
        assert!(
            store
                .copy(at, row, 0, 1, true, token)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(fs::read(path).unwrap().last(), Some(&42));
    }

    #[test]
    fn folder_delete_rejects_a_change_to_a_descendant_excluded_from_the_list() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir_all(root.join("src/sub")).unwrap();
        }
        let hidden = roots[0].join("src/sub/notes.bak");
        fs::write(&hidden, b"original").unwrap();
        let store = FolderStore::default();
        let summary = store
            .open(
                roots.to_vec(),
                ScanOptions {
                    excludes: vec!["*.bak".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        let at = summary.revision();
        assert_eq!(store.flat(at, 0, false).unwrap().total, 0);
        let row = summary.children[0].id;
        let token = store.preview(at, row, 0, None).unwrap().confirmation_id;
        fs::write(&hidden, b"new data").unwrap();
        assert!(
            store
                .delete(at, row, 0, token)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(fs::read(hidden).unwrap(), b"new data");
    }

    #[cfg(windows)]
    fn replace_file_with_same_bytes_and_times(path: &Path, detached: &Path) {
        use std::os::windows::fs::FileTimesExt;
        let original = fs::metadata(path).unwrap();
        fs::rename(path, detached).unwrap();
        fs::write(path, fs::read(detached).unwrap()).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_created(original.created().unwrap())
                    .set_modified(original.modified().unwrap()),
            )
            .unwrap();
        let replacement = fs::metadata(path).unwrap();
        assert_eq!(original.created().unwrap(), replacement.created().unwrap());
        assert_eq!(
            original.modified().unwrap(),
            replacement.modified().unwrap()
        );
        assert_ne!(
            EntryIdentity::at(path).unwrap(),
            EntryIdentity::at(detached).unwrap()
        );
    }

    #[cfg(windows)]
    #[test]
    fn overwrite_confirmation_rejects_a_replaced_nested_target_with_identical_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| temp.path().join(name));
        for root in &roots {
            fs::create_dir_all(root.join("group")).unwrap();
        }
        let source = roots[0].join("group/item.txt");
        let target = roots[1].join("group/item.txt");
        fs::write(source, b"new contents").unwrap();
        fs::write(&target, b"prior contents").unwrap();
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let at = summary.revision();
        let row = summary.children[0].id;
        let token = store.preview(at, row, 0, Some(1)).unwrap().confirmation_id;
        replace_file_with_same_bytes_and_times(&target, &temp.path().join("detached"));
        assert!(
            store
                .copy(at, row, 0, 1, true, token)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(fs::read(&target).unwrap(), b"prior contents");
    }

    #[cfg(windows)]
    #[test]
    fn deletion_confirmations_reject_a_same_bytes_and_times_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| temp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let relative = Path::new("item.txt");
        let path = roots[0].join(relative);
        let detached = temp.path().join("original.txt");
        fs::write(&path, b"same bytes").unwrap();
        let removal = RemovalSnapshot::capture(&roots[0], relative).unwrap();
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let at = summary.revision();
        let row = summary.children[0].id;
        let token = store.preview(at, row, 0, None).unwrap().confirmation_id;

        replace_file_with_same_bytes_and_times(&path, &detached);

        assert!(RemovalSnapshot::capture(&roots[0], relative).unwrap() != removal);
        assert!(
            store
                .delete(at, row, 0, token)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(fs::read(path).unwrap(), b"same bytes");
        assert_eq!(fs::read(detached).unwrap(), b"same bytes");
    }

    #[cfg(windows)]
    #[test]
    fn directory_deletion_confirmation_tracks_replaced_hidden_objects() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| temp.path().join(name));
        for root in &roots {
            fs::create_dir_all(root.join("dir")).unwrap();
        }
        let directory = roots[0].join("dir");
        let hidden = directory.join("ignored.bak");
        let detached = temp.path().join("original.bak");
        fs::write(&hidden, b"same bytes").unwrap();
        let modified = fs::metadata(&directory).unwrap().modified().unwrap();
        let store = FolderStore::default();
        let summary = store
            .open(
                roots.to_vec(),
                ScanOptions {
                    excludes: vec!["*.bak".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        let at = summary.revision();
        assert_eq!(store.flat(at, 0, false).unwrap().total, 0);
        let row = summary.children[0].id;
        let token = store.preview(at, row, 0, None).unwrap().confirmation_id;

        replace_file_with_same_bytes_and_times(&hidden, &detached);
        fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&directory)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(
            fs::metadata(&directory).unwrap().modified().unwrap(),
            modified
        );

        assert!(
            store
                .delete(at, row, 0, token)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(fs::read(hidden).unwrap(), b"same bytes");
    }

    #[cfg(unix)]
    #[test]
    fn directory_confirmation_tracks_link_targets_without_reading_through_links() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("tree");
        fs::create_dir(&root).unwrap();
        let link = root.join("loop");
        symlink(&root, &link).unwrap();
        let before = confirmation_digest(&root, StampMode::Delete, None).unwrap();
        fs::rename(&link, dir.path().join("detached-link")).unwrap();
        symlink(&root, &link).unwrap();
        assert_ne!(
            confirmation_digest(&root, StampMode::Delete, None).unwrap(),
            before
        );
        fs::remove_file(&link).unwrap();
        symlink(dir.path().join("absent"), &link).unwrap();
        assert_ne!(
            confirmation_digest(&root, StampMode::Delete, None).unwrap(),
            before
        );
    }

    #[test]
    fn copy_and_delete_require_current_confirmation_and_leave_changed_entries_alone() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        for root in [&left, &right] {
            std::fs::create_dir(root).unwrap();
        }
        let source = left.join("file.txt");
        let target = right.join("file.txt");
        std::fs::write(&source, b"left").unwrap();
        std::fs::write(&target, b"base").unwrap();
        let store = FolderStore::default();
        let summary = store
            .open(vec![left, right], ScanOptions::default())
            .unwrap();
        let row = summary.children[0].id;
        let at = summary.revision();
        assert!(store.copy(at, row, 0, 1, true, 0).is_err());
        let previous = store.preview(at, row, 0, Some(1)).unwrap();
        let preview = store.preview(at, row, 0, Some(1)).unwrap();
        assert!(
            store
                .copy(at, row, 0, 1, true, previous.confirmation_id)
                .is_err()
        );
        std::fs::write(&target, b"edit").unwrap();
        assert!(
            store
                .copy(at, row, 0, 1, true, preview.confirmation_id)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"edit");
        let delete = store.preview(at, row, 0, None).unwrap();
        std::fs::write(&source, b"next").unwrap();
        assert!(
            store
                .delete(at, row, 0, delete.confirmation_id)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(std::fs::read(&source).unwrap(), b"next");
        let fresh = store.preview(at, row, 0, Some(1)).unwrap();
        let refreshed = store
            .copy(at, row, 0, 1, true, fresh.confirmation_id)
            .unwrap();
        assert!(refreshed.scan_revision > at.scan_revision);
        assert_eq!(std::fs::read(&target).unwrap(), b"next");
        assert!(
            store
                .copy(refreshed.revision(), row, 0, 1, true, fresh.confirmation_id)
                .is_err()
        );
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_folder_delete_cannot_move_a_literal_name_as_its_ordinary_sibling() {
        let temp = tempfile::tempdir().unwrap();
        let [left, right] = ["left", "right"].map(|dir| temp.path().join(dir));
        for root in [&left, &right] {
            fs::create_dir(root).unwrap();
        }
        let exact = left.canonicalize().unwrap();
        let ordinary = exact.join("entry");
        let literal = exact.join("entry.");
        fs::write(&ordinary, b"ordinary").unwrap();
        fs::write(&literal, b"literal").unwrap();
        let store = FolderStore::default();
        let summary = store
            .open(vec![left, right], ScanOptions::default())
            .unwrap();
        let at = summary.revision();
        let row = summary
            .children
            .iter()
            .find(|node| node.name == "entry.")
            .unwrap()
            .id;
        let preview = store.preview(at, row, 0, None).unwrap();
        assert_eq!(Path::new(&preview.source).file_name(), literal.file_name());
        let next = store.delete(at, row, 0, preview.confirmation_id).unwrap();
        assert!(
            next.action_error
                .as_deref()
                .is_some_and(|error| error.contains("cannot safely identify this exact path"))
        );
        assert_eq!(fs::read(ordinary).unwrap(), b"ordinary");
        assert_eq!(fs::read(&literal).unwrap(), b"literal");
        assert_eq!(next.scan_revision, at.scan_revision + 1);
        assert!(store.delete(at, row, 0, preview.confirmation_id).is_err());
        fs::remove_file(literal).unwrap();
    }

    #[test]
    fn archive_child_tabs_keep_the_extraction_alive_after_the_folder_closes() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("left.tar");
        let mut tar = tar::Builder::new(std::fs::File::create(&archive).unwrap());
        let bytes = b"archived\n";
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        tar.append_data(&mut header, "sample.txt", bytes.as_slice())
            .unwrap();
        drop(tar.into_inner().unwrap());
        let right = tmp.path().join("right");
        std::fs::create_dir(&right).unwrap();
        std::fs::write(right.join("sample.txt"), "other\n").unwrap();

        let docs = crate::AppState::new();
        let store = &docs.folders;
        let summary = store
            .open(vec![archive, right], ScanOptions::default())
            .unwrap();
        assert!(summary.readonly);
        let row = summary.children[0].id;
        let at = summary.revision();
        let paths = [
            store.file_path(at, row, 0).unwrap(),
            store.file_path(at, row, 1).unwrap(),
        ];
        let tree = Arc::downgrade(&store.find(at.session_id).unwrap());
        assert!(store.inputs_readonly(Some(at.session_id)).unwrap());
        let selected = store.lease_for_file(&paths[0]).unwrap().unwrap();
        assert!(store.lease_for_file(&paths[1]).unwrap().is_none());
        let pair = crate::register_files(
            &docs,
            paths.each_ref().map(PathBuf::as_path),
            crate::LoadTextOptions {
                protected: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert!(
            pair.iter()
                .all(|doc| doc.meta.readonly && doc.meta.protected)
        );
        assert!(store.preview(at, row, 0, Some(1)).is_err());
        drop(store.detach(at.session_id).unwrap());
        assert!(tree.upgrade().is_none());
        assert!(store.children(at, summary.root, 0).is_err());
        assert_eq!(std::fs::read(&paths[0]).unwrap(), bytes);
        docs.remove(pair[0].meta.doc_id);
        assert!(paths[0].is_file());
        drop(selected);
        assert!(!paths[0].exists());
        assert!(paths[1].is_file());
        docs.remove(pair[1].meta.doc_id);
    }

    #[test]
    fn reopening_extracted_roots_keeps_them_readonly_and_rejects_temporary_save_destinations() {
        use crate::{AppState, LoadTextOptions, Utf8Edit, register_files};
        let tmp = tempfile::tempdir().unwrap();
        let disk = tmp.path().join("disk");
        fs::create_dir(&disk).unwrap();
        let file = disk.join("work.txt");
        fs::write(&file, b"original").unwrap();
        let tar_path = tmp.path().join("input.tar");
        let mut tar = tar::Builder::new(fs::File::create(&tar_path).unwrap());
        tar.append_path_with_name(&file, "work.txt").unwrap();
        drop(tar.into_inner().unwrap());

        let state = AppState::new();
        let store = &state.folders;
        let source = store
            .open(vec![tar_path, disk.clone()], Default::default())
            .unwrap();
        assert!(!source.temporary_roots);
        let extracted = store
            .file_path(source.revision(), source.children[0].id, 0)
            .unwrap();
        let root = extracted.parent().unwrap();
        let nested = store
            .open(vec![root.to_owned(), disk.clone()], Default::default())
            .unwrap();
        drop(store.detach(source.session_id).unwrap());
        assert!(nested.temporary_roots && nested.readonly);
        let revision = nested.revision();
        let row = nested.children[0].id;
        assert!(store.preview(revision, row, 1, Some(0)).is_err());
        assert!(store.preview(revision, row, 0, None).is_err());

        let [archive, work] = register_files(
            &state,
            [&extracted, &file],
            LoadTextOptions::default(),
            None,
        )
        .unwrap()
        .map(|view| view.meta);
        assert!(archive.readonly && archive.protected);
        assert!(!work.readonly && !work.protected);
        drop(store.detach(nested.session_id).unwrap());
        assert!(state.set_readonly(archive.doc_id, false).is_err());
        state
            .apply_utf8_edits(
                work.doc_id,
                work.version,
                &[Utf8Edit {
                    from: 0,
                    to: 8,
                    insert: "工作稿".into(),
                }],
            )
            .unwrap();
        let copy = root.join("new.txt");
        for destination in [&copy, &extracted] {
            assert!(matches!(
                state.save(work.doc_id, Some(destination.to_owned()), false),
                Err(crate::SaveError::TemporaryDestination { utf8: false, .. })
            ));
            assert!(matches!(
                state.save_recovered_copy(work.doc_id, destination.to_owned(), "recover"),
                Err(crate::SaveError::TemporaryDestination { utf8: true, .. })
            ));
            assert!(state.write_export(destination, b"patch").is_err());
        }
        assert!(state.view(work.doc_id).unwrap().meta.dirty);
        assert_eq!(fs::read(&extracted).unwrap(), b"original");
        assert_eq!(fs::read(&file).unwrap(), b"original");
        assert!(!copy.exists());
        state.save(work.doc_id, None, false).unwrap();
        let durable = tmp.path().join("saved.txt");
        let saved = state
            .save(archive.doc_id, Some(durable.clone()), false)
            .unwrap();
        assert!(!saved.protected && !root.exists());
        assert_eq!(fs::read(&durable).unwrap(), b"original");
        assert_eq!(fs::read_to_string(file).unwrap(), "工作稿");
    }

    #[test]
    fn directory_filters_include_unloaded_descendants_and_flat_counts_only_listed_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|side| tmp.path().join(side));
        for root in &roots {
            fs::create_dir_all(root.join("empty")).unwrap();
            fs::create_dir_all(root.join("branch/deep")).unwrap();
            fs::write(root.join("branch/deep/equal.txt"), "same").unwrap();
        }
        fs::write(roots[1].join("branch/deep/only.txt"), "middle").unwrap();
        fs::create_dir(roots[1].join("mixed")).unwrap();
        fs::write(roots[0].join("mixed"), "file").unwrap();
        fs::write(roots[2].join("mixed"), "file").unwrap();
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let find = |name: &str| summary.children.iter().find(|n| n.name == name).unwrap();
        assert_eq!(
            find("empty").tree_states,
            Some(1 << FileState::Same.filter_index())
        );
        let branch_mask = find("branch").tree_states.unwrap();
        for state in [
            FileState::Modified,
            FileState::Same,
            FileState::New,
            FileState::Missing,
        ] {
            assert_ne!(branch_mask & (1 << state.filter_index()), 0);
        }
        assert!(find("branch").children.is_empty());
        let deep = store
            .children(summary.revision(), find("branch").id, 0)
            .unwrap()
            .rows
            .remove(0);
        assert_eq!(deep.tree_states, Some(branch_mask));
        assert_eq!(summary.flat_state_counts["same"], 1);
        assert_eq!(summary.state_counts["same"], 2);
        assert_eq!(summary.flat_state_counts["modified"], 0);
        assert_eq!(summary.state_counts["modified"], 2);
        assert_eq!(summary.flat_state_counts["new"], 1);
        assert_eq!(summary.flat_state_counts["missing"], 1);
        assert_eq!(summary.flat_state_counts["type-conflict"], 1);
    }

    #[test]
    #[ignore = "creates 100,000 temporary files for a Release pagination benchmark"]
    fn benchmark_filtered_service_pages_100k() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|s| dir.path().join(s));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        for i in 0..100_000 {
            fs::write(roots[0].join(format!("f{i:06}")), []).unwrap();
        }
        let store = FolderStore::default();
        let opening = Instant::now();
        let at = store
            .open(roots.to_vec(), ScanOptions::default())
            .unwrap()
            .revision();
        println!("open_ns,{}", opening.elapsed().as_nanos());
        let snapshot = store
            .find(at.session_id)
            .unwrap()
            .get(at.scan_revision)
            .unwrap();
        let mask = 1 << FileState::New.filter_index();
        for layout in ["flat", "tree"] {
            for sample in 0..40 {
                let offset = ((sample * 997) % 390) * FOLDER_PAGE_SIZE;
                for cached in [sample % 2 == 0, sample % 2 != 0] {
                    let start = Instant::now();
                    let root = snapshot.scan.root;
                    let page = match (layout, cached) {
                        ("tree", true) => store.filtered_children(at, root, offset, mask).unwrap(),
                        ("tree", false) => filtered_page(
                            &snapshot,
                            snapshot.scan.children(root),
                            offset,
                            false,
                            mask,
                        ),
                        (_, true) => store.filtered_flat(at, offset, false, mask).unwrap(),
                        (_, false) => filtered_page(
                            &snapshot,
                            snapshot.scan.file_ids(false),
                            offset,
                            true,
                            mask,
                        ),
                    };
                    let elapsed = start.elapsed().as_nanos();
                    assert_eq!(page.total, 100_000);
                    assert_eq!(page.rows.len(), FOLDER_PAGE_SIZE);
                    for (index, row) in page.rows.iter().enumerate() {
                        assert_eq!(row.name, format!("f{:06}", offset + index));
                    }
                    println!("paging,{layout},{sample},{cached},{elapsed}");
                }
            }
        }
    }

    #[test]
    fn filtered_pages_skip_empty_ranges_and_locate_rows_in_the_filtered_order() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| tmp.path().join(side));
        for root in &roots {
            fs::create_dir_all(root.join("branch/deep")).unwrap();
            for i in 0..FOLDER_PAGE_SIZE + 10 {
                fs::write(root.join(format!("a-{i:03}.txt")), []).unwrap();
            }
        }
        fs::write(roots[0].join("branch/deep/唯一.txt"), b"only left").unwrap();
        for i in 0..FOLDER_PAGE_SIZE + 3 {
            let name = format!("z-{i:03}.txt");
            fs::write(roots[0].join(&name), b"a").unwrap();
            fs::write(roots[1].join(&name), b"b").unwrap();
        }
        let store = FolderStore::default();
        let summary = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
        let at = summary.revision();
        let modified = 1 << FileState::Modified.filter_index();
        let one_side =
            (1 << FileState::New.filter_index()) | (1 << FileState::Missing.filter_index());
        let missing_tree = store
            .filtered_children(at, summary.root, 0, one_side)
            .unwrap();
        assert_eq!(missing_tree.total, 1);
        assert_eq!(missing_tree.next, None);
        assert_eq!(missing_tree.rows[0].name, "branch");
        let deep = store
            .filtered_children(at, missing_tree.rows[0].id, 0, one_side)
            .unwrap();
        assert_eq!(deep.rows[0].name, "deep");
        let only = store
            .filtered_children(at, deep.rows[0].id, 0, one_side)
            .unwrap();
        assert_eq!(only.rows[0].name, "唯一.txt");
        let missing_flat = store.filtered_flat(at, 0, false, one_side).unwrap();
        assert_eq!(missing_flat.total, 1);
        assert_eq!(missing_flat.rows[0].id, only.rows[0].id);
        assert!(
            store
                .filtered_flat(at, 0, false, 0)
                .unwrap()
                .rows
                .is_empty()
        );

        let first = store.filtered_flat(at, 0, false, modified).unwrap();
        assert_eq!(first.rows[0].name, "z-000.txt");
        assert_eq!(first.total, FOLDER_PAGE_SIZE + 3);
        assert_eq!(first.next, Some(FOLDER_PAGE_SIZE));
        let last = store
            .filtered_flat(at, first.next.unwrap(), false, modified)
            .unwrap();
        assert_eq!(
            last.rows
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["z-256.txt", "z-257.txt", "z-258.txt"]
        );
        assert_eq!(last.next, None);
        // Every row at the page boundary must be reachable through the same
        // filtered listing used to render it, in both navigation modes.
        for row in first.rows.last().into_iter().chain(last.rows.iter()) {
            for flat in [false, true] {
                let locations = store
                    .filtered_page_locations(at, row.id, flat, modified)
                    .unwrap();
                let [location] = locations.as_slice() else {
                    panic!("expected one root page")
                };
                let page = match location.parent {
                    Some(parent) => store.filtered_children(at, parent, location.offset, modified),
                    None => store.filtered_flat(at, location.offset, false, modified),
                }
                .unwrap();
                assert!(page.rows.iter().any(|candidate| candidate.id == row.id));
            }
        }
        let id = last.rows[2].id;
        assert_eq!(
            store
                .filtered_page_locations(at, id, true, modified)
                .unwrap(),
            [FolderPageLocation {
                parent: None,
                offset: FOLDER_PAGE_SIZE
            }]
        );
        assert_eq!(
            store
                .filtered_page_locations(at, id, false, modified)
                .unwrap(),
            [FolderPageLocation {
                parent: Some(summary.root),
                offset: FOLDER_PAGE_SIZE
            }]
        );
        assert_eq!(
            store.page_locations(at, id, true).unwrap()[0].offset,
            2 * FOLDER_PAGE_SIZE
        );
        assert!(
            store
                .filtered_page_locations(at, id, true, one_side)
                .is_err()
        );
        assert!(
            store
                .filtered_flat(at, 0, true, one_side)
                .unwrap()
                .rows
                .is_empty()
        );

        let fresh = store.refresh(at, None).unwrap().revision();
        assert!(
            store
                .filtered_children(at, summary.root, 0, one_side)
                .is_err()
        );
        assert_eq!(
            store
                .filtered_flat(fresh, 0, false, modified)
                .unwrap()
                .total,
            FOLDER_PAGE_SIZE + 3
        );
    }

    #[test]
    fn filter_counts_include_both_sides_of_missing_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        for path in [&left, &right] {
            std::fs::write(path.join("same.txt"), "same").unwrap();
        }
        std::fs::write(left.join("only-left.txt"), "left").unwrap();
        std::fs::write(right.join("only-right.txt"), "right").unwrap();
        let session = FolderSession::open(
            1,
            vec![left.clone(), right.clone()],
            ScanOptions::default(),
            None,
            false,
            None,
        )
        .unwrap();
        let summary = session.summary(&session.get(1).unwrap(), Instant::now(), None);
        assert_eq!(summary.state_counts["same"], 1);
        assert_eq!(summary.state_counts["new"], 2);
        assert_eq!(summary.state_counts["missing"], 2);
        assert_eq!(summary.counts.new, 2);
        assert_eq!(summary.counts.missing, 0); // Existing totals retain their contract.
    }

    #[test]
    fn concurrent_sessions_cannot_both_overwrite_the_same_confirmed_target() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["first", "second", "target"].map(|name| tmp.path().join(name));
        for (index, path) in paths.iter().enumerate() {
            fs::create_dir(path).unwrap();
            fs::write(path.join("shared"), vec![index as u8; 65536]).unwrap();
        }
        let store = FolderStore::default();
        let ready = std::sync::Barrier::new(2);
        let requests = [0, 1].map(|i| {
            let s = store
                .open(
                    vec![paths[i].clone(), paths[2].clone()],
                    ScanOptions::default(),
                )
                .unwrap();
            let row = s.children[0].id;
            let at = s.revision();
            (
                at,
                row,
                store.preview(at, row, 0, Some(1)).unwrap().confirmation_id,
            )
        });
        let results = std::thread::scope(|scope| {
            let (ready, store) = (&ready, &store);
            let jobs = requests.map(|(at, row, token)| {
                scope.spawn(move || {
                    ready.wait();
                    store.copy(at, row, 0, 1, true, token)
                })
            });
            jobs.map(|job| job.join().unwrap())
        });
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        let winner = results.iter().position(Result::is_ok).unwrap();
        assert_eq!(
            fs::read(paths[2].join("shared")).unwrap(),
            vec![winner as u8; 65536]
        );
    }

    #[test]
    fn overlapping_sessions_cannot_swap_confirmations_or_replay_a_changed_target() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["left", "right"].map(|name| tmp.path().join(name));
        for (root, contents) in paths.iter().zip(["source", "destination"]) {
            fs::create_dir(root).unwrap();
            fs::write(root.join("shared.txt"), contents).unwrap();
        }
        let store = FolderStore::default();
        let open = || store.open(paths.to_vec(), ScanOptions::default()).unwrap();
        let a = open();
        let b = open();
        let preview = |s: &FolderSummary| {
            store
                .preview(s.revision(), s.children[0].id, 0, Some(1))
                .unwrap()
                .confirmation_id
        };
        let copy = |s: &FolderSummary, token| {
            store.copy(s.revision(), s.children[0].id, 0, 1, true, token)
        };
        let first = preview(&a);
        let second = preview(&b);
        assert!(copy(&a, second).is_err());
        assert!(copy(&b, first).is_err());
        assert_eq!(
            fs::read(paths[1].join("shared.txt")).unwrap(),
            b"destination"
        );
        copy(&a, first).unwrap();
        assert!(copy(&b, second).is_err());
        for root in &paths {
            assert_eq!(fs::read(root.join("shared.txt")).unwrap(), b"source");
        }
    }

    #[test]
    fn sessions_keep_their_paths_and_reject_rows_from_previous_scans() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["a", "b", "c", "d"].map(|name| tmp.path().join(name));
        for (index, path) in paths.iter().enumerate() {
            std::fs::create_dir(path).unwrap();
            std::fs::write(
                path.join(format!("{index}.txt")),
                format!("contents {index}"),
            )
            .unwrap();
        }
        let store = FolderStore::default();
        let display = |range: std::ops::Range<usize>| paths[range].to_vec();
        let a = store
            .insert(
                FolderSession::open(1, display(0..2), ScanOptions::default(), None, false, None)
                    .unwrap(),
                Instant::now(),
            )
            .unwrap();
        let b = store
            .insert(
                FolderSession::open(2, display(2..4), ScanOptions::default(), None, false, None)
                    .unwrap(),
                Instant::now(),
            )
            .unwrap();
        let session_a = store.find(a.session_id).unwrap();
        let a_id = a.children[0].id;
        assert!(
            session_a
                .get(a.scan_revision)
                .unwrap()
                .scan
                .entry_path(a_id, 0)
                .unwrap()
                .ends_with("a/0.txt")
        );
        let preview = store.preview(a.revision(), a_id, 0, Some(1)).unwrap();
        let updated = store
            .copy(a.revision(), a_id, 0, 1, false, preview.confirmation_id)
            .unwrap();
        assert_eq!(updated.scan_revision, 2);
        assert!(
            store
                .copy(a.revision(), a_id, 0, 1, true, preview.confirmation_id)
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(paths[1].join("0.txt")).unwrap(),
            "contents 0"
        );
        assert!(!paths[3].join("0.txt").exists());
        assert!(
            store
                .find(b.session_id)
                .unwrap()
                .get(b.scan_revision)
                .is_ok()
        );
    }

    #[test]
    fn case_insensitive_pages_preserve_each_spelling_through_a_rescan() {
        let tmp = tempfile::tempdir().unwrap();
        let roots: Vec<_> = ["left", "right", "third"]
            .map(|s| tmp.path().join(s))
            .into();
        for (root, (dir, name)) in roots.iter().zip([
            ("Src", "文件.TXT"),
            ("src", "文件.txt"),
            ("SRC", "文件.Txt"),
        ]) {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(name), name).unwrap();
            std::fs::write(root.join("unchanged.txt"), b"same").unwrap();
        }
        let store = FolderStore::default();
        let options = ScanOptions {
            ignore_case: true,
            ..Default::default()
        };
        let initial = store
            .insert(
                FolderSession::open(1, roots.clone(), options, None, false, None).unwrap(),
                Instant::now(),
            )
            .unwrap();
        let inspect = |summary: &FolderSummary| {
            let dir = summary.children.iter().find(|n| n.path == "src").unwrap();
            assert_eq!(
                [
                    dir.display_name(0),
                    dir.display_name(1),
                    dir.display_name(2)
                ],
                ["Src", "src", "SRC"]
            );
            let same = summary
                .children
                .iter()
                .find(|n| n.path == "unchanged.txt")
                .unwrap();
            assert!(
                serde_json::to_value(same)
                    .unwrap()
                    .get("side_paths")
                    .is_none()
            );
            let rev = summary.revision();
            let tree = store.children(rev, dir.id, 0).unwrap().rows.remove(0);
            let flat = store.flat(rev, 0, true).unwrap().rows.remove(0);
            let restored = store
                .lookup_paths(rev, &["src/文件.txt"])
                .unwrap()
                .remove(0)
                .unwrap();
            for row in [&tree, &flat, &restored] {
                assert_eq!(row.path, "src/文件.txt");
                assert_eq!(
                    [
                        row.display_path(0),
                        row.display_path(1),
                        row.display_path(2)
                    ],
                    ["Src/文件.TXT", "src/文件.txt", "SRC/文件.Txt"]
                );
                assert_eq!(
                    [
                        row.display_name(0),
                        row.display_name(1),
                        row.display_name(2)
                    ],
                    ["文件.TXT", "文件.txt", "文件.Txt"]
                );
            }
            tree.id
        };
        let old = inspect(&initial);
        std::fs::write(roots[0].join("0-earlier.txt"), b"new").unwrap();
        let updated = store.refresh(initial.revision(), None).unwrap();
        assert_ne!(old, inspect(&updated));
        assert!(store.flat(initial.revision(), 0, false).is_err());
    }

    #[test]
    fn entry_limit_disables_mutations_and_pages_keep_order() {
        let tmp = tempfile::tempdir().unwrap();
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        for root in [&left, &right] {
            std::fs::create_dir(root).unwrap();
        }
        for i in 0..260 {
            std::fs::write(left.join(format!("{i:03}.txt")), "line").unwrap();
        }
        let paths = vec![left.clone(), right.clone()];
        let session =
            FolderSession::open(1, paths.clone(), ScanOptions::default(), None, false, None)
                .unwrap();
        let current = session.get(1).unwrap();
        let first = page(&current.scan, current.scan.file_ids(false), 0);
        assert_eq!(first.next, Some(256));
        let last = page(&current.scan, current.scan.file_ids(false), 256);
        assert_eq!(last.rows[0].name, "256.txt");
        assert_eq!(last.next, None);
        let limited = FolderSession::open(
            2,
            paths,
            ScanOptions {
                max_entries: 2,
                ..ScanOptions::default()
            },
            None,
            false,
            None,
        )
        .unwrap();
        let store = FolderStore::default();
        let limited = store.insert(limited, Instant::now()).unwrap();
        assert!(limited.readonly);
        assert!(store.preview(limited.revision(), 1, 0, Some(1)).is_err());
        assert_eq!(std::fs::read_dir(right).unwrap().count(), 0);
    }
}

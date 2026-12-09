//! Version-control adapters.
//!
//! Adapters shell out to the VCS executable rather than linking a library, so
//! they work with the user's existing configuration and credentials. Git is
//! implemented first; the remaining adapters follow the same entry/state model.

#![deny(missing_docs)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use serde::{Deserialize, Serialize};

mod svn;

/// Supported version-control systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VcKind {
    /// Git.
    Git,
    /// Mercurial.
    Mercurial,
    /// Subversion.
    Subversion,
    /// Bazaar.
    Bazaar,
    /// Darcs.
    Darcs,
    /// CVS.
    Cvs,
}

impl VcKind {
    /// Human-readable name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Mercurial => "hg",
            Self::Subversion => "svn",
            Self::Bazaar => "bzr",
            Self::Darcs => "darcs",
            Self::Cvs => "cvs",
        }
    }
}

/// States a versioned path can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryState {
    /// Unchanged.
    Same,
    /// Locally modified.
    Modified,
    /// A repository revision is waiting to be applied to the working copy.
    NeedsUpdate,
    /// Newly added / untracked.
    New,
    /// Deleted from the working tree.
    Missing,
    /// Removed from the index but present locally.
    Removed,
    /// Merge conflict.
    Conflict,
    /// Ignored by the VCS.
    Ignored,
    /// Not under version control.
    Unversioned,
    /// The adapter failed to determine the state.
    Error,
}

impl EntryState {
    /// True for states that represent a difference from the repository.
    pub fn is_difference(self) -> bool {
        !matches!(self, Self::Same | Self::Ignored)
    }
}

/// One changed path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VcEntry {
    /// Repository-relative path, slash-separated.
    pub path: String,
    /// Previous path for renames and copies.
    pub old_path: Option<String>,
    /// State of the path.
    pub state: EntryState,
    /// Whether the change is staged in an index (Git).
    pub staged: bool,
}

/// Operations an adapter supports.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct VcCapabilities {
    /// Stage or add paths.
    pub add: bool,
    /// Unstage paths.
    pub unstage: bool,
    /// Discard working-tree changes.
    pub discard: bool,
    /// Remove paths.
    pub remove: bool,
    /// Create a commit.
    pub commit: bool,
    /// Report merge conflicts.
    pub conflict: bool,
    /// Update from the remote.
    pub update: bool,
    /// Push to the remote.
    pub push: bool,
}

impl VcKind {
    /// Operations supported by this adapter.
    pub fn capabilities(self) -> VcCapabilities {
        match self {
            Self::Git => VcCapabilities {
                add: true,
                unstage: true,
                discard: true,
                remove: true,
                commit: true,
                conflict: true,
                update: true,
                push: true,
            },
            Self::Mercurial => VcCapabilities {
                add: true,
                unstage: false,
                discard: true,
                remove: true,
                commit: true,
                conflict: false,
                update: true,
                push: true,
            },
            Self::Subversion => VcCapabilities {
                add: true,
                unstage: false,
                discard: true,
                remove: true,
                commit: true,
                conflict: false,
                update: true,
                push: false,
            },
            Self::Bazaar => VcCapabilities {
                add: true,
                unstage: false,
                discard: true,
                remove: true,
                commit: true,
                conflict: false,
                update: true,
                push: true,
            },
            Self::Darcs => VcCapabilities {
                add: true,
                unstage: false,
                discard: true,
                remove: true,
                commit: true,
                conflict: false,
                update: true,
                push: true,
            },
            Self::Cvs => VcCapabilities {
                add: true,
                unstage: false,
                discard: true,
                remove: true,
                commit: true,
                conflict: false,
                update: true,
                push: false,
            },
        }
    }
}

/// Repository status snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VcStatus {
    /// Adapter name.
    pub vcs: String,
    /// Repository root.
    pub root: String,
    /// Current branch or revision label, when available.
    pub branch: Option<String>,
    /// Changed paths.
    pub entries: Vec<VcEntry>,
    /// Milliseconds spent reading status.
    pub elapsed_ms: u64,
    /// Operations this adapter supports.
    pub capabilities: VcCapabilities,
}

/// Action requested by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VcAction {
    /// Stage paths.
    Add,
    /// Accept the current working copy as the conflict resolution.
    Resolve,
    /// Unstage paths.
    Unstage,
    /// Discard working-tree changes.
    Discard,
    /// Remove paths from the repository and working tree.
    Remove,
}

/// Version-control failure.
#[derive(Debug, thiserror::Error)]
pub enum VcError {
    /// No supported repository was found.
    #[error("no supported version-control repository found at {0}")]
    NotARepository(PathBuf),
    /// The VCS executable failed.
    #[error("{command} failed: {message}")]
    Command {
        /// Command that failed.
        command: String,
        /// Captured stderr.
        message: String,
    },
    /// The repository does not support the requested operation.
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    /// The selected paths no longer form a staged rename.
    #[error("staged rename {from} → {to} has changed; refresh the repository and try again")]
    StaleRename {
        /// Path before the rename.
        from: String,
        /// Path after the rename.
        to: String,
    },
    /// An I/O error.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// Require a file path relative to the repository. Adapters never interpret a
/// status row as an absolute path, parent traversal, or Windows data stream.
pub fn checked_relative(path: &str) -> Result<&Path, VcError> {
    let value = Path::new(path);
    if path.is_empty()
        || path.contains('\0')
        || (cfg!(windows) && path.contains(':'))
        || !value
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return Err(VcError::Unsupported(format!(
            "invalid repository path: {path}"
        )));
    }
    Ok(value)
}

fn check_paths(paths: &[String]) -> Result<(), VcError> {
    if paths.is_empty() {
        return Err(VcError::Unsupported("no repository paths selected".into()));
    }
    paths
        .iter()
        .try_for_each(|path| checked_relative(path).map(|_| ()))
}

/// Find the repository containing `path`.
pub fn detect(path: &Path) -> Option<(VcKind, PathBuf)> {
    let start = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    start
        .ancestors()
        .find_map(|ancestor| kind_at(ancestor).map(|kind| (kind, ancestor.to_path_buf())))
}

/// Identify a repository rooted at this exact directory, without searching its parents.
pub fn kind_at(root: &Path) -> Option<VcKind> {
    [
        (".git", VcKind::Git),
        (".hg", VcKind::Mercurial),
        (".svn", VcKind::Subversion),
        (".bzr", VcKind::Bazaar),
        ("_darcs", VcKind::Darcs),
        ("CVS", VcKind::Cvs),
    ]
    .into_iter()
    .find_map(|(marker, kind)| root.join(marker).exists().then_some(kind))
}

/// Read repository status for `path`.
pub fn status(path: &Path) -> Result<VcStatus, VcError> {
    let (kind, root) = detect(path).ok_or_else(|| VcError::NotARepository(path.to_path_buf()))?;
    read_status(&root, kind)
}

/// Refresh a previously selected repository; never fall back to an enclosing one.
pub fn status_at(root: &Path) -> Result<VcStatus, VcError> {
    let kind = kind_at(root).ok_or_else(|| VcError::NotARepository(root.to_path_buf()))?;
    read_status(root, kind)
}

fn read_status(root: &Path, kind: VcKind) -> Result<VcStatus, VcError> {
    match kind {
        VcKind::Git => git_status(root),
        VcKind::Mercurial => hg_status(root),
        VcKind::Subversion => svn::status(root),
        VcKind::Bazaar => bzr_status(root),
        VcKind::Darcs => darcs_status(root),
        VcKind::Cvs => cvs_status(root),
    }
}

fn git_tool(root: &Path) -> Result<Command, VcError> {
    if !root.join(".git").exists() {
        return Err(VcError::NotARepository(root.to_path_buf()));
    }
    let mut command = tool("git");
    // A GUI launched by a Git hook can inherit a different index or worktree.
    // Keep normal configuration and credentials, but use the selected repository.
    for key in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
        "GIT_SUPER_PREFIX",
    ] {
        command.env_remove(key);
    }
    command
        .arg("-C")
        .arg(root)
        .args(["--git-dir=.git", "--work-tree=."]);
    Ok(command)
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, VcError> {
    let output = git_tool(root)?.args(args).output()?;
    if !output.status.success() {
        return Err(VcError::Command {
            command: format!("git {}", args.join(" ")),
            message: failure_message(&output),
        });
    }
    Ok(output.stdout)
}

fn git_status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    let raw = git(
        root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--no-ahead-behind",
            "--untracked-files=all",
            "--ignored",
        ],
    )?;
    let (branch, entries) = parse_git_status(&raw)?;
    Ok(VcStatus {
        vcs: "git".to_owned(),
        root: root.to_string_lossy().into_owned(),
        branch,
        entries,
        elapsed_ms: started.elapsed().as_millis() as u64,
        capabilities: VcKind::Git.capabilities(),
    })
}

fn parse_git_status(raw: &[u8]) -> Result<(Option<String>, Vec<VcEntry>), VcError> {
    let decode_path = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| VcError::Unsupported("Git status contains a non-UTF-8 path".into()))
    };
    let mut branch = None;
    let mut fields = raw
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty());
    let mut entries = Vec::new();
    while let Some(record) = fields.next() {
        if let Some(head) = record.strip_prefix(b"# branch.head ") {
            if head != b"(detached)" && !head.is_empty() {
                branch = Some(String::from_utf8_lossy(head).into_owned());
            }
            continue;
        }
        let Some((&tag, record)) = record.split_first() else {
            continue;
        };
        let Some(record) = record.strip_prefix(b" ") else {
            continue;
        };
        if matches!(tag, b'?' | b'!') {
            entries.push(VcEntry {
                path: decode_path(record)?,
                old_path: None,
                state: if tag == b'?' {
                    EntryState::Unversioned
                } else {
                    EntryState::Ignored
                },
                staged: false,
            });
            continue;
        }
        let (path_field, old_path) = match tag {
            b'1' => (7, None),
            b'2' => (8, fields.next()),
            b'u' => (9, None),
            _ => continue,
        };
        let mut columns = record.splitn(path_field + 1, |&byte| byte == b' ');
        let Some([x, y]) = columns.next() else {
            continue;
        };
        let Some(path) = columns.nth(path_field - 1) else {
            continue;
        };
        let state = match (tag, *x, *y) {
            (b'u', _, _) => EntryState::Conflict,
            (b'2', b'R', _) | (b'2', _, b'R') => EntryState::Removed,
            (b'2', _, _) => EntryState::New,
            (_, b'D', _) | (_, _, b'D') => EntryState::Missing,
            (_, b'A', _) => EntryState::New,
            _ => EntryState::Modified,
        };
        entries.push(VcEntry {
            path: decode_path(path)?,
            old_path: old_path.map(decode_path).transpose()?,
            state,
            staged: tag != b'u' && matches!(*x, b'M' | b'A' | b'R' | b'C' | b'D' | b'T'),
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok((branch, entries))
}

/// Run a git action against repository-relative paths.
pub fn git_action(root: &Path, action: VcAction, paths: &[String]) -> Result<(), VcError> {
    check_paths(paths)?;
    let mut args: Vec<&str> = vec!["--literal-pathspecs"];
    match action {
        VcAction::Add | VcAction::Resolve => {
            args.push("add");
            args.push("--");
        }
        VcAction::Unstage => {
            args.push("reset");
            args.push("--");
        }
        VcAction::Discard => {
            args.push("restore");
            args.push("--worktree");
            args.push("--");
        }
        VcAction::Remove => {
            args.push("rm");
            args.push("--force");
            args.push("--");
        }
    }
    args.extend(paths.iter().map(String::as_str));
    git(root, &args)?;
    Ok(())
}

/// Read the staged object and conflict-stage records for one literal path.
pub fn git_index_entries(root: &Path, path: &str) -> Result<Vec<u8>, VcError> {
    checked_relative(path)?;
    git(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            path,
        ],
    )
}

/// Commit staged changes with `message`.
pub fn git_commit(root: &Path, message: &str) -> Result<(), VcError> {
    let output = git_tool(root)?
        .arg("commit")
        .arg("-m")
        .arg(message)
        .output()?;
    if !output.status.success() {
        return Err(VcError::Command {
            command: "git commit".to_owned(),
            message: failure_message(&output),
        });
    }
    Ok(())
}

/// Return the repository version of a path (`HEAD:path`).
pub fn git_show_head(root: &Path, path: &str) -> Result<(Vec<u8>, String), VcError> {
    checked_relative(path)?;
    let bytes = git(root, &["show", &format!("HEAD:{path}")])?;
    let name = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repository".to_owned());
    Ok((bytes, name))
}

/// Return the two conflict stages (`:2:` ours, `:3:` theirs) for a path.
pub fn git_conflict_stages(root: &Path, path: &str) -> Result<(Vec<u8>, Vec<u8>), VcError> {
    match git_conflict_versions(root, path)? {
        GitConflictVersions::Sides(ours, theirs) => Ok((ours, theirs)),
        GitConflictVersions::BothDeleted(_) => Ok((Vec::new(), Vec::new())),
    }
}

/// Contents of the index entries for one unmerged path.
pub enum GitConflictVersions {
    /// Stage 2 and stage 3, with an empty side for a deletion.
    Sides(Vec<u8>, Vec<u8>),
    /// Only the common ancestor remains at this path.
    BothDeleted(Vec<u8>),
}

/// Resolve every object ID from one index snapshot before reading any content.
pub fn git_conflict_versions(root: &Path, path: &str) -> Result<GitConflictVersions, VcError> {
    checked_relative(path)?;
    let entries = git(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--unmerged",
            "-z",
            "--",
            path,
        ],
    )?;
    let mut stages = [None; 3];
    for entry in entries
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let Some(tab) = entry.iter().position(|&byte| byte == b'\t') else {
            return Err(VcError::Unsupported("invalid Git index entry".into()));
        };
        if &entry[tab + 1..] != path.as_bytes() {
            continue;
        }
        let mut fields = entry[..tab].split(|&byte| byte == b' ');
        let (_, Some(oid), Some([stage @ b'1'..=b'3']), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(VcError::Unsupported("invalid Git conflict stage".into()));
        };
        if !matches!(oid.len(), 40 | 64) || !oid.iter().all(u8::is_ascii_hexdigit) {
            return Err(VcError::Unsupported("invalid Git object ID".into()));
        }
        stages[usize::from(*stage - b'1')] = std::str::from_utf8(oid).ok();
    }
    let read = |oid: &str| git(root, &["cat-file", "blob", oid]);
    let [base, ours, theirs] = stages;
    if ours.is_none() && theirs.is_none() {
        let oid =
            base.ok_or_else(|| VcError::Unsupported(format!("no conflict stages for {path}")))?;
        return Ok(GitConflictVersions::BothDeleted(read(oid)?));
    };
    Ok(GitConflictVersions::Sides(
        ours.map(read).transpose()?.unwrap_or_default(),
        theirs.map(read).transpose()?.unwrap_or_default(),
    ))
}

fn tool(program: &str) -> Command {
    let command = Command::new(program);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt as _;
        let mut command = command;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command
    };
    command
}

fn run(program: &str, root: &Path, args: &[&str]) -> Result<Vec<u8>, VcError> {
    let mut process = tool(program);
    if program == "bzr" {
        process.env("PYTHONIOENCODING", "utf-8");
    }
    let output = process.current_dir(root).args(args).output()?;
    if !output.status.success() {
        return Err(VcError::Command {
            command: format!("{program} {}", args.join(" ")),
            message: failure_message(&output),
        });
    }
    Ok(output.stdout)
}

fn failure_message(output: &Output) -> String {
    for bytes in [&output.stderr, &output.stdout] {
        let message = String::from_utf8_lossy(bytes);
        if !message.trim().is_empty() {
            return message.trim().to_owned();
        }
    }
    output.status.to_string()
}

/// Repository-level commands that touch the remote.
#[derive(Clone, Copy, Debug)]
pub enum VcCommand {
    /// Pull/fetch and update the working tree.
    Update,
    /// Push local commits to the remote.
    Push,
}

/// Captured output of a repository command.
#[derive(Clone, Debug, serde::Serialize)]
pub struct VcCommandResult {
    /// Whether the command exited successfully.
    pub success: bool,
    /// Combined stdout and stderr, trimmed.
    pub output: String,
}

/// Run an update or push for the repository rooted at `root`.
pub fn command(root: &Path, command: VcCommand) -> Result<VcCommandResult, VcError> {
    let kind = kind_at(root).ok_or_else(|| VcError::NotARepository(root.to_owned()))?;
    let (program, args): (&str, &[&str]) = match (kind, command) {
        (VcKind::Git, VcCommand::Update) => ("git", &["pull", "--ff-only"]),
        (VcKind::Git, VcCommand::Push) => ("git", &["push"]),
        (VcKind::Mercurial, VcCommand::Update) => ("hg", &["pull", "-u"]),
        (VcKind::Mercurial, VcCommand::Push) => ("hg", &["push"]),
        (VcKind::Subversion, VcCommand::Update) => ("svn", &["update", "--non-interactive"]),
        (VcKind::Subversion, VcCommand::Push) => {
            return Err(VcError::Command {
                command: "svn push".to_owned(),
                message: "Subversion has no push operation".to_owned(),
            });
        }
        (VcKind::Bazaar, VcCommand::Update) => ("bzr", &["pull"]),
        (VcKind::Bazaar, VcCommand::Push) => ("bzr", &["push"]),
        (VcKind::Darcs, VcCommand::Update) => ("darcs", &["pull", "-a"]),
        (VcKind::Darcs, VcCommand::Push) => ("darcs", &["push", "-a"]),
        (VcKind::Cvs, VcCommand::Update) => ("cvs", &["update", "-d", "-P"]),
        (VcKind::Cvs, VcCommand::Push) => {
            return Err(VcError::Command {
                command: "cvs push".to_owned(),
                message: "CVS has no push operation; use update/commit".to_owned(),
            });
        }
    };
    let mut process = if kind == VcKind::Git {
        git_tool(root)?
    } else {
        let mut process = tool(program);
        process.current_dir(root);
        process
    };
    let output = process.args(args).output()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    let errors = String::from_utf8_lossy(&output.stderr);
    if !errors.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&errors);
    }
    Ok(VcCommandResult {
        success: output.status.success(),
        output: text.trim().to_owned(),
    })
}

fn hg_status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    // Omit clean files, and let Mercurial convert its local path encoding
    // before delimiting the records. Spaces in the file name are significant.
    let raw = run(
        "hg",
        root,
        &[
            "status",
            "-mardu",
            "--ignored",
            "--copies",
            "--template",
            r"{status} {path|utf8}\0{source|utf8}\0",
        ],
    )?;
    let raw = String::from_utf8(raw).map_err(|err| VcError::Command {
        command: "hg status".to_owned(),
        message: format!("status contains a file path outside UTF-8: {err}"),
    })?;
    let branch = run("hg", root, &["branch"])
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
        .filter(|branch| !branch.is_empty() && branch != "default");
    Ok(VcStatus {
        vcs: "hg".to_owned(),
        root: root.to_string_lossy().into_owned(),
        branch,
        entries: parse_hg_status(&raw),
        elapsed_ms: started.elapsed().as_millis() as u64,
        capabilities: VcKind::Mercurial.capabilities(),
    })
}

pub(crate) fn parse_hg_status(raw: &str) -> Vec<VcEntry> {
    let mut entries = Vec::new();
    let mut fields = raw.split_terminator('\0');
    while let (Some(record), Some(source)) = (fields.next(), fields.next()) {
        let Some((code, path)) = record.split_once(' ') else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        let state = match code {
            "M" => EntryState::Modified,
            "A" => EntryState::New,
            "R" | "!" => EntryState::Missing,
            "?" => EntryState::Unversioned,
            "I" => EntryState::Ignored,
            _ => continue,
        };
        entries.push(VcEntry {
            path: status_path(path),
            old_path: (!source.is_empty()).then(|| status_path(source)),
            state,
            staged: false,
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries
}

fn status_path(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    }
}

fn bzr_status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    let raw = run(
        "bzr",
        root,
        &["status", "--short", "--no-classify", "--no-pending"],
    )?;
    let branch = run("bzr", root, &["nick"])
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
        .filter(|branch| !branch.is_empty());
    Ok(VcStatus {
        vcs: "bzr".to_owned(),
        root: root.to_string_lossy().into_owned(),
        branch,
        entries: parse_bzr_status(
            std::str::from_utf8(&raw)
                .map_err(|_| VcError::Unsupported("Bazaar status is not UTF-8".into()))?,
        )?,
        elapsed_ms: started.elapsed().as_millis() as u64,
        capabilities: VcKind::Bazaar.capabilities(),
    })
}

fn parse_bzr_status(raw: &str) -> Result<Vec<VcEntry>, VcError> {
    let mut entries = std::collections::BTreeMap::<&str, VcEntry>::new();
    for line in raw.lines() {
        let [version, contents, mode, b' ', ..] = line.as_bytes() else {
            continue;
        };
        let Some(mut path) = line.get(4..) else {
            continue;
        };
        let mut old_path = None;
        let invalid = || VcError::Unsupported(format!("Ambiguous Bazaar status: {line}"));
        let state = match (*version, *contents, *mode) {
            (b'C', _, _)
                if path.starts_with("Text conflict in ")
                    || path.starts_with("Contents conflict in ") =>
            {
                path = path.split_once(" conflict in ").unwrap().1;
                EntryState::Conflict
            }
            (b'R' | b'C', _, _) | (_, b'K', _) => {
                let (old, new) = path.split_once(" => ").ok_or_else(invalid)?;
                if old.is_empty() || new.contains(" => ") {
                    return Err(invalid());
                }
                path = new;
                old_path = Some(old.to_owned());
                EntryState::Modified
            }
            (b'+', b'!', _) => EntryState::Missing,
            (b'+', _, _) => EntryState::New,
            (b'-', _, _) => EntryState::Removed,
            (b'?', _, _) => EntryState::Unversioned,
            (b' ', b'D' | b'!', _) => EntryState::Missing,
            (b' ', b'M' | b'N', _) | (b' ', _, b'*') => EntryState::Modified,
            _ => continue,
        };
        if path.is_empty() {
            return Err(invalid());
        }
        let entry = entries.entry(path).or_insert_with(|| VcEntry {
            path: path.to_owned(),
            old_path: None,
            state,
            staged: false,
        });
        if old_path.is_some() {
            entry.old_path = old_path;
        }
        if entry.state != EntryState::Conflict && state != EntryState::Unversioned {
            entry.state = state;
        }
    }
    Ok(entries.into_values().collect())
}

fn darcs_status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    let args = ["whatsnew", "--machine-readable", "--look-for-adds"];
    let output = tool("darcs").current_dir(root).args(args).output()?;
    let clean = output.status.code() == Some(1)
        && output.stderr.is_empty()
        && output.stdout.trim_ascii() == b"No changes!";
    let entries = if clean {
        Vec::new()
    } else if output.status.success() {
        parse_darcs_status(&darcs_listing_text(&output.stdout)?)?
    } else {
        return Err(VcError::Command {
            command: format!("darcs {}", args.join(" ")),
            message: failure_message(&output),
        });
    };
    Ok(VcStatus {
        vcs: "darcs".to_owned(),
        root: root.to_string_lossy().into_owned(),
        branch: None,
        entries,
        elapsed_ms: started.elapsed().as_millis() as u64,
        capabilities: VcKind::Darcs.capabilities(),
    })
}

#[cfg(windows)]
fn darcs_listing_text(raw: &[u8]) -> Result<String, VcError> {
    // The official Windows client writes paths in the Windows ANSI code page.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MultiByteToWideChar(
            page: u32,
            flags: u32,
            src: *const u8,
            len: i32,
            dst: *mut u16,
            capacity: i32,
        ) -> i32;
    }
    if raw.is_empty() {
        return Ok(String::new());
    }
    let len = i32::try_from(raw.len())
        .map_err(|_| VcError::Unsupported("Darcs listing is too large".into()))?;
    let mut wide = vec![0; raw.len()];
    // A multibyte code page produces at most one UTF-16 code unit per input byte.
    let written = unsafe { MultiByteToWideChar(0, 8, raw.as_ptr(), len, wide.as_mut_ptr(), len) };
    if written == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    String::from_utf16(&wide[..written as usize])
        .map_err(|_| VcError::Unsupported("Invalid Darcs path encoding".into()))
}

#[cfg(not(windows))]
fn darcs_listing_text(raw: &[u8]) -> Result<String, VcError> {
    String::from_utf8(raw.to_vec())
        .map_err(|_| VcError::Unsupported("Darcs status is not UTF-8".into()))
}

fn parse_darcs_status(raw: &str) -> Result<Vec<VcEntry>, VcError> {
    let mut entries = std::collections::BTreeMap::<String, VcEntry>::new();
    let mut from = None;
    let invalid = || VcError::Unsupported("Unrecognized Darcs status listing".into());
    for line in raw.lines() {
        let (code, path) = line.split_once(" ./").ok_or_else(invalid)?;
        checked_relative(path)?;
        let path = status_path(path);
        let conflict = code.ends_with('!');
        let code = code.strip_suffix('!').unwrap_or(code);
        if from.is_some() && code != "T" {
            return Err(invalid());
        }
        let state = match code {
            "F" => {
                from = Some(path);
                continue;
            }
            "T" if from.is_some() => EntryState::Modified,
            "M" => EntryState::Modified,
            "A" => EntryState::New,
            "a" => EntryState::Unversioned,
            "R" | "D" => EntryState::Missing,
            _ => return Err(invalid()),
        };
        let entry = entries.entry(path.clone()).or_insert_with(|| VcEntry {
            path,
            old_path: from.take(),
            state,
            staged: false,
        });
        if conflict {
            entry.state = EntryState::Conflict;
        }
    }
    if from.is_some() {
        return Err(invalid());
    }
    Ok(entries.into_values().collect())
}

fn cvs_branch(root: &Path) -> Option<String> {
    let tag = std::fs::read_to_string(root.join("CVS").join("Tag")).ok()?;
    let tag = tag.trim();
    let label = tag.strip_prefix(['T', 'N']).unwrap_or(tag);
    if label.is_empty() || label == "HEAD" {
        None
    } else {
        Some(label.to_owned())
    }
}

fn cvs_status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    let args = ["-f", "-q", "-n", "update"];
    let output = tool("cvs").current_dir(root).args(args).output()?;
    let raw = std::str::from_utf8(&output.stdout)
        .map_err(|_| VcError::Unsupported("CVS status contains a non-UTF-8 path".into()))?;
    let entries = parse_cvs_status(raw);
    // CVS exits 1 for unresolved conflicts even in a successful dry-run scan.
    // Preserve command failures if CVS also emitted an error or partial listing.
    let conflict_status = output.status.code() == Some(1)
        && output.stderr.is_empty()
        && entries.len() == raw.lines().count()
        && entries
            .iter()
            .any(|entry| entry.state == EntryState::Conflict);
    if !output.status.success() && !conflict_status {
        return Err(VcError::Command {
            command: format!("cvs {}", args.join(" ")),
            message: failure_message(&output),
        });
    }
    Ok(VcStatus {
        vcs: "cvs".to_owned(),
        root: root.to_string_lossy().into_owned(),
        branch: cvs_branch(root),
        entries,
        elapsed_ms: started.elapsed().as_millis() as u64,
        capabilities: VcKind::Cvs.capabilities(),
    })
}

pub(crate) fn parse_cvs_status(raw: &str) -> Vec<VcEntry> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let Some((code, path)) = line.split_once(' ') else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        let state = match code {
            "M" => EntryState::Modified,
            "U" | "P" => EntryState::NeedsUpdate,
            "A" => EntryState::New,
            "R" => EntryState::Removed,
            "?" => EntryState::Unversioned,
            "C" => EntryState::Conflict,
            _ => continue,
        };
        entries.push(VcEntry {
            path: status_path(path),
            old_path: None,
            state,
            staged: false,
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries
}

/// Run a path action, optionally unstaging both ends of a selected Git rename.
/// The old path is accepted only if the current index still pairs it with the
/// selected destination. The operation does not write working-tree files.
pub fn action_for_selection(
    root: &Path,
    requested: VcAction,
    paths: &[String],
    rename_from: Option<&str>,
) -> Result<(), VcError> {
    let Some(from) = rename_from else {
        return action(root, requested, paths);
    };
    let [to] = paths else {
        return Err(VcError::Unsupported("select one staged rename".into()));
    };
    if requested != VcAction::Unstage || kind_at(root) != Some(VcKind::Git) {
        return Err(VcError::Unsupported(
            "only Git supports unstaging a rename".into(),
        ));
    }
    checked_relative(from)?;
    checked_relative(to)?;
    // Read HEAD versus the index, so an additional working-tree edit cannot
    // hide or create the staged rename. NUL-delimited names stay literal.
    let staged = git(
        root,
        &[
            "diff",
            "--cached",
            "--name-status",
            "--find-renames",
            "--diff-filter=R",
            "--no-color",
            "--no-relative",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
        ],
    )?;
    let mut fields = staged.split(|byte| *byte == 0);
    while let (Some(status), Some(old), Some(new)) = (fields.next(), fields.next(), fields.next()) {
        if status.starts_with(b"R") && old == from.as_bytes() && new == to.as_bytes() {
            return git_action(root, VcAction::Unstage, &[from.to_owned(), to.clone()]);
        }
    }
    Err(VcError::StaleRename {
        from: from.to_owned(),
        to: to.clone(),
    })
}

/// Run a version-control action against repository-relative paths.
pub fn action(root: &Path, action: VcAction, paths: &[String]) -> Result<(), VcError> {
    check_paths(paths)?;
    // Prefix paths for tools which accept options among positionals or
    // recognize path patterns by a leading colon/pattern name.
    let arguments = paths
        .iter()
        .map(|path| format!("./{path}"))
        .collect::<Vec<_>>();
    match kind_at(root) {
        Some(VcKind::Git) => git_action(root, action, paths),
        Some(VcKind::Mercurial) => {
            let (verb, extra): (&str, &[&str]) = match action {
                VcAction::Add => ("add", &[]),
                VcAction::Discard => ("revert", &["--no-backup"]),
                VcAction::Remove => ("remove", &["--force"]),
                VcAction::Unstage => {
                    return Err(VcError::Unsupported(
                        "Mercurial has no staging area".to_owned(),
                    ));
                }
                VcAction::Resolve => {
                    return Err(VcError::Unsupported(
                        "Mercurial conflict resolution requires the Mercurial client".to_owned(),
                    ));
                }
            };
            let mut args: Vec<&str> = vec![verb];
            args.extend_from_slice(extra);
            args.extend(arguments.iter().map(String::as_str));
            run("hg", root, &args)?;
            Ok(())
        }
        Some(VcKind::Subversion) => {
            let (verb, extra): (&str, &[&str]) = match action {
                VcAction::Add => ("add", &[]),
                VcAction::Discard => ("revert", &[]),
                VcAction::Remove => ("rm", &["--force"]),
                VcAction::Resolve => (
                    "resolve",
                    &[
                        "--accept",
                        "working",
                        "--depth",
                        "empty",
                        "--non-interactive",
                    ],
                ),
                VcAction::Unstage => {
                    return Err(VcError::Unsupported(
                        "Subversion has no staging area".to_owned(),
                    ));
                }
            };
            let mut args: Vec<&str> = vec![verb];
            args.extend_from_slice(extra);
            let literal = arguments
                .iter()
                .map(|path| format!("{path}@"))
                .collect::<Vec<_>>();
            args.extend(literal.iter().map(String::as_str));
            run("svn", root, &args)?;
            Ok(())
        }
        Some(VcKind::Bazaar) => {
            let (verb, extra): (&str, &[&str]) = match action {
                VcAction::Add => ("add", &[]),
                VcAction::Discard => ("revert", &[]),
                VcAction::Remove => ("rm", &[]),
                VcAction::Unstage => {
                    return Err(VcError::Unsupported(
                        "Bazaar has no staging area".to_owned(),
                    ));
                }
                VcAction::Resolve => {
                    return Err(VcError::Unsupported(
                        "Bazaar conflict resolution requires the Bazaar client".to_owned(),
                    ));
                }
            };
            let mut args: Vec<&str> = vec![verb];
            args.extend_from_slice(extra);
            args.extend(arguments.iter().map(String::as_str));
            run("bzr", root, &args)?;
            Ok(())
        }
        Some(VcKind::Darcs) => {
            let (verb, extra): (&str, &[&str]) = match action {
                VcAction::Add => ("add", &[]),
                VcAction::Discard => ("revert", &["-a"]),
                VcAction::Remove => ("remove", &[]),
                VcAction::Unstage => {
                    return Err(VcError::Unsupported("Darcs has no staging area".to_owned()));
                }
                VcAction::Resolve => {
                    return Err(VcError::Unsupported(
                        "Darcs has no resolve action".to_owned(),
                    ));
                }
            };
            let mut args: Vec<&str> = vec![verb];
            args.extend_from_slice(extra);
            args.extend(arguments.iter().map(String::as_str));
            run("darcs", root, &args)?;
            Ok(())
        }
        Some(VcKind::Cvs) => {
            let (verb, extra): (&str, &[&str]) = match action {
                VcAction::Add => ("add", &[]),
                VcAction::Discard => ("update", &["-C"]),
                VcAction::Remove => ("remove", &["-f"]),
                VcAction::Unstage => {
                    return Err(VcError::Unsupported("CVS has no staging area".to_owned()));
                }
                VcAction::Resolve => {
                    return Err(VcError::Unsupported("CVS has no resolve action".to_owned()));
                }
            };
            let mut args: Vec<&str> = vec![verb];
            args.extend_from_slice(extra);
            args.extend(arguments.iter().map(String::as_str));
            run("cvs", root, &args)?;
            Ok(())
        }
        None => Err(VcError::NotARepository(root.to_path_buf())),
    }
}

/// Commit the working copy with `message`.
pub fn commit(root: &Path, message: &str) -> Result<(), VcError> {
    match kind_at(root) {
        Some(VcKind::Git) => git_commit(root, message),
        Some(VcKind::Mercurial) => {
            run("hg", root, &["commit", "-m", message])?;
            Ok(())
        }
        Some(VcKind::Subversion) => {
            run("svn", root, &["commit", "-m", message, "--non-interactive"])?;
            Ok(())
        }
        Some(VcKind::Bazaar) => {
            run("bzr", root, &["commit", "-m", message])?;
            Ok(())
        }
        Some(VcKind::Darcs) => {
            run("darcs", root, &["record", "-a", "-m", message])?;
            Ok(())
        }
        Some(VcKind::Cvs) => {
            run("cvs", root, &["commit", "-m", message])?;
            Ok(())
        }
        None => Err(VcError::NotARepository(root.to_path_buf())),
    }
}

/// Return the committed version of a path.
pub fn show_head(root: &Path, path: &str) -> Result<(Vec<u8>, String), VcError> {
    checked_relative(path)?;
    let literal = format!("./{path}");
    match kind_at(root) {
        Some(VcKind::Git) => git_show_head(root, path),
        Some(VcKind::Mercurial) => {
            let bytes = run("hg", root, &["cat", "-r", ".", &literal])?;
            Ok((bytes, file_name(path)))
        }
        Some(VcKind::Subversion) => Ok((svn::show_base(root, path)?, file_name(path))),
        Some(VcKind::Bazaar) => {
            let bytes = run(
                "bzr",
                root,
                &["cat", "--name-from-revision", "-r", "last:1", &literal],
            )?;
            Ok((bytes, file_name(path)))
        }
        Some(VcKind::Darcs) => {
            let bytes = run("darcs", root, &["show", "contents", &literal])?;
            Ok((bytes, file_name(path)))
        }
        Some(VcKind::Cvs) => {
            let bytes = run("cvs", root, &["-q", "update", "-p", "--", &literal])?;
            Ok((bytes, file_name(path)))
        }
        None => Err(VcError::NotARepository(root.to_path_buf())),
    }
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repository".to_owned())
}

/// Return the two conflict stages (`ours`, `theirs`) for a path.
pub fn conflict_stages(root: &Path, path: &str) -> Result<(Vec<u8>, Vec<u8>), VcError> {
    match kind_at(root) {
        Some(VcKind::Git) => git_conflict_stages(root, path),
        Some(other) => Err(VcError::Unsupported(format!(
            "{} conflict stages are not supported",
            other.as_str()
        ))),
        None => Err(VcError::NotARepository(root.to_path_buf())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn init_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let output = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["init", "-q"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let _ = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["config", "user.email", "test@example.com"])
            .output();
        let _ = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["config", "user.name", "Test"])
            .output();
        dir
    }

    #[test]
    fn mercurial_treats_dash_prefixed_names_as_files() {
        if tool("hg").arg("--version").output().is_err() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        run("hg", root, &["init"]).unwrap();
        let name = "--file.txt".to_owned();
        let spaced_name = " leading space.txt".to_owned();
        let path = root.join(&name);
        fs::write(&path, "base\n").unwrap();
        fs::write(root.join(&spaced_name), "unchanged\n").unwrap();
        action(root, VcAction::Add, &[name.clone(), spaced_name.clone()]).unwrap();
        run(
            "hg",
            root,
            &[
                "--config",
                "ui.username=CCMP Test",
                "commit",
                "-m",
                "fixture",
            ],
        )
        .unwrap();
        let committed = status(root).unwrap();
        assert!(committed.entries.is_empty(), "{:?}", committed.entries);
        assert_eq!(show_head(root, &name).unwrap().0, b"base\n");
        fs::write(&path, "changed\n").unwrap();
        fs::write(root.join(&spaced_name), "edited\n").unwrap();
        let status = status(root).unwrap();
        assert_eq!(
            status
                .entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry.state))
                .collect::<Vec<_>>(),
            [
                (spaced_name.as_str(), EntryState::Modified),
                (name.as_str(), EntryState::Modified),
            ]
        );
        action(root, VcAction::Discard, std::slice::from_ref(&name)).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "base\n");
        assert!(action(root, VcAction::Discard, &["../elsewhere.txt".into()]).is_err());
    }

    #[test]
    fn bazaar_preserves_paths_and_gives_conflicts_priority() {
        let rows = parse_bzr_status(
            "RM  old =>  moved\nC   Text conflict in  moved\n  * script\n-D  removed\n?   removed\n+!  missing\n",
        ).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(
            (
                &rows[0].path[..],
                rows[0].old_path.as_deref(),
                rows[0].state
            ),
            (" moved", Some("old"), EntryState::Conflict)
        );
        assert_eq!(rows[1].state, EntryState::Missing);
        assert_eq!(rows[2].state, EntryState::Removed);
        assert_eq!(rows[3].state, EntryState::Modified);
        assert!(parse_bzr_status("R   old => part => new").is_err());
    }

    #[test]
    fn parses_bzr_darcs_and_cvs_status() {
        let bzr = parse_bzr_status(" M  a.txt\n+N  b.txt\n D  c.txt\n?   d.txt\n").unwrap();
        let mut bzr_states: Vec<_> = bzr.iter().map(|e| (&e.path[..], e.state)).collect();
        bzr_states.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(
            bzr_states,
            vec![
                ("a.txt", EntryState::Modified),
                ("b.txt", EntryState::New),
                ("c.txt", EntryState::Missing),
                ("d.txt", EntryState::Unversioned),
            ]
        );

        let darcs = parse_darcs_status("M ./a.txt\nA ./b.txt\nR ./c.txt\n").unwrap();
        let mut darcs_states: Vec<_> = darcs.iter().map(|e| (&e.path[..], e.state)).collect();
        darcs_states.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(
            darcs_states,
            vec![
                ("a.txt", EntryState::Modified),
                ("b.txt", EntryState::New),
                ("c.txt", EntryState::Missing),
            ]
        );

        let cvs = parse_cvs_status("M a.txt\n? b.txt\nA c.txt\nR d.txt\nC e.txt\ncvs update: x\n");
        let mut cvs_states: Vec<_> = cvs.iter().map(|e| (&e.path[..], e.state)).collect();
        cvs_states.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(
            cvs_states,
            vec![
                ("a.txt", EntryState::Modified),
                ("b.txt", EntryState::Unversioned),
                ("c.txt", EntryState::New),
                ("d.txt", EntryState::Removed),
                ("e.txt", EntryState::Conflict),
            ]
        );
    }

    #[test]
    fn git_invalid_paths_cannot_alias_a_literal_replacement_character() {
        assert!(parse_git_status(b"? name\xef\xbf\xbd\0? name\xff\0").is_err());
        assert!(
            parse_git_status(b"2 R. N... 100644 100644 100644 a b R100 dest\0old\xff\0").is_err()
        );
        let (_, rows) = parse_git_status("? name�\0".as_bytes()).unwrap();
        assert_eq!(rows[0].path, "name�");
    }

    #[test]
    fn darcs_rejects_incomplete_moves_and_paths_outside_the_worktree() {
        for listing in [
            "F ./previous\n",
            "T ./orphan\n",
            "F ./previous\nM ./unrelated\n",
            "a ./../outside\n",
            "M unknown\n",
        ] {
            assert!(parse_darcs_status(listing).is_err(), "{listing:?}");
        }
    }

    #[test]
    fn cvs_preserves_paths_and_identifies_incoming_revisions() {
        let entries = parse_cvs_status(
            "?  new file\r\nU incoming\nP patched\nM trailing \nMessage ignored\n",
        );
        let rows: Vec<_> = entries.iter().map(|e| (e.path.as_str(), e.state)).collect();
        assert_eq!(
            rows,
            [
                (" new file", EntryState::Unversioned),
                ("incoming", EntryState::NeedsUpdate),
                ("patched", EntryState::NeedsUpdate),
                ("trailing ", EntryState::Modified),
            ]
        );
    }

    #[test]
    fn cvs_strips_only_the_sticky_tag_marker() {
        let temp = tempfile::tempdir().unwrap();
        let admin = temp.path().join("CVS");
        std::fs::create_dir(&admin).unwrap();
        for (raw, name) in [("TTEST\n", "TEST"), ("NNTAG\r\n", "NTAG")] {
            std::fs::write(admin.join("Tag"), raw).unwrap();
            assert_eq!(cvs_branch(temp.path()).as_deref(), Some(name));
        }
    }

    #[test]
    fn capability_tables_match_adapters() {
        let git = VcKind::Git.capabilities();
        assert!(git.unstage && git.conflict && git.push && git.update);
        let hg = VcKind::Mercurial.capabilities();
        assert!(!hg.unstage && !hg.conflict && hg.push);
        let svn = VcKind::Subversion.capabilities();
        assert!(!svn.unstage && !svn.push && svn.update);
        let bzr = VcKind::Bazaar.capabilities();
        assert!(!bzr.unstage && bzr.push);
        let darcs = VcKind::Darcs.capabilities();
        assert!(!darcs.unstage && darcs.push);
        let cvs = VcKind::Cvs.capabilities();
        assert!(!cvs.unstage && !cvs.push && cvs.commit);
    }

    #[test]
    fn reports_push_output_without_remote() {
        let dir = init_repo();
        fs::write(dir.path().join("tracked.txt"), "one\n").unwrap();
        let _ = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["add", "."])
            .output();
        let _ = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["commit", "-qm", "initial"])
            .output();
        let result = command(dir.path(), VcCommand::Push).unwrap();
        assert!(!result.success);
        assert!(!result.output.is_empty());
    }

    #[test]
    fn detects_and_reports_status() {
        let dir = init_repo();
        fs::write(dir.path().join("tracked.txt"), "one\n").unwrap();
        let _ = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["add", "."])
            .output();
        let snapshot = status(dir.path()).unwrap();
        assert_eq!(snapshot.entries[0].path, "tracked.txt");
        assert_eq!(snapshot.entries[0].state, EntryState::New);

        let _ = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["commit", "-qm", "initial"])
            .output();
        fs::write(dir.path().join("tracked.txt"), "two\n").unwrap();
        fs::write(dir.path().join("untracked.txt"), "x\n").unwrap();
        let snapshot = status(dir.path()).unwrap();
        let tracked = snapshot
            .entries
            .iter()
            .find(|entry| entry.path == "tracked.txt")
            .unwrap();
        assert_eq!(tracked.state, EntryState::Modified);
        let untracked = snapshot
            .entries
            .iter()
            .find(|entry| entry.path == "untracked.txt")
            .unwrap();
        assert_eq!(untracked.state, EntryState::Unversioned);
    }

    #[test]
    fn git_status_reads_branch_and_rename_without_losing_literal_paths() {
        let dir = init_repo();
        let root = dir.path();
        let unborn = git(root, &["symbolic-ref", "--short", "HEAD"]).unwrap();
        assert_eq!(
            status(root).unwrap().branch.as_deref(),
            Some(str::from_utf8(&unborn).unwrap().trim())
        );
        let original = "旧 name.txt";
        let renamed = "--新 name.txt";
        fs::write(root.join(original), "same content\n").unwrap();
        git_action(root, VcAction::Add, &[original.into()]).unwrap();
        git(
            root,
            &["-c", "commit.gpgsign=false", "commit", "-qm", "base"],
        )
        .unwrap();
        git(root, &["mv", "--", original, renamed]).unwrap();
        let snapshot = status_at(root).unwrap();
        let [entry] = snapshot.entries.as_slice() else {
            panic!("expected one renamed path: {:?}", snapshot.entries)
        };
        assert_eq!(entry.path, renamed);
        assert_eq!(entry.old_path.as_deref(), Some(original));
        assert!(entry.staged);

        let child = root.join("subdir");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("inside.txt"), "local\n").unwrap();
        assert_eq!(Path::new(&status(&child).unwrap().root), root);
        assert!(status_at(&child).is_err());
        assert!(command(&child, VcCommand::Update).is_err());
        assert!(action(&child, VcAction::Add, &["inside.txt".into()]).is_err());
        assert!(
            status_at(root)
                .unwrap()
                .entries
                .iter()
                .any(|entry| entry.path == "subdir/inside.txt" && !entry.staged)
        );

        git_action(root, VcAction::Add, &["subdir/inside.txt".into()]).unwrap();
        fs::write(root.join(renamed), "separate working-tree edit\n").unwrap();
        action_for_selection(
            root,
            VcAction::Unstage,
            std::slice::from_ref(&entry.path),
            entry.old_path.as_deref(),
        )
        .unwrap();
        let staged = git(root, &["diff", "--cached", "--name-only", "-z"]).unwrap();
        assert_eq!(staged, b"subdir/inside.txt\0");
        assert!(!root.join(original).exists());
        assert_eq!(
            fs::read(root.join(renamed)).unwrap(),
            b"separate working-tree edit\n"
        );
    }

    #[test]
    fn a_stale_rename_cannot_unstage_the_new_independent_path() {
        let dir = init_repo();
        let root = dir.path();
        let from = "source [a].txt";
        let to = "--renamed [a].txt";
        fs::write(root.join(from), "original committed text\n").unwrap();
        git_action(root, VcAction::Add, &[from.into()]).unwrap();
        git(
            root,
            &["-c", "commit.gpgsign=false", "commit", "-qm", "base"],
        )
        .unwrap();
        git(root, &["mv", "--", from, to]).unwrap();
        let entry = status_at(root).unwrap().entries.pop().unwrap();
        assert_eq!(entry.old_path.as_deref(), Some(from));

        // An external command stages the destination as a plain addition.
        git_action(root, VcAction::Unstage, &[from.into(), to.into()]).unwrap();
        git_action(root, VcAction::Add, &[to.into()]).unwrap();
        let staged = git(root, &["diff", "--cached", "--name-status", "-z"]).unwrap();
        assert_eq!(staged, format!("A\0{to}\0").into_bytes());
        assert!(matches!(
            action_for_selection(
                root,
                VcAction::Unstage,
                &[entry.path],
                entry.old_path.as_deref()
            ),
            Err(VcError::StaleRename { .. })
        ));
        assert_eq!(
            git(root, &["diff", "--cached", "--name-status", "-z"]).unwrap(),
            staged
        );
        assert_eq!(
            fs::read(root.join(to)).unwrap(),
            b"original committed text\n"
        );
    }
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    #[test]
    fn unmerged_git_paths_are_conflicted_until_a_resolution_is_staged() {
        for xy in ["DD", "AU", "UD", "UA", "DU", "AA", "UU"] {
            let record =
                format!("u {xy} N... 100644 100644 100644 100644 base ours theirs conflict.txt\0");
            let (_, rows) = parse_git_status(record.as_bytes()).unwrap();
            assert_eq!(rows.len(), 1, "{xy}");
            assert_eq!(rows[0].state, EntryState::Conflict);
            assert!(!rows[0].staged, "{xy}");
        }
    }

    #[test]
    fn parses_mercurial_status() {
        let raw = concat!(
            "M  中文.txt\0\0A added.txt\0 旧名.txt\0R removed.txt\0\0! missing.txt\0\0",
            "? untracked.txt\0\0I build/out\0\0C clean.txt\0\0",
        );
        let entries = parse_hg_status(raw);
        assert_eq!(entries[1].old_path.as_deref(), Some(" 旧名.txt"));
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry.state))
                .collect::<Vec<_>>(),
            [
                (" 中文.txt", EntryState::Modified),
                ("added.txt", EntryState::New),
                ("build/out", EntryState::Ignored),
                ("missing.txt", EntryState::Missing),
                ("removed.txt", EntryState::Missing),
                ("untracked.txt", EntryState::Unversioned),
            ]
        );
    }
}

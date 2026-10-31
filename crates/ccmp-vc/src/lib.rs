//! Version-control adapters.
//!
//! Adapters shell out to the VCS executable rather than linking a library, so
//! they work with the user's existing configuration and credentials. Git is
//! implemented first; the remaining adapters follow the same entry/state model.

#![deny(missing_docs)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::{Deserialize, Serialize};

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
}

/// Action requested by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VcAction {
    /// Stage paths.
    Add,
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
    /// An I/O error.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// Find the repository containing `path`.
pub fn detect(path: &Path) -> Option<(VcKind, PathBuf)> {
    let start = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    for ancestor in start.ancestors() {
        if ancestor.join(".git").exists() {
            return Some((VcKind::Git, ancestor.to_path_buf()));
        }
        if ancestor.join(".hg").exists() {
            return Some((VcKind::Mercurial, ancestor.to_path_buf()));
        }
        if ancestor.join(".svn").exists() {
            return Some((VcKind::Subversion, ancestor.to_path_buf()));
        }
        if ancestor.join(".bzr").exists() {
            return Some((VcKind::Bazaar, ancestor.to_path_buf()));
        }
        if ancestor.join("_darcs").exists() {
            return Some((VcKind::Darcs, ancestor.to_path_buf()));
        }
        if ancestor.join("CVS").exists() {
            return Some((VcKind::Cvs, ancestor.to_path_buf()));
        }
    }
    None
}

/// Read repository status for `path`.
pub fn status(path: &Path) -> Result<VcStatus, VcError> {
    let (kind, root) = detect(path).ok_or_else(|| VcError::NotARepository(path.to_path_buf()))?;
    match kind {
        VcKind::Git => git_status(&root),
        VcKind::Mercurial => hg_status(&root),
        VcKind::Subversion => svn_status(&root),
        other => Err(VcError::Unsupported(format!(
            "{} support is not implemented yet",
            other.as_str()
        ))),
    }
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, VcError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(VcError::Command {
            command: format!("git {}", args.join(" ")),
            message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(output.stdout)
}

fn git_status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    let raw = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored",
        ],
    )?;
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
        .filter(|branch| !branch.is_empty() && branch != "HEAD");
    let mut fields = raw
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty());
    let mut entries = Vec::new();
    while let Some(record) = fields.next() {
        if record.len() < 4 {
            continue;
        }
        let x = record[0] as char;
        let y = record[1] as char;
        let path = String::from_utf8_lossy(&record[3..]).into_owned();
        let (state, old_path) = if x == 'R' || x == 'C' || y == 'R' || y == 'C' {
            let old = fields
                .next()
                .map(|field| String::from_utf8_lossy(field).into_owned());
            (
                if y == 'R' || x == 'R' {
                    EntryState::Removed
                } else {
                    EntryState::New
                },
                old,
            )
        } else {
            let state = match (x, y) {
                ('?', '?') => EntryState::Unversioned,
                ('!', '!') => EntryState::Ignored,
                ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => EntryState::Conflict,
                ('D', _) | (_, 'D') => EntryState::Missing,
                ('A', _) => EntryState::New,
                _ => EntryState::Modified,
            };
            (state, None)
        };
        entries.push(VcEntry {
            path: path.replace('\\', "/"),
            old_path: old_path.map(|old| old.replace('\\', "/")),
            state,
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(VcStatus {
        vcs: "git".to_owned(),
        root: root.to_string_lossy().into_owned(),
        branch,
        entries,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Run a git action against repository-relative paths.
pub fn git_action(root: &Path, action: VcAction, paths: &[String]) -> Result<(), VcError> {
    let mut args: Vec<&str> = Vec::new();
    match action {
        VcAction::Add => {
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

/// Commit staged changes with `message`.
pub fn git_commit(root: &Path, message: &str) -> Result<(), VcError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("commit")
        .arg("-m")
        .arg(message)
        .output()?;
    if !output.status.success() {
        return Err(VcError::Command {
            command: "git commit".to_owned(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(())
}

/// Return the repository version of a path (`HEAD:path`).
pub fn git_show_head(root: &Path, path: &str) -> Result<(Vec<u8>, String), VcError> {
    let bytes = git(root, &["show", &format!("HEAD:{path}")])?;
    let name = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repository".to_owned());
    Ok((bytes, name))
}

/// Return the two conflict stages (`:2:` ours, `:3:` theirs) for a path.
pub fn git_conflict_stages(root: &Path, path: &str) -> Result<(Vec<u8>, Vec<u8>), VcError> {
    let ours = git(root, &["show", &format!(":2:{path}")])?;
    let theirs = git(root, &["show", &format!(":3:{path}")])?;
    Ok((ours, theirs))
}

fn run(program: &str, root: &Path, args: &[&str]) -> Result<Vec<u8>, VcError> {
    let output = Command::new(program)
        .current_dir(root)
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(VcError::Command {
            command: format!("{program} {}", args.join(" ")),
            message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(output.stdout)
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

/// Run an update or push for the repository containing `root`.
pub fn command(root: &Path, command: VcCommand) -> Result<VcCommandResult, VcError> {
    let (kind, root) = detect(root).ok_or_else(|| VcError::NotARepository(root.to_owned()))?;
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
        _ => {
            return Err(VcError::Command {
                command: format!("{kind:?} {:?}", command),
                message: "update/push is not implemented for this repository type".to_owned(),
            });
        }
    };
    let output = Command::new(program)
        .current_dir(&root)
        .args(args)
        .output()?;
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
    let raw = String::from_utf8_lossy(&run("hg", root, &["status", "-A"])?).into_owned();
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
    })
}

pub(crate) fn parse_hg_status(raw: &str) -> Vec<VcEntry> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let mut chars = line.chars();
        let Some(code) = chars.next() else { continue };
        let path = chars.as_str().trim_start();
        if path.is_empty() {
            continue;
        }
        let state = match code {
            'M' => EntryState::Modified,
            'A' => EntryState::New,
            'R' => EntryState::Missing,
            '!' => EntryState::Missing,
            '?' => EntryState::Unversioned,
            'I' => EntryState::Ignored,
            'C' => EntryState::Conflict,
            _ => continue,
        };
        entries.push(VcEntry {
            path: path.replace('\\', "/"),
            old_path: None,
            state,
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries
}

fn svn_status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    let raw = String::from_utf8_lossy(&run(
        "svn",
        root,
        &["status", "--no-ignore", "--non-interactive"],
    )?)
    .into_owned();
    let branch = run(
        "svn",
        root,
        &["info", "--show-item", "relative-url", "--non-interactive"],
    )
    .ok()
    .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
    .filter(|branch| !branch.is_empty());
    Ok(VcStatus {
        vcs: "svn".to_owned(),
        root: root.to_string_lossy().into_owned(),
        branch,
        entries: parse_svn_status(&raw),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

pub(crate) fn parse_svn_status(raw: &str) -> Vec<VcEntry> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let bytes = line.as_bytes();
        if bytes.len() < 9 {
            continue;
        }
        let code = bytes[0] as char;
        let path = line[8..].trim();
        if path.is_empty() || code == ' ' {
            continue;
        }
        let state = match code {
            'M' => EntryState::Modified,
            'A' => EntryState::New,
            'D' => EntryState::Missing,
            '!' => EntryState::Missing,
            '?' => EntryState::Unversioned,
            'I' => EntryState::Ignored,
            'C' => EntryState::Conflict,
            _ => continue,
        };
        entries.push(VcEntry {
            path: path.replace('\\', "/"),
            old_path: None,
            state,
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries
}

/// Run a version-control action against repository-relative paths.
pub fn action(root: &Path, action: VcAction, paths: &[String]) -> Result<(), VcError> {
    match detect(root).map(|(kind, _)| kind) {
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
            };
            let mut args: Vec<&str> = vec![verb];
            args.extend_from_slice(extra);
            args.extend(paths.iter().map(String::as_str));
            run("hg", root, &args)?;
            Ok(())
        }
        Some(VcKind::Subversion) => {
            let (verb, extra): (&str, &[&str]) = match action {
                VcAction::Add => ("add", &[]),
                VcAction::Discard => ("revert", &[]),
                VcAction::Remove => ("rm", &["--force"]),
                VcAction::Unstage => {
                    return Err(VcError::Unsupported(
                        "Subversion has no staging area".to_owned(),
                    ));
                }
            };
            let mut args: Vec<&str> = vec![verb];
            args.extend_from_slice(extra);
            args.extend(paths.iter().map(String::as_str));
            run("svn", root, &args)?;
            Ok(())
        }
        Some(other) => Err(VcError::Unsupported(format!(
            "{} support is not implemented yet",
            other.as_str()
        ))),
        None => Err(VcError::NotARepository(root.to_path_buf())),
    }
}

/// Commit the working copy with `message`.
pub fn commit(root: &Path, message: &str) -> Result<(), VcError> {
    match detect(root).map(|(kind, _)| kind) {
        Some(VcKind::Git) => git_commit(root, message),
        Some(VcKind::Mercurial) => {
            run("hg", root, &["commit", "-m", message])?;
            Ok(())
        }
        Some(VcKind::Subversion) => {
            run("svn", root, &["commit", "-m", message, "--non-interactive"])?;
            Ok(())
        }
        Some(other) => Err(VcError::Unsupported(format!(
            "{} commit is not implemented",
            other.as_str()
        ))),
        None => Err(VcError::NotARepository(root.to_path_buf())),
    }
}

/// Return the committed version of a path.
pub fn show_head(root: &Path, path: &str) -> Result<(Vec<u8>, String), VcError> {
    match detect(root).map(|(kind, _)| kind) {
        Some(VcKind::Git) => git_show_head(root, path),
        Some(VcKind::Mercurial) => {
            let bytes = run("hg", root, &["cat", "-r", ".", path])?;
            Ok((bytes, file_name(path)))
        }
        Some(VcKind::Subversion) => {
            let bytes = run(
                "svn",
                root,
                &["cat", "-r", "BASE", path, "--non-interactive"],
            )?;
            Ok((bytes, file_name(path)))
        }
        Some(other) => Err(VcError::Unsupported(format!(
            "{} comparison is not implemented",
            other.as_str()
        ))),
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
    match detect(root).map(|(kind, _)| kind) {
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
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    #[test]
    fn parses_mercurial_status() {
        let raw = "M src/main.rs\nA added.txt\nR removed.txt\n! missing.txt\n? untracked.txt\nI build/out\nC conflict.txt\n";
        let entries = parse_hg_status(raw);
        assert_eq!(entries.len(), 7);
        assert_eq!(entries[0].path, "added.txt");
        assert_eq!(entries[0].state, EntryState::New);
        let main = entries
            .iter()
            .find(|entry| entry.path == "src/main.rs")
            .unwrap();
        assert_eq!(main.state, EntryState::Modified);
        let missing = entries
            .iter()
            .find(|entry| entry.path == "missing.txt")
            .unwrap();
        assert_eq!(missing.state, EntryState::Missing);
        let ignored = entries
            .iter()
            .find(|entry| entry.path == "build/out")
            .unwrap();
        assert_eq!(ignored.state, EntryState::Ignored);
    }

    #[test]
    fn parses_subversion_status() {
        let raw = "M       src/main.rs\nA  +    added.txt\nD       removed.txt\n!       missing.txt\n?       untracked.txt\nI       build/out\nC       conflict.txt\n";
        let entries = parse_svn_status(raw);
        assert_eq!(entries.len(), 7);
        let main = entries
            .iter()
            .find(|entry| entry.path == "src/main.rs")
            .unwrap();
        assert_eq!(main.state, EntryState::Modified);
        let added = entries
            .iter()
            .find(|entry| entry.path == "added.txt")
            .unwrap();
        assert_eq!(added.state, EntryState::New);
        let conflict = entries
            .iter()
            .find(|entry| entry.path == "conflict.txt")
            .unwrap();
        assert_eq!(conflict.state, EntryState::Conflict);
    }
}

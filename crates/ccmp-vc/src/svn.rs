use std::{path::Path, time::Instant};

use serde::{Deserialize, de::DeserializeOwned};

use super::{EntryState, VcEntry, VcError, VcKind, VcStatus, run};

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "$value", default)]
    groups: Vec<StatusGroup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum StatusGroup {
    Target(StatusEntries),
    Changelist(StatusEntries),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct StatusEntries {
    #[serde(rename = "entry", default)]
    entries: Vec<StatusEntry>,
}

#[derive(Deserialize)]
struct StatusEntry {
    #[serde(rename = "@path")]
    path: String,
    #[serde(rename = "wc-status")]
    working: WorkingStatus,
}

#[derive(Deserialize)]
struct WorkingStatus {
    #[serde(rename = "@item")]
    item: String,
    #[serde(rename = "@props")]
    props: Option<String>,
    #[serde(rename = "@tree-conflicted", default)]
    tree_conflicted: bool,
    #[cfg(any(windows, test))]
    #[serde(rename = "@revision")]
    revision: Option<String>,
    #[cfg(any(windows, test))]
    #[serde(rename = "@copied", default)]
    copied: bool,
}

#[derive(Deserialize)]
struct Info {
    #[serde(rename = "entry", default)]
    entries: Vec<InfoEntry>,
}

#[derive(Deserialize)]
struct InfoEntry {
    #[serde(rename = "@path")]
    path: String,
    #[cfg(windows)]
    #[serde(rename = "@revision")]
    revision: String,
    #[cfg(windows)]
    url: Option<String>,
    #[serde(rename = "wc-info")]
    working: Option<WorkingInfo>,
}

#[derive(Deserialize)]
struct WorkingInfo {
    schedule: String,
}

impl Info {
    fn file(self, path: &Path) -> Option<InfoEntry> {
        self.entries
            .into_iter()
            .find(|entry| Path::new(&entry.path) == path)
    }
}

impl InfoEntry {
    fn replaced(&self) -> bool {
        self.working
            .as_ref()
            .is_some_and(|working| working.schedule == "replace")
    }
}

impl Status {
    fn entries(self) -> impl Iterator<Item = StatusEntry> {
        self.groups.into_iter().flat_map(|group| match group {
            StatusGroup::Target(group) | StatusGroup::Changelist(group) => group.entries,
            StatusGroup::Other => Vec::new(),
        })
    }

    fn into_rows(self) -> Vec<VcEntry> {
        let mut rows: Vec<_> = self
            .entries()
            .filter_map(|entry| {
                if entry.path.is_empty() {
                    return None;
                }
                Some(VcEntry {
                    path: if cfg!(windows) {
                        entry.path.replace('\\', "/")
                    } else {
                        entry.path
                    },
                    old_path: None,
                    state: entry.working.state()?,
                    staged: false,
                })
            })
            .collect();
        rows.sort_by(|left, right| left.path.cmp(&right.path));
        rows
    }

    #[cfg(any(windows, test))]
    fn replaced_revision(self, path: &Path) -> Option<String> {
        let entry = self.entries().find(|entry| {
            Path::new(&entry.path) == path
                && entry.working.item == "replaced"
                && !entry.working.copied
        })?;
        numeric_revision(entry.working.revision?)
    }
}

impl WorkingStatus {
    fn state(&self) -> Option<EntryState> {
        let props = self.props.as_deref();
        if self.tree_conflicted || props == Some("conflicted") || self.item == "conflicted" {
            return Some(EntryState::Conflict);
        }
        match self.item.as_str() {
            "modified" | "replaced" => Some(EntryState::Modified),
            "normal" if props == Some("modified") => Some(EntryState::Modified),
            "added" => Some(EntryState::New),
            "deleted" => Some(EntryState::Removed),
            "missing" | "incomplete" => Some(EntryState::Missing),
            "obstructed" => Some(EntryState::Error),
            "unversioned" => Some(EntryState::Unversioned),
            "ignored" => Some(EntryState::Ignored),
            _ => None,
        }
    }
}

fn read_xml<T: DeserializeOwned>(root: &Path, args: &[&str]) -> Result<T, VcError> {
    let raw = run("svn", root, args)?;
    quick_xml::de::from_reader(raw.as_slice()).map_err(|error| VcError::Command {
        command: format!("svn {}", args.join(" ")),
        message: format!("invalid XML response: {error}"),
    })
}

pub(super) fn status(root: &Path) -> Result<VcStatus, VcError> {
    let started = Instant::now();
    let snapshot: Status = read_xml(
        root,
        &["status", "--xml", "--no-ignore", "--non-interactive"],
    )?;
    let branch = run(
        "svn",
        root,
        &["info", "--show-item", "relative-url", "--non-interactive"],
    )
    .ok()
    .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
    .filter(|branch| !branch.is_empty());
    Ok(VcStatus {
        vcs: VcKind::Subversion.as_str().into(),
        root: root.to_string_lossy().into_owned(),
        branch,
        entries: snapshot.into_rows(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        capabilities: VcKind::Subversion.capabilities(),
    })
}

#[cfg(any(windows, test))]
fn numeric_revision(revision: String) -> Option<String> {
    revision.parse::<u64>().ok().map(|_| revision)
}

fn cat(root: &Path, revision: &str, target: &str) -> Result<Vec<u8>, VcError> {
    run(
        "svn",
        root,
        &["cat", "-r", revision, "--non-interactive", "--", target],
    )
}

pub(super) fn show_base(root: &Path, path: &str) -> Result<Vec<u8>, VcError> {
    let target = format!("./{path}@");
    let info = read_xml::<Info>(root, &["info", "--xml", "--non-interactive", "--", &target])
        .and_then(|info| info.file(Path::new(path)).ok_or_else(|| no_base(path)));
    #[cfg(windows)]
    if info.is_err() && !path.is_ascii() {
        return show_non_ascii_base(root, path);
    }
    if info?.replaced() {
        return read_replaced_base(root, path, &target);
    }
    cat(root, "BASE", &target)
}

fn no_base(path: &str) -> VcError {
    VcError::Unsupported(format!("no Subversion BASE for {path}"))
}

fn read_replaced_base(root: &Path, path: &str, target: &str) -> Result<Vec<u8>, VcError> {
    // In a replace with history, 'cat -r BASE' selects the copy source.
    // A local diff with ancestry instead reports deletion of the old node.
    let patch = run(
        "svn",
        root,
        &[
            "diff",
            "--internal-diff",
            "--git",
            "--no-diff-added",
            "--ignore-properties",
            "--force",
            "--depth",
            "empty",
            "--non-interactive",
            "--old",
            &format!("{target}BASE"),
            "--new",
            target,
        ],
    )?;
    deleted_contents(&patch).ok_or_else(|| no_base(path))
}

const DIFF_SEPARATOR: &[u8] =
    b"===================================================================";

fn diff_line<'a>(remaining: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let end = remaining
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))?;
    let (body, tail) = remaining.split_at(end);
    let (eol, rest) = tail.split_at(if tail.starts_with(b"\r\n") { 2 } else { 1 });
    *remaining = rest;
    Some((body, eol))
}

fn addition_summary(mut tail: &[u8], index: &[u8]) -> Option<()> {
    if !tail.is_empty() {
        let suffix = diff_line(&mut tail)?.0.strip_prefix(index)?;
        if !suffix.starts_with(b" (")
            || !suffix.ends_with(b")")
            || diff_line(&mut tail)?.0 != DIFF_SEPARATOR
            || !tail.is_empty()
        {
            return None;
        }
    }
    Some(())
}

fn deleted_contents(mut patch: &[u8]) -> Option<Vec<u8>> {
    let index = diff_line(&mut patch)?.0;
    if !index.starts_with(b"Index: ")
        || diff_line(&mut patch)?.0 != DIFF_SEPARATOR
        || !diff_line(&mut patch)?.0.starts_with(b"diff --git ")
        || !diff_line(&mut patch)?.0.starts_with(b"deleted file mode ")
    {
        return None;
    }
    if addition_summary(patch, index).is_some() {
        return Some(Vec::new());
    }
    if !diff_line(&mut patch)?.0.starts_with(b"--- a/")
        || !diff_line(&mut patch)?.0.starts_with(b"+++ b/")
    {
        return None;
    }
    let range = diff_line(&mut patch)?
        .0
        .strip_prefix(b"@@ -1")?
        .strip_suffix(b" +0,0 @@")?;
    let count = if range.is_empty() {
        1
    } else {
        std::str::from_utf8(range.strip_prefix(b",")?)
            .ok()?
            .parse::<usize>()
            .ok()?
    };
    if count == 0 || count > patch.len() / 2 {
        return None;
    }
    let mut bytes = Vec::with_capacity(patch.len());
    let mut last_eol = 0;
    for _ in 0..count {
        let (line, eol) = diff_line(&mut patch)?;
        bytes.extend_from_slice(line.strip_prefix(b"-")?);
        bytes.extend_from_slice(eol);
        last_eol = eol.len();
    }
    // The marker is localized. Its backslash and leading space are fixed.
    if patch.starts_with(b"\\ ") {
        diff_line(&mut patch)?;
        bytes.truncate(bytes.len() - last_eol);
    }
    addition_summary(patch, index)?;
    Some(bytes)
}

#[cfg(windows)]
fn show_non_ascii_base(root: &Path, path: &str) -> Result<Vec<u8>, VcError> {
    let relative_path = Path::new(path);
    // Query by working directory when the client's argv cannot address the file.
    let root = root.canonicalize()?;
    let parent = root
        .join(relative_path.parent().unwrap_or(Path::new("")))
        .canonicalize()?;
    if !parent.starts_with(&root) {
        return Err(VcError::Unsupported(format!(
            "repository path leaves the working copy: {path}"
        )));
    }
    let name = Path::new(relative_path.file_name().expect("checked repository path"));
    let snapshot: Info = read_xml(
        &parent,
        &[
            "info",
            "--xml",
            "--depth",
            "files",
            "--non-interactive",
            ".",
        ],
    )?;
    let entry = snapshot.file(name).ok_or_else(|| no_base(path))?;
    let revision = if entry.replaced() {
        // The info revision of a copied replacement is the source revision.
        // Use a revision only when status actually reports the old one.
        let snapshot: Status = read_xml(
            &parent,
            &["status", "--xml", "--depth", "files", "--non-interactive"],
        )?;
        snapshot.replaced_revision(name)
    } else {
        numeric_revision(entry.revision)
    };
    let revision = revision.ok_or_else(|| no_base(path))?;
    let url = entry
        .url
        .filter(|url| url.is_ascii())
        .ok_or_else(|| no_base(path))?;
    cat(&parent, &revision, &format!("{url}@{revision}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subversion_status_reads_working_properties_conflicts_and_literal_paths() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<status>
  <target path=".">
    <entry path="same"><wc-status item="normal" props="normal"/></entry>
    <entry path="replace.txt"><wc-status item="replaced" revision="17" props="none"/></entry>
    <entry path="copy.txt"><wc-status item="replaced" revision="22" copied="true" props="none"/></entry>
    <entry path="modified.txt"><wc-status item="modified" props="normal"/></entry>
    <entry path="added.txt"><wc-status item="added" props="none"/></entry>
    <entry path="gone.txt"><wc-status item="deleted" props="none"/></entry>
    <entry path="missing.txt"><wc-status item="missing" props="none"/></entry>
    <entry path="ignored"><wc-status item="ignored" props="none"/></entry>
    <entry path="new"><wc-status item="unversioned" props="none"/></entry>
    <entry path="text-conflict"><wc-status item="conflicted" props="normal"/></entry>
    <entry path="tree"><wc-status item="missing" tree-conflicted="true" props="none"/></entry>
    <entry path="obstructed"><wc-status item="obstructed" props="none"/></entry>
  </target>
  <changelist name="review">
    <entry path=" 中文 &amp; @.txt "><wc-status item="normal" props="modified"/></entry>
    <entry path="prop-conflict"><wc-status item="normal" props="conflicted"/></entry>
  </changelist>
</status>"#;
        let snapshot: Status = quick_xml::de::from_str(xml).unwrap();
        let rows: Vec<_> = snapshot
            .into_rows()
            .into_iter()
            .map(|row| (row.path, row.state))
            .collect();
        let expected = [
            (" 中文 & @.txt ", EntryState::Modified),
            ("added.txt", EntryState::New),
            ("copy.txt", EntryState::Modified),
            ("gone.txt", EntryState::Removed),
            ("ignored", EntryState::Ignored),
            ("missing.txt", EntryState::Missing),
            ("modified.txt", EntryState::Modified),
            ("new", EntryState::Unversioned),
            ("obstructed", EntryState::Error),
            ("prop-conflict", EntryState::Conflict),
            ("replace.txt", EntryState::Modified),
            ("text-conflict", EntryState::Conflict),
            ("tree", EntryState::Conflict),
        ];
        assert_eq!(rows, expected.map(|(path, state)| (path.to_owned(), state)));
        let snapshot: Status = quick_xml::de::from_str(xml).unwrap();
        assert_eq!(
            snapshot
                .replaced_revision(Path::new("replace.txt"))
                .as_deref(),
            Some("17")
        );
        let snapshot: Status = quick_xml::de::from_str(xml).unwrap();
        assert_eq!(snapshot.replaced_revision(Path::new("copy.txt")), None);
    }

    #[test]
    fn a_replaced_base_requires_one_complete_deletion() {
        let header = b"Index: file.txt\n===================================================================\n\
                       diff --git a/file.txt b/file.txt\ndeleted file mode 100644\n";
        let body = b"--- a/file.txt\t(revision 1)\n+++ b/file.txt\t(nonexistent)\n\
                     @@ -1,2 +0,0 @@\n-first\r\n";
        let mut patch = [header.as_slice(), body.as_slice()].concat();
        assert_eq!(deleted_contents(&patch), None);
        patch.extend_from_slice(b"-last\n\\ No newline at end of file\n");
        assert_eq!(
            deleted_contents(&patch).as_deref(),
            Some(&b"first\r\nlast"[..])
        );

        patch.extend_from_slice(b"Index: different.txt (added)\n");
        patch.extend_from_slice(DIFF_SEPARATOR);
        patch.push(b'\n');
        assert_eq!(deleted_contents(&patch), None);
    }
}

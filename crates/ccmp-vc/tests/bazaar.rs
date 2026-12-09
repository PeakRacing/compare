use std::{fs, path::Path, process::Command};

use ccmp_vc::{EntryState, VcAction, VcCommand, action, command, commit, show_head, status};

fn bzr(root: &Path, args: &[&str]) {
    let output = Command::new("bzr")
        .current_dir(root)
        .env("BZR_EMAIL", "CCMP Test <qa@example.invalid>")
        .env("BRZ_EMAIL", "CCMP Test <qa@example.invalid>")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires the Bazaar-compatible bzr command"]
fn reads_real_bazaar_changes_and_original_rename_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tree");
    fs::create_dir(&root).unwrap();
    let bzr = |args: &[&str]| bzr(&root, args);
    bzr(&["init", "--format=2a"]);
    fs::write(root.join("original"), [0, 0xff, 13, 10]).unwrap();
    fs::write(root.join("missing"), "gone").unwrap();
    bzr(&["add"]);
    bzr(&["commit", "-m", "base"]);
    bzr(&["mv", "original", "新 name"]);
    fs::write(root.join("  added"), "added").unwrap();
    bzr(&["add"]);
    fs::remove_file(root.join("missing")).unwrap();
    fs::write(root.join("original"), "replacement").unwrap();
    let rows = status(&root).unwrap().entries;
    assert_eq!(rows.len(), 4, "{rows:?}");
    for (path, state, old) in [
        ("  added", EntryState::New, None),
        ("missing", EntryState::Missing, None),
        ("original", EntryState::Unversioned, None),
        ("新 name", EntryState::Modified, Some("original")),
    ] {
        let row = rows.iter().find(|row| row.path == path).unwrap();
        assert_eq!((row.state, row.old_path.as_deref()), (state, old));
    }
    assert_eq!(show_head(&root, "original").unwrap().0, [0, 0xff, 13, 10]);
}

#[test]
#[ignore = "requires the Bazaar-compatible bzr command"]
fn commits_pulls_and_pushes_between_local_branches() {
    let temp = tempfile::tempdir().unwrap();
    let origin = temp.path().join("origin");
    let copy = temp.path().join("working copy");
    fs::create_dir(&origin).unwrap();
    bzr(&origin, &["init", "--format=2a"]);
    let name = "中文 file.txt";
    fs::write(origin.join(name), b"base\n").unwrap();
    bzr(&origin, &["add", name]);
    bzr(&origin, &["commit", "-m", "base"]);
    bzr(temp.path(), &["branch", "origin", "working copy"]);
    bzr(&copy, &["push", "--remember", "../origin"]);
    bzr(
        &copy,
        &["whoami", "--branch", "CCMP Test <qa@example.invalid>"],
    );

    fs::write(origin.join(name), b"upstream\r\n").unwrap();
    bzr(&origin, &["commit", "-m", "upstream change"]);
    let pulled = command(&copy, VcCommand::Update).unwrap();
    assert!(pulled.success, "{}", pulled.output);
    assert_eq!(fs::read(copy.join(name)).unwrap(), b"upstream\r\n");

    let edited = "本地修改 🧪\r\n".as_bytes();
    fs::write(copy.join(name), edited).unwrap();
    commit(&copy, "local edit").unwrap();
    assert!(status(&copy).unwrap().entries.is_empty());
    assert_eq!(show_head(&origin, name).unwrap().0, b"upstream\r\n");
    let pushed = command(&copy, VcCommand::Push).unwrap();
    assert!(pushed.success, "{}", pushed.output);
    assert_eq!(show_head(&origin, name).unwrap().0, edited);

    fs::write(origin.join(name), b"divergent origin\n").unwrap();
    bzr(&origin, &["commit", "-m", "origin diverges"]);
    fs::write(copy.join(name), b"divergent copy\n").unwrap();
    commit(&copy, "copy diverges").unwrap();
    let rejected = command(&copy, VcCommand::Push).unwrap();
    assert!(!rejected.success && !rejected.output.trim().is_empty());
    assert_eq!(show_head(&origin, name).unwrap().0, b"divergent origin\n");
    assert_eq!(show_head(&copy, name).unwrap().0, b"divergent copy\n");
}

#[test]
#[ignore = "requires a Bazaar client supporting individual Windows file operations"]
fn path_actions_only_change_the_selected_file() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    bzr(root, &["init", "--format=2a"]);
    let target = "--中文 file";
    let sibling = "other.txt";
    let apply = |op| action(root, op, &[target.to_owned()]).unwrap();
    let state = |path: &str| {
        status(root)
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.path == path)
            .map(|e| e.state)
    };
    fs::write(root.join(target), [0, 255, 13, 10]).unwrap();
    fs::write(root.join(sibling), b"keep").unwrap();
    apply(VcAction::Add);
    assert_eq!(state(target), Some(EntryState::New));
    assert_eq!(state(sibling), Some(EntryState::Unversioned));
    bzr(root, &["commit", "-m", "base"]);
    fs::write(root.join(target), b"edited").unwrap();
    apply(VcAction::Discard);
    assert_eq!(fs::read(root.join(target)).unwrap(), [0, 255, 13, 10]);
    apply(VcAction::Remove);
    assert!(!root.join(target).exists());
    assert_eq!(state(target), Some(EntryState::Removed));
    assert_eq!(state(sibling), Some(EntryState::Unversioned));
    assert_eq!(fs::read(root.join(sibling)).unwrap(), b"keep");
}

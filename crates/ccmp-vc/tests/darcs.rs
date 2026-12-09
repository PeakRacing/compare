use std::{fs, path::Path, process::Command};

use ccmp_vc::{EntryState, VcAction, VcCommand, action, command, commit, show_head, status};

fn darcs(root: &Path, args: &[&str]) {
    let output = Command::new("darcs")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires darcs on PATH"]
fn clean_modified_renamed_and_untracked_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    darcs(root, &["init"]);
    assert!(status(root).unwrap().entries.is_empty());
    fs::write(root.join(" original"), b"base\n").unwrap();
    action(root, VcAction::Add, &[" original".into()]).unwrap();
    assert_eq!(status(root).unwrap().entries[0].state, EntryState::New);
    darcs(root, &["record", "-a", "-m", "base", "--author", "QA"]);
    darcs(root, &["move", "./ original", "./new name"]);
    fs::write(root.join("new name"), b"modified\n").unwrap();
    fs::write(root.join(" untracked"), b"keep").unwrap();
    let rows = status(root).unwrap().entries;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(
        (rows[0].path.as_str(), rows[0].state),
        (" untracked", EntryState::Unversioned)
    );
    assert_eq!(
        (
            rows[1].path.as_str(),
            rows[1].state,
            rows[1].old_path.as_deref()
        ),
        ("new name", EntryState::Modified, Some(" original"))
    );
    assert_eq!(show_head(root, " original").unwrap().0, b"base\n");
    assert_eq!(fs::read(root.join("new name")).unwrap(), b"modified\n");
}

#[test]
#[ignore = "requires darcs on PATH"]
fn local_clone_pull_push_discard_and_remove() {
    let temp = tempfile::tempdir().unwrap();
    let origin = temp.path().join("origin");
    fs::create_dir(&origin).unwrap();
    darcs(&origin, &["init"]);
    fs::write(
        origin.join("_darcs/prefs/author"),
        "QA <qa@example.invalid>\n",
    )
    .unwrap();
    let name = "-selected file";
    let paths = [name.to_owned()];
    fs::write(origin.join(name), b"base\n").unwrap();
    action(&origin, VcAction::Add, &paths).unwrap();
    commit(&origin, "initial").unwrap();
    darcs(temp.path(), &["clone", "origin", "copy"]);
    let copy = temp.path().join("copy");
    fs::write(
        copy.join("_darcs/prefs/author"),
        "QA <qa@example.invalid>\n",
    )
    .unwrap();
    fs::write(copy.join("sibling"), b"keep").unwrap();
    fs::write(copy.join(name), b"temporary\n").unwrap();
    action(&copy, VcAction::Discard, &paths).unwrap();
    assert_eq!(fs::read(copy.join(name)).unwrap(), b"base\n");
    fs::write(origin.join(name), b"from origin\n").unwrap();
    commit(&origin, "upstream change").unwrap();
    let pull = command(&copy, VcCommand::Update).unwrap();
    assert!(pull.success, "{}", pull.output);
    assert_eq!(fs::read(copy.join(name)).unwrap(), b"from origin\n");
    fs::write(copy.join(name), b"from copy\n").unwrap();
    commit(&copy, "clone change").unwrap();
    let push = command(&copy, VcCommand::Push).unwrap();
    assert!(push.success, "{}", push.output);
    assert_eq!(show_head(&origin, name).unwrap().0, b"from copy\n");
    action(&copy, VcAction::Remove, &paths).unwrap();
    commit(&copy, "remove selected").unwrap();
    darcs(temp.path(), &["clone", "copy", "after-remove"]);
    assert!(!temp.path().join("after-remove").join(name).exists());
    assert_eq!(fs::read(copy.join("sibling")).unwrap(), b"keep");
}

#[test]
#[ignore = "requires a darcs locale supporting Chinese file names"]
fn chinese_working_copy_path_round_trips() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    darcs(root, &["init"]);
    let name = " 中文.txt";
    fs::write(root.join(name), b"original\n").unwrap();
    let entries = status(root).unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, name);
    action(root, VcAction::Add, &[entries[0].path.clone()]).unwrap();
    darcs(root, &["record", "-a", "-m", "base", "--author", "QA"]);
    assert_eq!(show_head(root, name).unwrap().0, b"original\n");
}

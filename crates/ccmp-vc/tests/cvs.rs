use std::{fs, path::Path, process::Command};

use ccmp_vc::{EntryState, VcAction, VcCommand, action, command, commit, show_head, status};

fn cvs(dir: &Path, args: &[&str]) {
    let output = Command::new("cvs")
        .current_dir(dir)
        .args(["-f", "-q"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn create_checkouts(base: &Path) {
    let repo = base.join("repo");
    let source = base.join("seed");
    fs::create_dir(&source).unwrap();
    #[cfg(windows)]
    let repo = {
        let out = Command::new("cygpath")
            .arg("-u")
            .arg(repo)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    };
    #[cfg(windows)]
    let repo = repo.as_str();
    #[cfg(not(windows))]
    let repo = repo.to_str().unwrap();
    cvs(base, &["-d", repo, "init"]);
    fs::write(source.join("incoming"), "old\n").unwrap();
    cvs(
        &source,
        &["-d", repo, "import", "-m", "base", "mod", "VENDOR", "v1"],
    );
    for name in ["first", "second"] {
        cvs(base, &["-d", repo, "checkout", "-d", name, "mod"]);
    }
}

#[test]
#[ignore = "requires CVS (MSYS2 CVS and cygpath on Windows)"]
fn incoming_revision_and_local_paths_survive_status_scan() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    create_checkouts(base);
    let first = base.join("first");
    let second = base.join("second");
    fs::write(second.join("incoming"), "new value\n").unwrap();
    cvs(&second, &["commit", "-m", "incoming revision", "incoming"]);
    fs::write(first.join(" new file"), "local").unwrap();
    let entries = status(&first).unwrap().entries;
    let rows: Vec<_> = entries.iter().map(|e| (e.path.as_str(), e.state)).collect();
    assert_eq!(
        rows,
        [
            (" new file", EntryState::Unversioned),
            ("incoming", EntryState::NeedsUpdate)
        ]
    );
    assert_eq!(show_head(&first, "incoming").unwrap().0, b"new value\n");
    assert_eq!(fs::read(first.join("incoming")).unwrap(), b"old\n");
    assert_eq!(fs::read(first.join(" new file")).unwrap(), b"local");
}

#[test]
#[ignore = "requires CVS (MSYS2 CVS and cygpath on Windows)"]
fn writes_only_affect_the_selected_literal_path() {
    let temp = tempfile::tempdir().unwrap();
    create_checkouts(temp.path());
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    let name = " - report.txt";
    let sibling = "- report.txt";
    let selected = [name.to_owned()];
    fs::write(first.join(name), b"committed\n").unwrap();
    fs::write(first.join(sibling), b"keep\n").unwrap();
    action(&first, VcAction::Add, &selected).unwrap();
    let rows = status(&first).unwrap().entries;
    assert!(
        rows.iter()
            .any(|row| row.path == name && row.state == EntryState::New)
    );
    assert!(
        rows.iter()
            .any(|row| row.path == sibling && row.state == EntryState::Unversioned)
    );
    commit(&first, "add selected file").unwrap();
    assert_eq!(show_head(&first, name).unwrap().0, b"committed\n");
    fs::write(first.join(name), b"discard this edit\n").unwrap();
    action(&first, VcAction::Discard, &selected).unwrap();
    assert_eq!(fs::read(first.join(name)).unwrap(), b"committed\n");
    let updated = command(&second, VcCommand::Update).unwrap();
    assert!(updated.success, "{}", updated.output);
    assert_eq!(fs::read(second.join(name)).unwrap(), b"committed\n");
    assert!(!second.join(sibling).exists());
    action(&first, VcAction::Remove, &selected).unwrap();
    let rows = status(&first).unwrap().entries;
    assert!(
        rows.iter()
            .any(|row| row.path == name && row.state == EntryState::Removed)
    );
    commit(&first, "remove selected file").unwrap();
    let updated = command(&second, VcCommand::Update).unwrap();
    assert!(updated.success, "{}", updated.output);
    assert!(!second.join(name).exists());
    assert_eq!(fs::read(first.join(sibling)).unwrap(), b"keep\n");
}

#[test]
#[ignore = "requires CVS (MSYS2 CVS and cygpath on Windows)"]
fn status_preserves_an_unresolved_working_copy() {
    let temp = tempfile::tempdir().unwrap();
    create_checkouts(temp.path());
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    fs::write(second.join("incoming"), b"overlapping repository edit\n").unwrap();
    commit(&second, "overlap").unwrap();
    fs::write(first.join("incoming"), b"overlapping local edit\n").unwrap();
    let update = command(&first, VcCommand::Update).unwrap();
    assert!(
        update.output.lines().any(|line| line == "C incoming"),
        "{}",
        update.output
    );
    let conflicted = fs::read(first.join("incoming")).unwrap();
    let rows = status(&first).unwrap().entries;
    assert!(
        rows.iter()
            .any(|row| row.path == "incoming" && row.state == EntryState::Conflict),
        "{rows:?}"
    );
    assert_eq!(fs::read(first.join("incoming")).unwrap(), conflicted);

    // CVS records conflict timestamps with one-second resolution.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(first.join("incoming"), b"resolved both edits\n").unwrap();
    commit(&first, "resolve overlap").unwrap();
    assert_eq!(
        show_head(&second, "incoming").unwrap().0,
        b"resolved both edits\n"
    );
}

#[test]
#[ignore = "requires CVS (MSYS2 CVS and cygpath on Windows)"]
fn unavailable_repository_is_reported_as_a_scan_error() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    create_checkouts(base);
    fs::rename(base.join("repo"), base.join("offline")).unwrap();
    let first = base.join("first");
    assert!(matches!(
        status(&first),
        Err(ccmp_vc::VcError::Command { .. })
    ));
    assert_eq!(fs::read(first.join("incoming")).unwrap(), b"old\n");
}

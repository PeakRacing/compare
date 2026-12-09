use std::{fs, process::Command};

use ccmp_vc::{EntryState, show_head, status};

#[test]
#[ignore = "requires Mercurial"]
fn copy_and_rename_rows_open_their_committed_source() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let hg = |args: &[&str]| {
        let output = Command::new("hg")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    hg(&["init"]);
    let original = [0, 255, 13, 10];
    fs::write(root.join("source.bin"), original).unwrap();
    hg(&["add", "source.bin"]);
    hg(&["commit", "-u", "QA", "-m", "baseline"]);
    hg(&["copy", "source.bin", " copy.bin"]);
    hg(&["rename", "source.bin", "renamed.bin"]);
    fs::write(root.join("renamed.bin"), b"edited").unwrap();

    let rows = status(root).unwrap().entries;
    for name in [" copy.bin", "renamed.bin"] {
        let row = rows.iter().find(|r| r.path == name).unwrap();
        assert_eq!(row.old_path.as_deref(), Some("source.bin"));
        assert_eq!(
            show_head(root, row.old_path.as_ref().unwrap()).unwrap().0,
            original
        );
    }
    assert!(
        rows.iter()
            .any(|r| r.path == "source.bin" && r.state == EntryState::Missing)
    );
}

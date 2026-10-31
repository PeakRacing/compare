//! End-to-end tests for the `ccmp` binary.

use std::fs;
use std::path::Path;
use std::process::Command;

fn write(path: &Path, text: &str) {
    fs::write(path, text).expect("write fixture");
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ccmp"))
        .args(args)
        .output()
        .expect("run ccmp")
}

#[test]
fn merge_without_conflicts_writes_output() {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = dir.path().join("base.txt");
    let local = dir.path().join("local.txt");
    let remote = dir.path().join("remote.txt");
    let out = dir.path().join("merged.txt");
    write(&base, "a\nb\nc\n");
    write(&local, "A\nb\nc\n");
    write(&remote, "a\nb\nC\n");

    let output = run(&[
        "merge",
        base.to_str().unwrap(),
        local.to_str().unwrap(),
        remote.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(out).unwrap(), "A\nb\nC\n");
}

#[test]
fn merge_conflict_exits_one_and_writes_markers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = dir.path().join("base.txt");
    let local = dir.path().join("local.txt");
    let remote = dir.path().join("remote.txt");
    let out = dir.path().join("merged.txt");
    write(&base, "a\nb\nc\n");
    write(&local, "a\nL\nc\n");
    write(&remote, "a\nR\nc\n");

    let output = run(&[
        "merge",
        base.to_str().unwrap(),
        local.to_str().unwrap(),
        remote.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let text = fs::read_to_string(out).unwrap();
    assert!(text.contains("<<<<<<< LOCAL"));
    assert!(text.contains("======="));
    assert!(text.contains(">>>>>>> REMOTE"));
}

#[test]
fn merge_favor_local_resolves_conflict() {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = dir.path().join("base.txt");
    let local = dir.path().join("local.txt");
    let remote = dir.path().join("remote.txt");
    let out = dir.path().join("merged.txt");
    write(&base, "a\nb\nc\n");
    write(&local, "a\nL\nc\n");
    write(&remote, "a\nR\nc\n");

    let output = run(&[
        "merge",
        base.to_str().unwrap(),
        local.to_str().unwrap(),
        remote.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--favor",
        "local",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(out).unwrap(), "a\nL\nc\n");
}

#[test]
fn diff_prints_hunks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let left = dir.path().join("left.txt");
    let right = dir.path().join("right.txt");
    write(&left, "a\nb\n");
    write(&right, "a\nB\n");
    let output = run(&["diff", left.to_str().unwrap(), right.to_str().unwrap()]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("@@ -1..2 +1..2 (~)"), "{stdout}");
    assert!(stdout.contains("-b"));
    assert!(stdout.contains("+B"));
}

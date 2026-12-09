//! End-to-end tests for the `ccmp` binary.

use std::fs;
use std::path::Path;
use std::process::Command;

fn write(path: &Path, text: &str) {
    fs::write(path, text).expect("write fixture");
}

fn cli() -> Command {
    // A cross-built test can run on a host with a different mount path.
    Command::new(
        std::env::var_os("CARGO_BIN_EXE_ccmp").unwrap_or_else(|| env!("CARGO_BIN_EXE_ccmp").into()),
    )
}

fn run(args: &[&str]) -> std::process::Output {
    cli().args(args).output().expect("run ccmp")
}

#[test]
fn closed_report_pipe_returns_a_cli_error() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left");
    let right = dir.path().join("right");
    write(&left, "base\n");
    write(&right, "changed\n");
    for args in [
        vec!["diff", "--json", "left", "right"],
        vec!["diff", "--binary", "left", "right"],
        vec!["diff", "--binary", "--json", "left", "right"],
        vec!["merge", "left", "left", "right"],
        vec!["merge", "--json", "left", "left", "right"],
    ] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let output = cli()
            .args(&args)
            .current_dir(dir.path())
            .stdout(writer)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
        assert!(output.stderr.starts_with(b"ccmp: "), "{args:?}: {output:?}");
    }
}

#[test]
fn binary_diff_counts_changed_and_missing_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.bin");
    let right = dir.path().join("right.bin");
    fs::write(&left, [0, 1, 2, 3]).unwrap();
    fs::write(&right, [0, 1, 9, 3, 5]).unwrap();
    let args = ["diff", left.to_str().unwrap(), right.to_str().unwrap()];
    assert!(!run(&args).status.success());
    let output = run(&[&args[..], &["--binary", "--json"]].concat());
    assert!(output.status.success());
    let stats: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(stats["changed_bytes"], 2);
}

#[test]
fn binary_counts_across_blocks_and_unequal_tails_in_either_direction() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = ["a.bin", "b.bin"].map(|p| dir.path().join(p));
    let block = 64 * 1024;
    let short = vec![0x56; 2 * block];
    let mut long = short.clone();
    for at in [0, block - 1, block, short.len() - 1] {
        long[at] ^= 1;
    }
    long.resize(long.len() + block + 3, 0);
    for (left, right, changes) in [
        (&short[..], &long[..], block + 7),
        (&long[..], &short[..], block + 7),
        (&long[..], &[][..], long.len()),
        (&short[..], &short[..], 0),
        (&[][..], &[][..], 0),
    ] {
        fs::write(&a, left).unwrap();
        fs::write(&b, right).unwrap();
        let output = run(&[
            "diff",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
            "--binary",
            "--json",
        ]);
        assert!(output.status.success(), "{output:?}");
        let stats: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            stats,
            serde_json::json!({"left_bytes":left.len(), "right_bytes":right.len(), "changed_bytes":changes})
        );
    }
}

#[test]
fn binary_comparison_rejects_oversized_and_non_file_inputs_without_a_partial_report() {
    let dir = tempfile::tempdir().unwrap();
    let small = dir.path().join("small.bin");
    let large = dir.path().join("large.bin");
    fs::write(&small, []).unwrap();
    fs::File::create(&large)
        .unwrap()
        .set_len(ccmp_io::DEFAULT_MAX_BYTES + 1)
        .unwrap();
    for input in [large.as_path(), dir.path()] {
        for (left, right) in [(small.as_path(), input), (input, small.as_path())] {
            let result = run(&[
                "diff",
                left.to_str().unwrap(),
                right.to_str().unwrap(),
                "--binary",
                "--json",
            ]);
            assert_eq!(result.status.code(), Some(1));
            assert!(result.stdout.is_empty());
            assert!(String::from_utf8_lossy(&result.stderr).contains(input.to_str().unwrap()));
        }
    }
}

#[test]
fn merge_decodes_each_input_before_opening_the_output() {
    let dir = tempfile::tempdir().unwrap();
    let [base, local, remote, out] =
        ["base", "local", "remote", "out"].map(|name| dir.path().join(name));
    fs::write(&base, b"\xd6\xd0\r\nx\r\nz").unwrap();
    let utf16: Vec<u8> = "中\n本地\nz"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    fs::write(&local, utf16).unwrap();
    write(&remote, "中\nx\n远端");
    let args = [
        "merge",
        base.to_str().unwrap(),
        local.to_str().unwrap(),
        remote.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--json",
        "--base-encoding",
        "GB2312",
        "--local-encoding",
        "UTF-16LE",
        "--remote-encoding",
        "UTF-8",
    ];
    let success = run(&args);
    assert!(success.status.success(), "{success:?}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "中\n本地\n远端");
    let report: serde_json::Value = serde_json::from_slice(&success.stdout).unwrap();
    assert_eq!(report["text"], "中\n本地\n远端");
    fs::write(&remote, [0xff]).unwrap();
    write(&out, "保留原文");
    let failed = run(&args);
    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stdout.is_empty() && !failed.stderr.is_empty());
    assert_eq!(fs::read_to_string(&out).unwrap(), "保留原文");
}

#[test]
fn explicit_encoding_and_optional_line_ending_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.txt");
    let right = dir.path().join("right.txt");
    fs::write(&left, b"\xd6\xd0\xce\xc4\r\n").unwrap();
    write(&right, "中文\n");
    let args = [
        "diff",
        left.to_str().unwrap(),
        right.to_str().unwrap(),
        "--left-encoding",
        "GB2312",
        "--right-encoding",
        "UTF-8",
        "--json",
    ];
    let usual: serde_json::Value = serde_json::from_slice(&run(&args).stdout).unwrap();
    let strict: serde_json::Value =
        serde_json::from_slice(&run(&[&args[..], &["--compare-eol"]].concat()).stdout).unwrap();
    assert_eq!(usual["added"], 0);
    assert_eq!(strict["added"], 1);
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
fn merge_json_reports_the_result_written_to_output() {
    let dir = tempfile::tempdir().unwrap();
    let [base, local, remote, out] =
        ["base", "local", "remote", "merged"].map(|name| dir.path().join(name));
    write(&base, "首行\n旧值\n");
    write(&local, "首行\n本地\n");
    for (remote_text, conflicts) in [("首行\n旧值\n", 0), ("首行\n远端\n", 1)] {
        write(&remote, remote_text);
        write(&out, "previous output");
        let result = run(&[
            "merge",
            base.to_str().unwrap(),
            local.to_str().unwrap(),
            remote.to_str().unwrap(),
            "--json",
            "-o",
            out.to_str().unwrap(),
        ]);
        assert_eq!(result.status.code(), Some(conflicts));
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["conflicts"], conflicts);
        assert_eq!(
            fs::read_to_string(&out).unwrap(),
            report["text"].as_str().unwrap()
        );
    }
    let invalid = run(&[
        "merge",
        base.to_str().unwrap(),
        local.to_str().unwrap(),
        remote.to_str().unwrap(),
        "--json",
        "-o",
        dir.path().to_str().unwrap(),
    ]);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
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

#[test]
fn text_patch_preserves_hunk_positions_unicode_and_trailing_blank_line() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.txt");
    let right = dir.path().join("right.txt");
    write(&left, "首行\n去掉🧭\n锚一\n旧\n锚二\n结尾");
    write(&right, "首行\n锚一\n新\n锚二\n加上🙂\n结尾\n");
    let output = run(&["diff", left.to_str().unwrap(), right.to_str().unwrap()]);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!(
            "@@ -1..2 +1..1 (-)\n-去掉🧭\n",
            "@@ -3..4 +2..3 (~)\n-旧\n+新\n",
            "@@ -5..5 +4..5 (+)\n+加上🙂\n",
            "@@ -6..6 +6..7 (+)\n+\n",
        )
    );
}

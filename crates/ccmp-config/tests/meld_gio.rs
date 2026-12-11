#![cfg(any(windows, target_os = "linux"))]

use std::{fs, process::Command};

#[test]
#[ignore = "requires Python 3 and system GIO on Linux or CCMP_MELD_GIO_DIR on Windows"]
fn exchanges_file_uris_with_installed_meld_gio() {
    #[cfg(windows)]
    let gio_dir = std::env::var_os("CCMP_MELD_GIO_DIR").expect("set CCMP_MELD_GIO_DIR");
    #[cfg(target_os = "linux")]
    let gio_dir = std::ffi::OsString::new();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let paths = ["样本 ;#%.txt", "样本 ;#%.txt."].map(|name| root.join(name));
    let contents = [b"ordinary".as_slice(), b"literal".as_slice()];
    for (path, bytes) in paths.iter().zip(contents) {
        fs::write(path, bytes).unwrap();
    }
    let exported = root.join("export.meldcmp");
    let returned = root.join("return.meldcmp");
    let session = ccmp_config::format_saved_comparison_with_decoders(
        "File",
        &paths.each_ref().map(|p| p.to_str().unwrap().to_owned()),
        Some(ccmp_config::SavedFileView::Text),
        &[Some("GB2312".into()), None],
    )
    .unwrap();
    // Exercise both local URI spellings against Meld's actual GIO reader.
    // Keep the second file's verbatim Windows path (including the final dot).
    let alternate = session
        .replacen("uris = file://", "uris = FiLe:", 1)
        .replace(";file://", ";FILE://");
    let cr_only = session.replace('\n', "\r");
    for text in [session, alternate, cr_only] {
        fs::write(&exported, text).unwrap();
        let imported = ccmp_config::read_saved_comparison(&exported).unwrap();
        assert_eq!(imported.encodings, [Some("GB2312".into()), None]);
        for (reopened, expected) in imported.paths.iter().zip(contents) {
            assert_eq!(fs::read(reopened).unwrap(), expected);
        }
        let result = Command::new(if cfg!(windows) { "python" } else { "python3" })
            .args(["-c", include_str!("meld_gio.py")])
            .arg(&gio_dir)
            .arg(&exported)
            .arg(&returned)
            .args(&paths)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let comparison = ccmp_config::read_saved_comparison(&returned).unwrap();
        // ConfigParser re-exports only Meld's standard fields.
        assert!(comparison.encodings.is_empty());
        assert_eq!(comparison.paths.len(), paths.len());
        for (reopened, expected) in comparison.paths.iter().zip(contents) {
            assert_eq!(fs::read(reopened).unwrap(), expected);
        }
    }
}

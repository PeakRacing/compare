use std::fs;
use std::path::Path;
use std::sync::Arc;

use ccmp_service::{
    AppState, CopyDirection, LoadTextOptions, PairOptions, PairView, SaveError, TextEdit, Utf8Edit,
    compare_pair, open_pair,
};

fn open(state: &AppState, left: &Path, right: &Path) -> PairView {
    open_pair(
        state,
        [left, right],
        LoadTextOptions::default(),
        PairOptions::default(),
        None,
    )
    .unwrap()
}

fn handles(pair: &PairView) -> ([u64; 2], [u64; 2]) {
    (
        [pair.left.meta.doc_id, pair.right.meta.doc_id],
        [pair.left.meta.version, pair.right.meta.version],
    )
}

fn edit(from: usize, to: usize, insert: &str) -> Utf8Edit {
    Utf8Edit {
        from,
        to,
        insert: insert.into(),
    }
}

#[test]
fn two_archived_inputs_detach_independently_when_saved_as_or_closed() {
    use ccmp_service::{InputAccess, register_files};
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let paths = dirs.each_ref().map(|d| d.path().join("file.txt"));
    for path in &paths {
        fs::write(path, b"archive entry\r\n").unwrap();
    }
    let state = AppState::new();
    let [left, right] = register_files(
        &state,
        paths.each_ref().map(|p| p.as_path()),
        LoadTextOptions {
            access: &dirs.map(|dir| InputAccess {
                lease: Some(Arc::new(dir)),
                ..Default::default()
            }),
            ..Default::default()
        },
        None,
    )
    .unwrap()
    .map(|v| v.meta);
    assert!(paths.iter().all(|p| p.is_file()));
    let output = tempfile::tempdir().unwrap();
    let copy = output.path().join("editable.txt");
    let saved = state.save(left.doc_id, Some(copy.clone()), false).unwrap();
    assert!(!saved.protected && !saved.readonly);
    assert!(!paths[0].exists() && paths[1].is_file());
    assert!(
        state
            .apply_utf8_edits(left.doc_id, saved.version, &[edit(0, 0, "new ")])
            .unwrap()
            .applied
    );
    state.save(left.doc_id, None, false).unwrap();
    assert_eq!(fs::read(&copy).unwrap(), b"new archive entry\r\n");
    assert!(state.save(right.doc_id, None, false).is_err());
    assert_eq!(fs::read(&paths[1]).unwrap(), b"archive entry\r\n");
    state.remove(right.doc_id);
    assert!(!paths[1].exists() && copy.is_file());
}

#[test]
fn sequential_utf8_edits_are_atomic_and_reuse_the_unmodified_side() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.txt");
    let right = dir.path().join("right.txt");
    let before = "中🧪\nold\n";
    fs::write(&left, before).unwrap();
    fs::write(&right, before).unwrap();
    let state = AppState::new();
    let (ids, mut versions) = handles(&open(&state, &left, &right));
    let initial = state.diff_inputs(ids, Some(versions)).unwrap();

    // The second edit splits the character after the first edit shifts it.
    assert!(
        state
            .apply_utf8_edits(ids[0], versions[0], &[edit(0, 0, "!"), edit(2, 3, "")])
            .is_err()
    );
    assert_eq!(state.text(ids[0]).unwrap(), before);
    assert!(!state.view(ids[0]).unwrap().meta.dirty);
    assert!(Arc::ptr_eq(
        &initial[0],
        &state.diff_inputs(ids, Some(versions)).unwrap()[0]
    ));

    let result = state
        .apply_utf8_edits(
            ids[0],
            versions[0],
            &[edit(3, 3, "字"), edit(6, 10, "😀"), edit(11, 14, "new")],
        )
        .unwrap();
    assert!(result.applied && result.dirty);
    assert_eq!(result.version, versions[0] + 1);
    assert_eq!(state.text(ids[0]).unwrap(), "中字😀\nnew\n");
    assert!(
        !state
            .apply_utf8_edits(ids[0], versions[0], &[edit(0, 3, "旧")])
            .unwrap()
            .applied
    );
    assert!(compare_pair(&state, ids, Some(versions), PairOptions::default()).is_err());

    versions[0] = result.version;
    let current = state.diff_inputs(ids, Some(versions)).unwrap();
    assert!(!Arc::ptr_eq(&initial[0], &current[0]));
    assert!(Arc::ptr_eq(&initial[1], &current[1]));
}

#[test]
fn native_and_web_edits_preserve_the_same_bom_and_mixed_endings() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("native.txt");
    let right = dir.path().join("web.txt");
    let before = "\u{feff}甲🧪\r\nB\rC\n";
    fs::write(&left, before).unwrap();
    fs::write(&right, before).unwrap();
    let state = AppState::new();
    let (ids, versions) = handles(&open(&state, &left, &right));

    state
        .apply_utf8_edits(ids[0], versions[0], &[edit(8, 9, "乙🌱")])
        .unwrap();
    state
        .with_doc(ids[1], |doc| {
            doc.apply_edits(
                versions[1],
                &[TextEdit {
                    from: 4,
                    to: 5,
                    insert: "乙🌱".into(),
                }],
            )
        })
        .unwrap();

    let result = compare_pair(
        &state,
        ids,
        None,
        PairOptions {
            compare_eol: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(result.chunks.is_empty());
    for id in ids {
        assert!(!state.save(id, None, false).unwrap().dirty);
    }
    for path in [left, right] {
        assert_eq!(
            fs::read(path).unwrap(),
            "\u{feff}甲🧪\r\n乙🌱\rC\n".as_bytes()
        );
    }
}

#[test]
fn explicit_decoding_and_strict_eol_share_the_existing_save_guards() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("legacy.txt");
    let right = dir.path().join("utf8.txt");
    let raw = [0xc4, 0xe3, 0xba, 0xc3, b'\r', b'\n']; // 你好 in GB2312
    fs::write(&left, raw).unwrap();
    fs::write(&right, "你好\n").unwrap();
    let state = AppState::new();
    let pair = open_pair(
        &state,
        [&left, &right],
        LoadTextOptions {
            encodings: &[Some("GB2312".into()), None],
            ..Default::default()
        },
        PairOptions::default(),
        None,
    )
    .unwrap();
    assert_eq!(pair.left.text, "你好\n");
    assert!(pair.chunks.is_empty());
    let (ids, versions) = handles(&pair);
    assert!(
        !compare_pair(
            &state,
            ids,
            Some(versions),
            PairOptions {
                compare_eol: true,
                ..Default::default()
            }
        )
        .unwrap()
        .chunks
        .is_empty()
    );

    state
        .apply_utf8_edits(ids[0], versions[0], &[edit(0, 3, "🧪")])
        .unwrap();
    assert!(matches!(
        state.save(ids[0], None, false),
        Err(SaveError::EncodingLoss { .. })
    ));
    assert_eq!(fs::read(&left).unwrap(), raw);
    let copy = dir.path().join("copy.txt");
    state.save(ids[0], Some(copy.clone()), true).unwrap();
    assert_eq!(fs::read(copy).unwrap(), "🧪好\r\n".as_bytes());
    assert_eq!(
        state.reload_as(ids[0], Some("UTF-8".into())).unwrap().text,
        "🧪好\n"
    );
}

#[test]
fn native_copy_uses_current_versions_and_respects_readonly_and_eof() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.txt");
    let right = dir.path().join("right.txt");
    for (direction, destination) in [
        (CopyDirection::RightToLeft, 0),
        (CopyDirection::LeftToRight, 1),
    ] {
        let original = ["header\nkeep", "header\nkeep\n新增🧪"];
        fs::write(&left, original[0]).unwrap();
        fs::write(&right, original[1]).unwrap();
        let state = AppState::new();
        let pair = open(&state, &left, &right);
        let (ids, versions) = handles(&pair);
        let id = ids[destination];
        state.set_readonly(id, true).unwrap();
        assert!(
            state
                .prepare_copy(ids, versions, &pair.chunks[0], direction)
                .is_err()
        );
        state.set_readonly(id, false).unwrap();

        let patch = state
            .prepare_copy(ids, versions, &pair.chunks[0], direction)
            .unwrap()
            .unwrap();
        state
            .apply_utf8_edits(id, versions[destination], &[patch])
            .unwrap();
        assert!(
            state
                .prepare_copy(ids, versions, &pair.chunks[0], direction)
                .is_err()
        );
        state.save(id, None, false).unwrap();
        for path in [&left, &right] {
            assert_eq!(fs::read_to_string(path).unwrap(), original[1 - destination]);
        }
    }
}

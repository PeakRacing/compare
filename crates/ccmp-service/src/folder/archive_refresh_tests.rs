use super::*;
use crate::{AppState, InputAccess, LoadTextOptions, register_files};

const LEFT_ZIP: &[u8] = include_bytes!("../../../../tests/fixtures/folder-archive/left.zip");
const RIGHT_ZIP: &[u8] = include_bytes!("../../../../tests/fixtures/folder-archive/right.zip");

fn row(summary: &FolderSummary, name: &str) -> u32 {
    summary
        .children
        .iter()
        .find(|node| node.name == name)
        .unwrap_or_else(|| panic!("missing root entry {name}"))
        .id
}

fn contains(summary: &FolderSummary, name: &str) -> bool {
    summary.children.iter().any(|node| node.name == name)
}

fn write_tar(path: &Path, bytes: &[u8]) {
    let mut archive = tar::Builder::new(fs::File::create(path).unwrap());
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    header.set_cksum();
    archive
        .append_data(&mut header, "modified.txt", bytes)
        .unwrap();
    drop(archive.into_inner().unwrap());
}

#[test]
fn archive_refresh_switches_zip_members_and_preserves_a_leased_child() {
    let temp = tempfile::tempdir().unwrap();
    let archive = temp.path().join("source.zip");
    let disk = temp.path().join("working-tree");
    fs::write(&archive, LEFT_ZIP).unwrap();
    fs::create_dir(&disk).unwrap();
    fs::write(disk.join("modified.txt"), b"disk\n").unwrap();

    let state = AppState::new();
    let store = &state.folders;
    let before = store
        .open(vec![archive.clone(), disk], ScanOptions::default())
        .unwrap();
    assert!(contains(&before, "only-left.txt"));
    assert!(!contains(&before, "only-right.txt"));
    let at = before.revision();
    let old_row = row(&before, "modified.txt");
    let mut comparisons = store
        .comparison_batch(at, Some(&[old_row]))
        .unwrap()
        .comparisons;
    let (_, paths) = comparisons.pop().unwrap();
    assert!(comparisons.is_empty());
    let paths: [PathBuf; 2] = paths.try_into().unwrap();
    let paths = paths.each_ref().map(PathBuf::as_path);
    let access = store.inputs_at(at, paths).unwrap();
    assert!(access.iter().all(InputAccess::is_protected));
    assert!(access[0].lease.is_some() && access[1].lease.is_none());

    fs::write(&archive, RIGHT_ZIP).unwrap();
    let after = store.refresh_sources(at, None).unwrap();
    let current = after.revision();
    assert_eq!(current.session_id, at.session_id);
    assert_eq!(current.scan_revision, at.scan_revision + 1);
    assert_eq!(after.roots, before.roots);
    assert!(after.readonly && after.problems.is_empty());
    assert!(contains(&after, "only-right.txt"));
    assert!(!contains(&after, "only-left.txt"));
    assert!(store.file_path(at, old_row, 0).is_err());
    assert!(store.comparison_batch(at, Some(&[old_row])).is_err());
    assert!(store.inputs_at(at, paths).is_err());
    assert!(store.inputs_at(current, paths).is_err());
    let current_row = row(&after, "modified.txt");
    let current_path = store.file_path(current, current_row, 0).unwrap();
    assert_ne!(current_path, paths[0]);
    assert_eq!(fs::read(&current_path).unwrap(), b"beta\n");
    assert!(store.preview(current, current_row, 0, Some(1)).is_err());

    // Requests accepted before the refresh can still finish opening their files.
    let [child, working] = register_files(
        &state,
        paths,
        LoadTextOptions {
            access: &access,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    drop(access);
    assert!(child.meta.readonly && child.meta.protected);
    assert!(working.meta.readonly && working.meta.protected);
    assert_eq!(child.text, "alpha\n");
    assert_eq!(state.reload(child.meta.doc_id).unwrap().text, "alpha\n");
    assert_eq!(fs::read(paths[0]).unwrap(), b"alpha\n");
    state.remove(child.meta.doc_id);
    assert!(!paths[0].exists());
    assert!(current_path.is_file());
    state.remove(working.meta.doc_id);
    drop(store.detach(current.session_id).unwrap());
    assert!(!current_path.exists());
}

#[test]
fn archive_refresh_reopens_mixed_sources_but_option_rescans_keep_the_extractions() {
    let temp = tempfile::tempdir().unwrap();
    let roots = ["left.zip", "middle", "right.tar"].map(|name| temp.path().join(name));
    fs::write(&roots[0], LEFT_ZIP).unwrap();
    fs::create_dir(&roots[1]).unwrap();
    fs::write(roots[1].join("modified.txt"), b"disk\n").unwrap();
    write_tar(&roots[2], b"old TAR\n");

    let store = FolderStore::default();
    let before = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
    let paths = |summary: &FolderSummary| {
        let row = row(summary, "modified.txt");
        [0, 1, 2].map(|side| store.file_path(summary.revision(), row, side).unwrap())
    };
    let initial_paths = paths(&before);
    fs::write(&roots[0], RIGHT_ZIP).unwrap();
    write_tar(&roots[2], b"new TAR\n");

    let filtered = store
        .refresh(
            before.revision(),
            Some(ScanOptions {
                excludes: vec!["same.txt".into()],
                ..Default::default()
            }),
        )
        .unwrap();
    assert_eq!(paths(&filtered), initial_paths);
    assert!(contains(&filtered, "only-left.txt"));
    assert!(!contains(&filtered, "same.txt"));
    assert_eq!(fs::read(&initial_paths[0]).unwrap(), b"alpha\n");
    assert_eq!(fs::read(&initial_paths[2]).unwrap(), b"old TAR\n");

    let after = store.refresh_sources(filtered.revision(), None).unwrap();
    let refreshed = paths(&after);
    assert_eq!(after.roots, before.roots);
    assert_eq!(after.scan_revision, filtered.scan_revision + 1);
    assert!(!contains(&after, "same.txt"));
    assert!(!contains(&after, "only-left.txt"));
    assert!(contains(&after, "only-right.txt"));
    assert_eq!(refreshed[1], initial_paths[1]);
    assert_eq!(fs::read(&refreshed[0]).unwrap(), b"beta\n");
    assert_eq!(fs::read(&refreshed[1]).unwrap(), b"disk\n");
    assert_eq!(fs::read(&refreshed[2]).unwrap(), b"new TAR\n");
    assert!(!initial_paths[0].exists() && !initial_paths[2].exists());
}

#[test]
fn archive_refresh_failure_or_cancellation_keeps_the_previous_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let roots = ["left.zip", "right.zip"].map(|name| temp.path().join(name));
    for source in &roots {
        fs::write(source, LEFT_ZIP).unwrap();
    }
    let store = FolderStore::default();
    let before = store.open(roots.to_vec(), ScanOptions::default()).unwrap();
    let at = before.revision();
    let old_row = row(&before, "modified.txt");
    let old_paths = [0, 1].map(|side| store.file_path(at, old_row, side).unwrap());
    let options = ScanOptions {
        excludes: vec!["modified.txt".into()],
        ..Default::default()
    };
    let unchanged = || {
        let ids = store
            .children(at, before.root, 0)
            .unwrap()
            .rows
            .into_iter()
            .map(|node| node.id)
            .collect::<Vec<_>>();
        assert!(ids.contains(&old_row));
        for (side, path) in old_paths.iter().enumerate() {
            assert_eq!(&store.file_path(at, old_row, side).unwrap(), path);
            assert_eq!(fs::read(path).unwrap(), b"alpha\n");
        }
    };

    fs::write(&roots[0], RIGHT_ZIP).unwrap();
    fs::write(&roots[1], b"broken ZIP").unwrap();
    assert!(store.refresh_sources(at, Some(options.clone())).is_err());
    unchanged();
    fs::remove_file(&roots[1]).unwrap();
    assert!(store.refresh_sources(at, Some(options.clone())).is_err());
    unchanged();
    fs::write(&roots[1], LEFT_ZIP).unwrap();

    let cancel = AtomicBool::new(true);
    assert_eq!(
        store
            .refresh_sources_cancellable(at, Some(options), &cancel)
            .unwrap_err(),
        ccmp_fs::FsError::Cancelled.to_string()
    );
    unchanged();

    let after = store.refresh_sources(at, None).unwrap();
    assert_eq!(after.scan_revision, at.scan_revision + 1);
    let current_row = row(&after, "modified.txt");
    let current = store.file_path(after.revision(), current_row, 0).unwrap();
    assert_eq!(fs::read(current).unwrap(), b"beta\n");
    assert!(old_paths.iter().all(|path| !path.exists()));
}

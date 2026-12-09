use std::{fs, path::Path};

use ccmp_fs::EntryIdentity;

use super::{AppState, DocumentVersion};
use crate::{LoadTextOptions, register_files};

const CONTENTS: &[u8] = b"same bytes\r\n";
const EXTERNAL_EDIT: &[u8] = b"external edit\r\n";

fn open(state: &AppState, path: &Path) -> DocumentVersion {
    let [view] = register_files(state, [path], LoadTextOptions::default(), None).unwrap();
    DocumentVersion::from(&view.meta)
}

#[test]
fn trash_refuses_a_distinct_same_byte_file_at_the_selected_path() {
    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("selected.txt");
    let original = temp.path().join("original.txt");
    fs::write(&selected, CONTENTS).unwrap();
    let state = AppState::new();
    let version = open(&state, &selected);
    let ticket = state.preview_trash(version, &selected).unwrap();

    let identity = EntryIdentity::at(&selected).unwrap();
    fs::rename(&selected, &original).unwrap();
    fs::write(&selected, CONTENTS).unwrap();
    assert_eq!(EntryIdentity::at(&original).unwrap(), identity);
    assert_ne!(EntryIdentity::at(&selected).unwrap(), identity);

    let error = state.trash_version(version, &selected, ticket).unwrap_err();
    assert!(error.contains("file entry changed on disk"), "{error}");
    let meta = state.view(version.id).unwrap().meta;
    assert_eq!(DocumentVersion::from(&meta), version);
    assert!(meta.has_backing_file && !meta.readonly);
    assert_eq!(fs::read(&original).unwrap(), CONTENTS);
    assert_eq!(fs::read(&selected).unwrap(), CONTENTS);
}

#[cfg(unix)]
#[test]
fn trash_refuses_a_same_byte_target_replacement_behind_the_selected_link() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("selected.txt");
    let target = temp.path().join("target.txt");
    let original = temp.path().join("original.txt");
    fs::write(&target, CONTENTS).unwrap();
    symlink(&target, &selected).unwrap();
    let state = AppState::new();
    let version = open(&state, &selected);
    let ticket = state.preview_trash(version, &selected).unwrap();

    let link_identity = EntryIdentity::at(&selected).unwrap();
    let target_identity = EntryIdentity::at(&target).unwrap();
    fs::rename(&target, &original).unwrap();
    fs::write(&target, CONTENTS).unwrap();
    assert_eq!(EntryIdentity::at(&selected).unwrap(), link_identity);
    assert_ne!(EntryIdentity::at(&target).unwrap(), target_identity);

    let error = state.trash_version(version, &selected, ticket).unwrap_err();
    assert!(error.contains("file entry changed on disk"), "{error}");
    assert_eq!(fs::read_link(&selected).unwrap(), target);
    assert_eq!(fs::read(&target).unwrap(), CONTENTS);
    assert_eq!(fs::read(&original).unwrap(), CONTENTS);
}

#[cfg(unix)]
#[test]
fn trash_refuses_a_replacement_link_pointing_to_the_original_target() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("selected.txt");
    let original = temp.path().join("original.txt");
    let target = temp.path().join("target.txt");
    fs::write(&target, CONTENTS).unwrap();
    symlink(&target, &selected).unwrap();
    let state = AppState::new();
    let version = open(&state, &selected);
    let ticket = state.preview_trash(version, &selected).unwrap();

    let identity = EntryIdentity::at(&selected).unwrap();
    fs::rename(&selected, &original).unwrap();
    symlink(&target, &selected).unwrap();
    assert_ne!(EntryIdentity::at(&selected).unwrap(), identity);

    let error = state.trash_version(version, &selected, ticket).unwrap_err();
    assert!(error.contains("file entry changed on disk"), "{error}");
    assert_eq!(fs::read_link(&original).unwrap(), target);
    assert_eq!(fs::read_link(&selected).unwrap(), target);
    assert_eq!(fs::read(&target).unwrap(), CONTENTS);
}

#[test]
fn stale_or_mismatched_trash_tickets_do_not_consume_the_current_ticket() {
    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("selected.txt");
    let other = temp.path().join("other.txt");
    fs::write(&selected, CONTENTS).unwrap();
    fs::write(&other, CONTENTS).unwrap();
    let state = AppState::new();
    let version = open(&state, &selected);
    let stale = state.preview_trash(version, &selected).unwrap();
    let current = state.preview_trash(version, &selected).unwrap();
    assert_ne!(stale, current);

    // Force a later disk check to fail without reaching the platform trash.
    fs::write(&selected, EXTERNAL_EDIT).unwrap();
    let error = state.trash_version(version, &selected, stale).unwrap_err();
    assert!(error.contains("confirm"), "{error}");
    let wrong_version = DocumentVersion {
        version: version.version + 1,
        ..version
    };
    let error = state
        .trash_version(wrong_version, &selected, current)
        .unwrap_err();
    assert!(error.contains("confirm"), "{error}");
    let error = state.trash_version(version, &other, current).unwrap_err();
    assert!(error.contains("confirm"), "{error}");

    let error = state
        .trash_version(version, &selected, current)
        .unwrap_err();
    assert!(error.contains("file changed on disk"), "{error}");
    let error = state
        .trash_version(version, &selected, current)
        .unwrap_err();
    assert!(error.contains("confirm"), "{error}");
    assert_eq!(fs::read(&selected).unwrap(), EXTERNAL_EDIT);
    assert_eq!(fs::read(&other).unwrap(), CONTENTS);
}

#[test]
fn same_content_atomic_save_invalidates_a_trash_ticket_without_changing_document_version() {
    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("selected.txt");
    fs::write(&selected, CONTENTS).unwrap();
    let state = AppState::new();
    let version = open(&state, &selected);
    let ticket = state.preview_trash(version, &selected).unwrap();
    let before = EntryIdentity::at(&selected).unwrap();

    let saved = state.save(version.id, None, false).unwrap();
    assert_eq!(DocumentVersion::from(&saved), version);
    let saved_identity = EntryIdentity::at(&selected).unwrap();
    assert_ne!(saved_identity, before);
    let error = state.trash_version(version, &selected, ticket).unwrap_err();
    assert!(error.contains("file entry changed on disk"), "{error}");
    assert_eq!(fs::read(&selected).unwrap(), CONTENTS);

    let fresh = state.preview_trash(version, &selected).unwrap();
    fs::write(&selected, EXTERNAL_EDIT).unwrap();
    assert_eq!(EntryIdentity::at(&selected).unwrap(), saved_identity);
    let error = state.trash_version(version, &selected, fresh).unwrap_err();
    assert!(error.contains("file changed on disk"), "{error}");
    assert_eq!(fs::read(&selected).unwrap(), EXTERNAL_EDIT);
}

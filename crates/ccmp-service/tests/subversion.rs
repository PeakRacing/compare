use std::{fs, path::Path, process::Command};

use ccmp_service::{
    AppState,
    repository::{self, EntryState, RepositoryDocs, RepositoryFile, VcAction, VcCommand},
};

fn run(program: &str, cwd: &Path, args: &[&str]) -> Vec<u8> {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let result = command.current_dir(cwd).args(args).output().unwrap();
    assert!(
        result.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

fn svn(cwd: &Path, args: &[&str]) -> Vec<u8> {
    let mut command = vec!["--non-interactive", "--no-auth-cache"];
    command.extend_from_slice(args);
    run("svn", cwd, &command)
}

#[test]
#[ignore = "requires the real svn and svnadmin executables"]
fn subversion_lists_opens_and_resolves_local_working_copy_changes() {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = scratch.path();
    let origin = fixture.join("origin");
    run("svnadmin", fixture, &["create", origin.to_str().unwrap()]);
    let uri = url::Url::from_directory_path(&origin).unwrap();
    svn(fixture, &["checkout", uri.as_str(), "working"]);

    let working = fixture.join("working");
    let property = "property & @.txt";
    let unicode = "模块/属性 🧪 & @.txt";
    fs::create_dir(working.join("模块")).unwrap();
    for name in [
        property,
        unicode,
        "replace.txt",
        "missing.txt",
        "scheduled.txt",
        "obstructed.txt",
        "prop-conflict.txt",
        "text-conflict.txt",
    ] {
        fs::write(working.join(name), format!("base {name}\n")).unwrap();
    }
    svn(&working, &["add", "--force", "."]);
    svn(
        &working,
        &["propset", "ccmp:color", "blue", "prop-conflict.txt"],
    );
    repository::commit(&working, "fixture BASE").unwrap();
    svn(fixture, &["checkout", uri.as_str(), "incoming"]);
    let incoming = fixture.join("incoming");

    svn(
        &working,
        &["propset", "ccmp:color", "green", "prop-conflict.txt"],
    );
    svn(
        &incoming,
        &["propset", "ccmp:color", "red", "prop-conflict.txt"],
    );
    fs::write(working.join("text-conflict.txt"), b"local edit\n").unwrap();
    fs::write(incoming.join("text-conflict.txt"), b"incoming edit\n").unwrap();
    repository::commit(&incoming, "change two tracked files").unwrap();
    assert!(
        repository::command(&working, VcCommand::Update)
            .unwrap()
            .success
    );

    let property_target = format!("./{property}@");
    svn(
        &working,
        &["propset", "ccmp:color", "green", &property_target],
    );
    svn(&working, &["changelist", "review", &property_target]);
    svn(&working, &["delete", "replace.txt", "scheduled.txt"]);
    fs::write(working.join("replace.txt"), b"replacement\n").unwrap();
    svn(&working, &["add", "replace.txt"]);
    fs::write(working.join(unicode), b"unicode edit\n").unwrap();
    fs::remove_file(working.join("missing.txt")).unwrap();
    fs::remove_file(working.join("obstructed.txt")).unwrap();
    fs::create_dir(working.join("obstructed.txt")).unwrap();

    let snapshot = repository::status_at(&working).unwrap();
    let row = |path| {
        snapshot
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .unwrap()
    };
    let app = AppState::new();
    for (name, expected, base, current) in [
        (
            property,
            EntryState::Modified,
            format!("base {property}\n"),
            None,
        ),
        (
            unicode,
            EntryState::Modified,
            format!("base {unicode}\n"),
            Some("unicode edit\n"),
        ),
        (
            "replace.txt",
            EntryState::Modified,
            "base replace.txt\n".into(),
            Some("replacement\n"),
        ),
        (
            "missing.txt",
            EntryState::Missing,
            "base missing.txt\n".into(),
            Some(""),
        ),
        (
            "scheduled.txt",
            EntryState::Removed,
            "base scheduled.txt\n".into(),
            Some(""),
        ),
        (
            "prop-conflict.txt",
            EntryState::Conflict,
            "base prop-conflict.txt\n".into(),
            None,
        ),
    ] {
        assert_eq!(row(name).state, expected, "{name}");
        let RepositoryDocs::Pair([previous, working_doc]) = repository::register_comparison(
            &app,
            RepositoryFile {
                root: &working,
                path: name,
                previous: None,
                conflicted: expected == EntryState::Conflict,
                untracked: false,
            },
        )
        .unwrap_or_else(|error| panic!("{name}: {error}")) else {
            panic!("{name} should open a BASE/working-copy pair");
        };
        assert_eq!(previous.text, base, "{name}");
        assert!(previous.meta.readonly);
        assert_eq!(working_doc.text, current.unwrap_or(&base), "{name}");
    }
    assert_eq!(row("obstructed.txt").state, EntryState::Error);
    assert_eq!(row("text-conflict.txt").state, EntryState::Conflict);

    fs::write(working.join("text-conflict.txt"), b"chosen working copy\n").unwrap();
    for name in ["text-conflict.txt", "prop-conflict.txt"] {
        repository::action(&working, VcAction::Resolve, &[name.into()]).unwrap();
    }
    assert_eq!(
        fs::read(working.join("text-conflict.txt")).unwrap(),
        b"chosen working copy\n"
    );
    assert_eq!(
        String::from_utf8(svn(
            &working,
            &["propget", "ccmp:color", "prop-conflict.txt"]
        ))
        .unwrap()
        .trim(),
        "green"
    );
    let refreshed = repository::status_at(&working).unwrap();
    assert!(
        !refreshed
            .entries
            .iter()
            .any(|entry| entry.state == EntryState::Conflict)
    );

    let draft = "-draft & @.txt";
    fs::write(working.join(draft), b"new file\n").unwrap();
    repository::action(&working, VcAction::Add, &[draft.into()]).unwrap();
    assert!(
        repository::status_at(&working)
            .unwrap()
            .entries
            .iter()
            .any(|entry| { entry.path == draft && entry.state == EntryState::New })
    );
    repository::action(&working, VcAction::Discard, &[property.into()]).unwrap();
    assert!(
        !repository::status_at(&working)
            .unwrap()
            .entries
            .iter()
            .any(|entry| { entry.path == property })
    );
}

#[test]
#[ignore = "requires the real svn and svnadmin executables"]
fn subversion_preserves_the_replaced_paths_base_in_a_mixed_working_copy() {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = scratch.path();
    let origin = fixture.join("origin");
    run("svnadmin", fixture, &["create", origin.to_str().unwrap()]);
    let uri = url::Url::from_directory_path(&origin).unwrap();
    svn(fixture, &["checkout", uri.as_str(), "history"]);
    let history = fixture.join("history");

    let mixed = "copy & @.txt";
    let replacement = b"copy source at r3\n";
    let originals: [(&str, &[u8]); 6] = [
        (mixed, b"\xef\xbb\xbfbase\r\nold\rbody\nno final EOL"),
        ("empty@19", b""),
        ("legacy.txt", b"\xd6\xd0\xce\xc4\r\n\xc4\xe3\xba\xc3"),
        ("utf16.txt", b"\xff\xfeA\0\r\0\n\0B\0"),
        ("binary.dat", b"\0x\r\ny\0\r"),
        ("plain.txt", b"-Index: line in the file\n"),
    ];
    for (path, bytes) in originals {
        fs::write(history.join(path), bytes).unwrap();
    }
    fs::write(history.join("source.txt"), b"source at r1\n").unwrap();
    svn(&history, &["add", "--force", "."]);
    repository::commit(&history, "old destinations at r1").unwrap();
    fs::write(history.join(mixed), b"different destination at r2\n").unwrap();
    repository::commit(&history, "change the destination at r2").unwrap();
    fs::write(history.join("source.txt"), replacement).unwrap();
    repository::commit(&history, "change the copy source at r3").unwrap();

    svn(fixture, &["checkout", "-r", "2", uri.as_str(), "working"]);
    let working = fixture.join("working");
    svn(&working, &["update", "-r", "1", &format!("./{mixed}@")]);
    svn(&working, &["update", "-r", "3", "source.txt"]);
    for (path, _) in originals {
        let target = format!("./{path}@");
        svn(&working, &["delete", "--", &target]);
        if path == "plain.txt" {
            fs::write(working.join(path), replacement).unwrap();
            svn(&working, &["add", "--", &target]);
        } else {
            svn(&working, &["copy", "--", "source.txt", &target]);
        }
    }

    let status = repository::status_at(&working).unwrap();
    fs::rename(&origin, fixture.join("origin-offline")).unwrap();
    for (path, bytes) in originals {
        assert!(
            status
                .entries
                .iter()
                .any(|entry| { entry.path == path && entry.state == EntryState::Modified })
        );
        assert_eq!(
            ccmp_vc::show_head(&working, path).unwrap().0,
            bytes,
            "{path}"
        );
        assert_eq!(fs::read(working.join(path)).unwrap(), replacement, "{path}");
    }

    let app = AppState::new();
    let RepositoryDocs::Pair([base, working_doc]) = repository::register_comparison(
        &app,
        RepositoryFile {
            root: &working,
            path: mixed,
            previous: None,
            conflicted: false,
            untracked: false,
        },
    )
    .unwrap() else {
        panic!("a replacement should open a BASE/working-copy pair");
    };
    assert_eq!(base.text, "base\nold\nbody\nno final EOL");
    assert!(base.meta.readonly);
    assert_eq!(working_doc.text.as_bytes(), replacement);
}

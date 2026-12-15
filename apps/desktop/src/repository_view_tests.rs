use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use gpui_kit::{
    AnyWindowHandle, AppContext, Context, Entity, TestAppContext, Window, WindowOptions, px, size,
};

use super::{
    CommandLog, EntryState, Job, OUTPUT_PAGE_BYTES, RepositoryView, VcAction, VcCommand, repository,
};

struct Harness {
    window: AnyWindowHandle,
    view: Entity<RepositoryView>,
}

#[test]
fn file_actions_distinguish_conflicts_additions_and_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    init_git_with_file(dir.path(), "tracked.txt");
    let mut status = repository::status(dir.path()).unwrap();
    for (vcs, state, expected) in [
        ("git", EntryState::Conflict, vec![VcAction::Add]),
        ("svn", EntryState::Conflict, vec![VcAction::Resolve]),
        ("cvs", EntryState::Conflict, vec![]),
        ("git", EntryState::New, vec![VcAction::Add]),
        ("git", EntryState::Unversioned, vec![VcAction::Add]),
        ("git", EntryState::Missing, vec![VcAction::Remove]),
    ] {
        status.vcs = vcs.to_owned();
        let entry = repository::VcEntry {
            path: "tracked.txt".into(),
            old_path: None,
            staged: state == EntryState::Conflict,
            state,
        };
        let actions: Vec<_> = super::file_actions(&entry, &status)
            .map(|(action, _)| action)
            .collect();
        assert_eq!(actions, expected, "{vcs} {state:?}");
    }
}

impl Harness {
    fn open(cx: &mut TestAppContext, root: &Path) -> Self {
        let status = repository::status(root).unwrap();
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                window.resize(size(px(960.), px(600.)));
                cx.new(|cx| RepositoryView::new(status, window, cx))
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        let h = Self { window, view };
        h.finish(cx);
        h
    }

    fn update<T>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut RepositoryView, &mut Window, &mut Context<RepositoryView>) -> T,
    ) -> T {
        cx.update_window(self.window, |_, window, cx| {
            self.view.update(cx, |view, cx| f(view, window, cx))
        })
        .unwrap()
    }

    fn finish(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
        self.update(cx, |view, _, _| assert!(!view.busy));
    }

    fn run(&self, cx: &mut TestAppContext, job: Job) {
        self.update(cx, |view, window, cx| {
            view.run(job, window, cx);
            assert!(view.busy);
        });
        self.finish(cx);
    }

    fn pause_refresh(&self, cx: &mut TestAppContext) -> async_channel::Sender<()> {
        let (resume, gate) = async_channel::bounded(1);
        self.update(cx, |view, _, _| {
            assert!(view.refresh_gate.replace(gate).is_none());
        });
        resume
    }

    fn set_draft(&self, cx: &mut TestAppContext, draft: &str) {
        self.update(cx, |view, window, cx| {
            view.message
                .update(cx, |state, cx| state.set_value(draft, window, cx));
        });
    }
}

fn run(program: &str, cwd: &Path, args: &[&str]) -> String {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    let output = command.current_dir(cwd).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{program} {args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .replace("\r\n", "\n")
}

fn git(cwd: &Path, args: &[&str]) -> String {
    run("git", cwd, args)
}
fn hg(cwd: &Path, args: &[&str]) -> String {
    run("hg", cwd, args)
}

fn init_git_with_file(root: &Path, path: &str) {
    git(root, &["init", "-q"]);
    git(root, &["config", "--local", "core.autocrlf", "false"]);
    fs::write(root.join(path), "original\n").unwrap();
    git(root, &["--literal-pathspecs", "add", "--", path]);
    git(
        root,
        &[
            "-c",
            "user.name=CCMP",
            "-c",
            "user.email=ccmp@example.test",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=.git/unused",
            "commit",
            "-qm",
            "initial",
        ],
    );
}

#[gpui_test_core::test]
fn row_comparison_skips_unsupported_entries_in_the_tab_order(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc, sync::Arc};

    use super::VcEntry;
    use crate::workbench::OpenTabs;

    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let h = Harness::open(cx, dir.path());
    let opened = Rc::new(Cell::new(0));
    let observed = opened.clone();
    let _watch = h.update(cx, |view, window, cx| {
        Arc::make_mut(&mut view.status).entries = [
            (".", EntryState::Modified),
            ("blocked.txt", EntryState::Error),
            ("deleted.txt", EntryState::Missing),
        ]
        .into_iter()
        .map(|(path, state)| VcEntry {
            path: path.into(),
            old_path: None,
            state,
            staged: false,
        })
        .collect();
        view.compare_focus = Some(std::array::from_fn(|_| cx.focus_handle()));
        view.rebuild_visible();
        view.list_focus.focus(window, cx);
        cx.notify();
        cx.subscribe_self(move |_, event: &OpenTabs, _| {
            observed.set(observed.get() + event.0.len());
        })
    });
    h.finish(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.list_focus.is_focused(window));
        let [root, error, deleted] = view.compare_focus.as_ref().unwrap();
        for _ in 0..16 {
            window.focus_next(cx);
            assert!(!root.is_focused(window) && !error.is_focused(window));
            if deleted.is_focused(window) {
                return;
            }
        }
        panic!("the deleted file's Compare button must be in the tab order");
    });
    h.finish(cx);
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(
        opened.get(),
        1,
        "Tab should reach the deleted file's Compare button"
    );
    cx.simulate_keystrokes(h.window, "space");
    assert_eq!(opened.get(), 2, "Space should also activate Compare");
}

#[gpui_test_core::test]
fn list_navigation_moves_through_visible_paths_and_leaves_commit_input_alone(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    for i in 0..96 {
        fs::write(root.join(format!("file{i:02}.txt")), "untracked").unwrap();
    }
    fs::write(root.join("file20-tracked.txt"), "original").unwrap();
    git(root, &["add", "--", "file20-tracked.txt"]);
    git(
        root,
        &[
            "-c",
            "user.name=CCMP",
            "-c",
            "user.email=ccmp@example.test",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=.git/unused",
            "commit",
            "-qm",
            "initial",
        ],
    );
    fs::write(root.join("file20-tracked.txt"), "modified").unwrap();
    let h = Harness::open(cx, root);
    h.update(cx, |view, window, cx| {
        view.list_focus.focus(window, cx);
        view.filters[0] = false;
        view.rebuild_visible();
        cx.notify();
    });
    cx.simulate_keystrokes(h.window, "end");
    h.finish(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.status.entries[view.selected.unwrap()].path,
            "file95.txt"
        );
        assert!(view.scroll.0.borrow().base_handle.offset().y < px(0.));
    });
    cx.simulate_keystrokes(h.window, "home pagedown");
    h.finish(cx);
    let page = h.update(cx, |view, _, _| {
        view.visible.binary_search(&view.selected.unwrap()).unwrap()
    });
    assert!((2..96).contains(&page));
    cx.simulate_keystrokes(h.window, "pageup up down");
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.status.entries[view.selected.unwrap()].path,
            "file01.txt"
        );
        view.busy = true;
    });
    cx.simulate_keystrokes(h.window, "end");
    h.update(cx, |view, window, cx| {
        assert_eq!(
            view.status.entries[view.selected.unwrap()].path,
            "file01.txt"
        );
        view.busy = false;
        view.message.update(cx, |input, cx| input.focus(window, cx));
    });
    cx.simulate_keystrokes(h.window, "end enter");
    h.update(cx, |view, window, cx| {
        assert_eq!(
            view.status.entries[view.selected.unwrap()].path,
            "file01.txt"
        );
        assert!(view.message.read(cx).value().contains('\n'));
        view.list_focus.focus(window, cx);
        view.filters = [true, false, false];
        view.rebuild_visible();
        assert!(view.selected_row().is_none());
        cx.notify();
    });
    cx.simulate_keystrokes(h.window, "down");
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.status.entries[view.selected.unwrap()].path,
            "file20-tracked.txt"
        );
    });
}

#[gpui_test_core::test]
fn filters_restore_the_same_path_and_block_hidden_row_actions(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};

    use crate::workbench::OpenTabs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tracked = "tracked.txt";
    init_git_with_file(root, tracked);
    fs::write(root.join(tracked), "local edit\n").unwrap();
    let target = "z-选中文件.txt";
    fs::write(root.join(target), "draft\n").unwrap();
    let h = Harness::open(cx, root);
    let opened = Rc::new(Cell::new(0));
    let observed = opened.clone();
    let _watch = h.update(cx, |view, window, cx| {
        view.list_focus.focus(window, cx);
        cx.subscribe_self(move |_, event: &OpenTabs, _| {
            observed.set(observed.get() + event.0.len());
        })
    });
    cx.simulate_keystrokes(h.window, "end");
    let index = h.update(cx, |view, window, cx| {
        let index = view.selected.unwrap();
        assert_eq!(view.status.entries[index].path, target);
        view.filters[1] = false;
        view.rebuild_visible();
        view.compare(view.revision, index, cx);
        view.file_action(view.revision, index, VcAction::Add, window, cx);
        assert!(!view.busy, "a hidden row must reject an old Stage callback");
        cx.notify();
        index
    });
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(opened.get(), 0);
    assert!(git(root, &["diff", "--cached", "--name-only"]).is_empty());

    fs::write(root.join("a.txt"), "a separate untracked file\n").unwrap();
    h.run(cx, Job::Refresh);
    h.update(cx, |view, _, cx| {
        let selected = view.selected.unwrap();
        assert_ne!(selected, index);
        assert_eq!(view.status.entries[selected].path, target);
        view.filters[1] = true;
        view.rebuild_visible();
        cx.notify();
    });
    h.finish(cx);
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(opened.get(), 1);

    let modified = h.update(cx, |view, _, _| {
        view.status
            .entries
            .iter()
            .position(|entry| entry.path == tracked)
            .unwrap()
    });
    h.update(cx, |view, window, cx| {
        view.file_action(view.revision, modified, VcAction::Discard, window, cx);
        view.filters[0] = false;
        view.rebuild_visible();
    });
    h.finish(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.confirmation.is_none());
        view.filters[0] = true;
        view.rebuild_visible();
        view.file_action(view.revision, modified, VcAction::Discard, window, cx);
    });
    h.finish(cx);
    h.update(cx, |view, window, cx| {
        let confirmation = view.confirmation.as_ref().unwrap().id;
        view.filters[0] = false;
        view.rebuild_visible();
        assert!(view.confirmation.is_none());
        view.confirm(confirmation, window, cx);
        assert!(!view.busy);
    });
    assert_eq!(
        fs::read_to_string(root.join(tracked)).unwrap(),
        "local edit\n"
    );
}

#[gpui_test_core::test]
fn git_confirmation_refuses_a_revised_index_for_the_same_working_file(cx: &mut TestAppContext) {
    let target = "[work]-工作.txt";
    let local = "local draft🧪\n";
    let staged = "another staged version\n";
    for action in [VcAction::Discard, VcAction::Remove] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_git_with_file(root, target);
        let path = root.join(target);
        fs::write(&path, local).unwrap();
        fs::write(root.join("other.txt"), staged).unwrap();
        let object = git(root, &["hash-object", "-w", "other.txt"]);
        let indexed = format!(":{target}");
        let h = Harness::open(cx, root);
        let preview = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                let index = view
                    .status
                    .entries
                    .iter()
                    .position(|entry| entry.path == target)
                    .unwrap();
                view.file_action(view.revision, index, action, window, cx);
            });
            h.finish(cx);
            h.update(cx, |view, _, _| view.confirmation.as_ref().unwrap().id)
        };
        let confirm = |cx: &mut TestAppContext, id| {
            h.update(cx, |view, window, cx| view.confirm(id, window, cx));
            h.finish(cx);
        };
        let first = preview(cx);
        git(
            root,
            &[
                "update-index",
                "--cacheinfo",
                &format!("100644,{},{}", object.trim(), target),
            ],
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), local);
        confirm(cx, first);
        assert_eq!(fs::read_to_string(&path).unwrap(), local);
        assert_eq!(git(root, &["show", &indexed]), staged);
        h.update(cx, |view, _, _| assert!(view.notice.as_ref().unwrap().0));

        let fresh = preview(cx);
        git(root, &["add", "--", "other.txt"]);
        confirm(cx, fresh);
        h.update(cx, |view, _, _| assert!(!view.notice.as_ref().unwrap().0));
        if action == VcAction::Discard {
            assert_eq!(fs::read_to_string(&path).unwrap(), staged);
        } else {
            assert!(!path.exists());
        }
    }
}

#[gpui_test_core::test]
fn leaving_repository_dismisses_previews_and_does_not_interrupt_confirmed_writes(
    cx: &mut TestAppContext,
) {
    let target = "工作 🧪.txt";
    let draft = "retain until confirmed\n";
    for action in [VcAction::Discard, VcAction::Remove] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_git_with_file(root, target);
        let path = root.join(target);
        let original = fs::read(&path).unwrap();
        fs::write(&path, draft).unwrap();
        let h = Harness::open(cx, root);
        let start_preview =
            |view: &mut RepositoryView, window: &mut Window, cx: &mut Context<RepositoryView>| {
                let index = view
                    .status
                    .entries
                    .iter()
                    .position(|entry| entry.path == target)
                    .unwrap();
                view.file_action(view.revision, index, action, window, cx);
                assert!(view.busy);
            };

        h.update(cx, |view, window, cx| {
            start_preview(view, window, cx);
            view.deactivate(cx);
        });
        h.finish(cx);
        h.update(cx, |view, _, _| assert!(view.confirmation.is_none()));
        assert_eq!(fs::read_to_string(&path).unwrap(), draft);

        h.update(cx, start_preview);
        h.finish(cx);
        let dismissed = h.update(cx, |view, window, cx| {
            let id = view.confirmation.as_ref().unwrap().id;
            view.deactivate(cx);
            view.confirm(id, window, cx);
            assert!(view.confirmation.is_none() && !view.busy);
            id
        });
        assert_eq!(fs::read_to_string(&path).unwrap(), draft);

        h.update(cx, start_preview);
        h.finish(cx);
        h.update(cx, |view, window, cx| {
            let current = view.confirmation.as_ref().unwrap().id;
            assert_ne!(current, dismissed);
            view.confirm(dismissed, window, cx);
            assert_eq!(view.confirmation.as_ref().unwrap().id, current);
            view.confirm(current, window, cx);
            assert!(view.busy);
            view.deactivate(cx);
        });
        h.finish(cx);
        h.update(cx, |view, _, _| {
            assert!(view.confirmation.is_none());
            assert!(matches!(view.notice, Some((false, _))));
        });
        if action == VcAction::Discard {
            assert_eq!(fs::read(&path).unwrap(), original);
        } else {
            assert!(!path.exists());
        }
    }
}

#[gpui_test_core::test]
fn row_actions_require_the_current_snapshot_and_confirm_the_selected_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hooks = root.join("no-hooks");
    fs::create_dir(&hooks).unwrap();
    git(root, &["init", "-q"]);
    for (key, value) in [
        ("user.name", "CCMP Test"),
        ("user.email", "ccmp@example.test"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.hooksPath", hooks.to_str().unwrap()),
    ] {
        git(root, &["config", "--local", key, value]);
    }
    for file in ["a.txt", "b.txt"] {
        fs::write(root.join(file), "original\n").unwrap();
    }
    git(root, &["add", "--", "a.txt", "b.txt"]);
    git(root, &["commit", "-qm", "initial"]);
    fs::write(root.join("b.txt"), "draft B\n").unwrap();
    let h = Harness::open(cx, root);
    let (old_revision, old_index) = h.update(cx, |view, _, _| {
        let index = view
            .status
            .entries
            .iter()
            .position(|entry| entry.path == "b.txt")
            .unwrap();
        (view.revision, index)
    });
    fs::write(root.join("a.txt"), "draft A\n").unwrap();
    h.run(cx, Job::Refresh);
    h.update(cx, |view, window, cx| {
        view.file_action(old_revision, old_index, VcAction::Discard, window, cx);
        assert!(view.confirmation.is_none());
        let index = view
            .status
            .entries
            .iter()
            .position(|entry| entry.path == "b.txt")
            .unwrap();
        view.file_action(view.revision, index, VcAction::Discard, window, cx);
    });
    h.finish(cx);
    let target = root.join("b.txt");
    let first_confirmation = h.update(cx, |view, _, _| {
        let confirmation = view
            .confirmation
            .as_ref()
            .expect("discard requires confirmation");
        assert_eq!(view.status.entries[confirmation.index].path, "b.txt");
        assert_eq!(
            Path::new(&confirmation.snapshot.worktree.display_path())
                .canonicalize()
                .unwrap(),
            target.canonicalize().unwrap()
        );
        confirmation.id
    });
    assert_eq!(fs::read_to_string(&target).unwrap(), "draft B\n");
    let modified = fs::metadata(&target).unwrap().modified().unwrap();
    let mut file = fs::OpenOptions::new().write(true).open(&target).unwrap();
    file.write_all(b"later B\n").unwrap();
    file.set_modified(modified).unwrap();
    drop(file);
    assert_eq!(fs::metadata(&target).unwrap().modified().unwrap(), modified);
    h.update(cx, |view, window, cx| {
        view.confirm(first_confirmation, window, cx)
    });
    h.finish(cx);
    assert_eq!(fs::read_to_string(&target).unwrap(), "later B\n");
    h.update(cx, |view, window, cx| {
        assert!(matches!(view.notice, Some((true, _))));
        let index = view
            .status
            .entries
            .iter()
            .position(|entry| entry.path == "b.txt")
            .unwrap();
        view.file_action(view.revision, index, VcAction::Discard, window, cx);
    });
    h.finish(cx);
    h.update(cx, |view, window, cx| {
        let current = view.confirmation.as_ref().unwrap().id;
        assert_ne!(current, first_confirmation);
        view.confirm(first_confirmation, window, cx);
        assert_eq!(view.confirmation.as_ref().unwrap().id, current);
        view.confirm(current, window, cx);
    });
    h.finish(cx);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "draft A\n");
    assert_eq!(
        fs::read_to_string(root.join("b.txt")).unwrap(),
        "original\n"
    );

    fs::remove_file(&target).unwrap();
    h.run(cx, Job::Refresh);
    h.update(cx, |view, window, cx| {
        let index = view
            .status
            .entries
            .iter()
            .position(|entry| entry.path == "b.txt" && entry.state == EntryState::Missing)
            .unwrap();
        view.file_action(view.revision, index, VcAction::Remove, window, cx);
    });
    h.finish(cx);
    fs::write(&target, "created while confirming\n").unwrap();
    h.update(cx, |view, window, cx| {
        let preview = view.confirmation.as_ref().unwrap();
        assert!(!preview.snapshot.worktree.exists());
        view.confirm(preview.id, window, cx);
    });
    h.finish(cx);
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "created while confirming\n"
    );
    assert_eq!(git(root, &["ls-files", "--", "b.txt"]), "b.txt\n");
    h.update(cx, |view, window, cx| {
        let index = view
            .status
            .entries
            .iter()
            .position(|entry| entry.path == "b.txt")
            .unwrap();
        view.file_action(view.revision, index, VcAction::Remove, window, cx);
    });
    h.finish(cx);
    h.update(cx, |view, window, cx| {
        let preview = view.confirmation.as_ref().unwrap();
        assert!(preview.snapshot.worktree.exists());
        view.confirm(preview.id, window, cx);
    });
    h.finish(cx);
    assert!(!target.exists());
    assert_eq!(git(root, &["ls-files", "--", "b.txt"]), "");
}

struct GitFixture {
    _temp: tempfile::TempDir,
    origin: PathBuf,
    first: PathBuf,
    second: PathBuf,
}

impl GitFixture {
    fn open() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let origin = temp.path().join("origin.git");
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        let hooks = temp.path().join("no-hooks");
        fs::create_dir(&hooks).unwrap();
        git(
            temp.path(),
            &[
                "init",
                "-q",
                "--bare",
                "--initial-branch=main",
                origin.to_str().unwrap(),
            ],
        );
        // Use the local Git executables directly for both ends of the protocol.
        // Git for Windows' default file transport invokes an MSYS shell.
        let url = format!(
            "ext::git %s {}",
            origin
                .to_str()
                .unwrap()
                .replace('%', "%%")
                .replace(' ', "% ")
        );
        let configure = |target: &Path| {
            for (key, value) in [
                ("user.name", "CCMP Test"),
                ("user.email", "ccmp@example.test"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
                ("core.hooksPath", hooks.to_str().unwrap()),
                ("push.default", "simple"),
                ("protocol.ext.allow", "always"),
            ] {
                git(target, &["config", "--local", key, value]);
            }
        };
        git(
            temp.path(),
            &[
                "init",
                "-q",
                "--initial-branch=main",
                first.to_str().unwrap(),
            ],
        );
        configure(&first);
        git(&first, &["remote", "add", "origin", &url]);
        fs::write(first.join("tracked.txt"), "base\n").unwrap();
        git(&first, &["add", "--", "tracked.txt"]);
        git(&first, &["commit", "-qm", "base"]);
        git(&first, &["push", "-q", "-u", "origin", "main"]);
        git(
            temp.path(),
            &[
                "-c",
                "protocol.ext.allow=always",
                "clone",
                "-q",
                "--",
                &url,
                second.to_str().unwrap(),
            ],
        );
        configure(&second);
        Self {
            _temp: temp,
            origin,
            first,
            second,
        }
    }

    fn advance_origin(&self) {
        fs::write(self.second.join("tracked.txt"), "remote change\n").unwrap();
        git(&self.second, &["commit", "-qam", "remote"]);
        git(&self.second, &["push", "-q"]);
    }
}

#[gpui_test_core::test]
fn git_failed_push_recovers_with_update_and_commit_keeps_the_next_draft(cx: &mut TestAppContext) {
    let fixture = GitFixture::open();
    let h = Harness::open(cx, &fixture.first);
    fixture.advance_origin();
    h.run(cx, Job::Remote(VcCommand::Push));
    h.update(cx, |view, _, cx| {
        let console = view.console.as_ref().unwrap();
        assert!(!console.log.success);
        assert!(!console.preview.read(cx).is_editable());
        assert!(!console.log.output.is_empty());
        assert!(view.valid);
    });
    assert_eq!(
        fs::read_to_string(fixture.first.join("tracked.txt")).unwrap(),
        "base\n"
    );

    h.run(cx, Job::Remote(VcCommand::Update));
    assert_eq!(
        fs::read_to_string(fixture.first.join("tracked.txt")).unwrap(),
        "remote change\n"
    );
    let new_file = "--说明.txt";
    fs::write(fixture.first.join(new_file), "本地内容\n").unwrap();
    h.run(cx, Job::Refresh);
    h.update(cx, |view, window, cx| {
        let index = view
            .status
            .entries
            .iter()
            .position(|entry| entry.path == new_file)
            .unwrap();
        assert_eq!(view.status.entries[index].state, EntryState::Unversioned);
        view.file_action(view.revision, index, VcAction::Add, window, cx);
    });
    h.finish(cx);
    h.update(cx, |view, _, _| {
        assert!(
            view.status
                .entries
                .iter()
                .any(|entry| entry.path == new_file && entry.staged)
        )
    });
    h.set_draft(cx, "本次提交 🧪");
    h.update(cx, |view, window, cx| {
        view.commit_draft(window, cx);
        assert!(view.busy);
        view.message.update(cx, |state, cx| {
            state.set_selected_range(0..state.value().len(), cx);
            state.replace("下一条草稿", window, cx);
        });
    });
    h.finish(cx);
    assert_eq!(
        git(&fixture.first, &["log", "-1", "--format=%s"]).trim(),
        "本次提交 🧪"
    );
    h.update(cx, |view, _, cx| {
        assert_eq!(view.message.read(cx).value().as_ref(), "下一条草稿")
    });
    h.run(cx, Job::Remote(VcCommand::Push));
    assert_eq!(
        git(&fixture.origin, &["show", &format!("main:{new_file}")]),
        "本地内容\n"
    );
    h.update(cx, |view, window, cx| view.commit_draft(window, cx));
    h.finish(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.message.read(cx).value().as_ref(), "下一条草稿");
        assert!(
            matches!(&view.notice, Some((true, message)) if !message.trim_end().ends_with(':'))
        );
    });
}

#[gpui_test_core::test]
fn long_command_output_exposes_every_byte_in_read_only_pages(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let h = Harness::open(cx, dir.path());
    let padding = |size: usize| {
        let line = "0123456789abcde\n";
        let mut pad = line.repeat(size / line.len());
        pad.push_str(&line[..size % line.len()]);
        pad
    };
    let middle = "中间标记 🧪";
    let mut output = "first\n".to_owned();
    output.push_str(&padding(OUTPUT_PAGE_BYTES - 2 - output.len()));
    output.push_str(&format!("🧬\n{middle}\n"));
    output.push_str(&padding(2 * OUTPUT_PAGE_BYTES - 1 - output.len()));
    output.push_str("\r\n");
    output.push_str(&padding(2 * OUTPUT_PAGE_BYTES));
    output.push_str("\nlast");

    h.update(cx, |view, window, cx| {
        view.show_command_output(
            CommandLog {
                command: VcCommand::Push,
                success: false,
                output: output.clone(),
            },
            window,
            cx,
        );
        let preview = view.console.as_ref().unwrap().preview.read(cx).value();
        assert!(
            preview.len() < output.len()
                && preview.starts_with("first\n")
                && preview.ends_with("\nlast")
                && !preview.contains(middle)
        );
        let mut read_back = String::with_capacity(output.len());
        let pages = view.console.as_ref().unwrap().page_count();
        for page in 0..pages {
            view.show_command_page(Some(page), window, cx);
            let console = view.console.as_ref().unwrap();
            let input = console.preview.read(cx);
            assert_eq!(console.page, Some(page));
            assert!(!input.is_editable());
            let text = input.value();
            assert!(text.len() <= OUTPUT_PAGE_BYTES + 3);
            if page == 1 {
                assert!(text.starts_with("🧬") && text.contains(middle));
            } else if page == 2 {
                assert!(text.starts_with("\r\n"));
            }
            read_back.push_str(&text);
        }
        assert!(read_back == output, "pages must preserve the entire log");
        view.show_command_page(Some(pages), window, cx);
        assert_eq!(view.console.as_ref().unwrap().page, Some(pages - 1));
        view.copy_command_output(cx);
        assert!(cx.read_from_clipboard().unwrap().text().unwrap() == output);
        view.show_command_page(None, window, cx);
        assert_eq!(
            view.console.as_ref().unwrap().preview.read(cx).value(),
            preview
        );
        view.show_command_page(Some(1), window, cx);
        view.show_command_output(
            CommandLog {
                command: VcCommand::Update,
                success: true,
                output: "current result".to_owned(),
            },
            window,
            cx,
        );
        let console = view.console.as_ref().unwrap();
        assert_eq!(console.page, None);
        assert_eq!(console.preview.read(cx).value().as_ref(), "current result");
    });
}

#[gpui_test_core::test]
fn git_update_reports_its_result_while_status_is_pending_and_after_refresh_failure(
    cx: &mut TestAppContext,
) {
    let fixture = GitFixture::open();
    fs::write(fixture.first.join("selected.txt"), "keep\n").unwrap();
    let h = Harness::open(cx, &fixture.first);
    let revision = h.update(cx, |view, _, _| {
        assert_eq!(view.status.entries[0].path, "selected.txt");
        view.selected = Some(0);
        view.revision
    });
    fixture.advance_origin();
    let resume = h.pause_refresh(cx);
    h.update(cx, |view, window, cx| {
        view.run(Job::Remote(VcCommand::Update), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(fixture.first.join("tracked.txt")).unwrap(),
        "remote change\n"
    );
    let output = h.update(cx, |view, _, cx| {
        assert!(view.busy);
        assert_eq!(view.revision, revision);
        assert!(view.actionable_entry(revision, 0).is_none());
        let console = view.console.as_ref().expect("update result during refresh");
        assert!(console.log.success);
        assert!(!console.log.output.is_empty());
        let output = console.log.output.clone();
        view.copy_command_output(cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), output);
        output
    });

    let index = fixture.first.join(".git").join("index");
    let contents = fs::read(&index).unwrap();
    fs::write(&index, b"invalid index").unwrap();
    resume.try_send(()).unwrap();
    h.finish(cx);
    h.update(cx, |view, _, _| {
        assert!(!view.valid);
        assert_eq!(view.revision, revision);
        assert!(view.actionable_entry(revision, 0).is_none());
        assert!(matches!(&view.notice, Some((true, msg)) if !msg.is_empty()));
        let console = view.console.as_ref().unwrap();
        assert!(console.log.success);
        assert_eq!(console.log.output, output);
    });

    fs::write(index, contents).unwrap();
    fs::write(fixture.first.join("first.txt"), "additional\n").unwrap();
    h.run(cx, Job::Refresh);
    h.update(cx, |view, _, _| {
        assert!(view.interactive());
        assert_eq!(view.revision, revision + 1);
        assert_eq!(view.selected, Some(1));
        assert_eq!(
            view.status.entries[view.selected.unwrap()].path,
            "selected.txt"
        );
        assert!(view.actionable_entry(revision, 0).is_none());
        assert_eq!(view.console.as_ref().unwrap().log.output, output);
    });
}

#[gpui_test_core::test]
fn git_commit_acknowledges_its_draft_before_refresh_and_preserves_later_typing(
    cx: &mut TestAppContext,
) {
    let fixture = GitFixture::open();
    fs::write(fixture.first.join("tracked.txt"), "committed change\n").unwrap();
    git(&fixture.first, &["add", "--", "tracked.txt"]);
    let h = Harness::open(cx, &fixture.first);
    h.set_draft(cx, "保存这次提交 🧪");
    let resume = h.pause_refresh(cx);
    h.update(cx, |view, window, cx| view.commit_draft(window, cx));
    cx.run_until_parked();
    assert_eq!(
        git(&fixture.first, &["log", "-1", "--format=%s"]).trim(),
        "保存这次提交 🧪"
    );
    h.update(cx, |view, _, cx| {
        assert!(view.busy);
        assert_eq!(view.status.entries.len(), 1);
        assert!(view.message.read(cx).value().is_empty());
        assert!(matches!(&view.notice, Some((false, _))));
    });

    h.set_draft(cx, "刷新期间的新草稿");
    resume.try_send(()).unwrap();
    h.finish(cx);
    h.update(cx, |view, _, cx| {
        assert!(view.interactive());
        assert!(view.status.entries.is_empty());
        assert_eq!(view.message.read(cx).value().as_ref(), "刷新期间的新草稿");
    });
}

#[gpui_test_core::test]
fn git_commit_preserves_nonblank_draft_with_verbatim_cleanup(cx: &mut TestAppContext) {
    let fixture = GitFixture::open();
    let root = &fixture.first;
    git(root, &["config", "--local", "commit.cleanup", "verbatim"]);
    fs::write(root.join("tracked.txt"), "committed change\n").unwrap();
    git(root, &["add", "--", "tracked.txt"]);
    let h = Harness::open(cx, root);

    let blank = " \n\t\u{2003}\n";
    h.set_draft(cx, blank);
    h.update(cx, |view, window, cx| {
        view.commit_draft(window, cx);
        assert!(!view.busy);
        assert_eq!(view.message.read(cx).value().as_ref(), blank);
    });

    let draft = "\n  提交标题 🧪\n\n正文保留空格  \n\n";
    h.set_draft(cx, draft);
    h.update(cx, |view, window, cx| {
        view.commit_draft(window, cx);
        assert!(view.busy);
    });
    h.finish(cx);

    let commit = git(root, &["cat-file", "commit", "HEAD"]);
    let (_, message) = commit.split_once("\n\n").unwrap();
    assert_eq!(message, draft);
}

#[gpui_test_core::test]
fn mercurial_updates_and_pushes_to_a_local_repository(cx: &mut TestAppContext) {
    if Command::new("hg").arg("--version").output().is_err() {
        return;
    }
    let temp = tempfile::Builder::new()
        .prefix("ccmp #hg ")
        .tempdir()
        .unwrap();
    let origin = temp.path().join("hg-origin");
    let work = temp.path().join("hg-work");
    hg(temp.path(), &["init", "hg-origin"]);
    let file = "tracked.txt";
    fs::write(origin.join(file), "base\n").unwrap();
    hg(&origin, &["add", "--", file]);
    hg(&origin, &["commit", "-u", "CCMP Test", "-m", "base"]);
    hg(temp.path(), &["clone", "-q", "hg-origin", "hg-work"]);
    let remote = url::Url::from_directory_path(&origin).unwrap();
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(work.join(".hg/hgrc"))
        .unwrap();
    writeln!(config, "\n[ui]\nusername = CCMP Test\n[paths]\ndefault = {remote}").unwrap();
    let h = Harness::open(cx, &work);
    fs::write(origin.join(file), "hg remote\n").unwrap();
    hg(&origin, &["commit", "-u", "CCMP Test", "-m", "remote"]);
    h.run(cx, Job::Remote(VcCommand::Update));
    h.update(cx, |view, _, _| {
        let log = &view.console.as_ref().unwrap().log;
        assert!(log.success, "{}", log.output);
    });
    assert_eq!(fs::read_to_string(work.join(file)).unwrap(), "hg remote\n");
    fs::write(work.join(file), "hg local\n").unwrap();
    h.run(cx, Job::Refresh);
    h.set_draft(cx, "hg local update");
    h.update(cx, |view, window, cx| view.commit_draft(window, cx));
    h.finish(cx);
    h.update(cx, |view, _, cx| {
        assert!(view.message.read(cx).value().is_empty())
    });
    h.run(cx, Job::Remote(VcCommand::Push));
    assert_eq!(hg(&origin, &["cat", "-r", "tip", file]), "hg local\n");
    h.update(cx, |view, _, _| {
        assert!(view.console.as_ref().unwrap().log.success)
    });
}

#[gpui_test_core::test]
fn vanished_worktree_never_runs_update_against_the_enclosing_repository(cx: &mut TestAppContext) {
    let fixture = GitFixture::open();
    let linked = fixture.first.join("linked");
    git(
        &fixture.first,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked-branch",
            linked.to_str().unwrap(),
        ],
    );
    let h = Harness::open(cx, &linked);
    h.update(cx, |view, _, _| {
        assert_eq!(view.status.branch.as_deref(), Some("linked-branch"));
        assert_eq!(Path::new(view.root()), linked);
    });
    fixture.advance_origin();
    let marker = linked.join(".git");
    let contents = fs::read(&marker).unwrap();
    fs::remove_file(&marker).unwrap();
    assert_eq!(
        Path::new(&repository::status(&linked).unwrap().root),
        fixture.first
    );
    h.run(cx, Job::Remote(VcCommand::Update));
    assert_eq!(
        fs::read_to_string(fixture.first.join("tracked.txt")).unwrap(),
        "base\n"
    );
    h.update(cx, |view, _, _| {
        assert!(!view.interactive());
        assert_eq!(Path::new(view.root()), linked);
        assert!(!view.console.as_ref().unwrap().log.success);
    });
    fs::write(marker, contents).unwrap();
    h.run(cx, Job::Refresh);
    h.update(cx, |view, _, _| assert!(view.interactive()));
}

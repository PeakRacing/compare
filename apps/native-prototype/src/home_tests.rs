use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use gpui_kit::{AppContext, TestAppContext, point, px};

use super::{Composer, Family, LEFT, MIDDLE, PathPicker, RIGHT};
use crate::{
    Side,
    workbench::{OpenMode, TabView, export_comparison, tests::Harness},
};

fn paths(home: &Composer) -> [Option<PathBuf>; 3] {
    home.slots
        .each_ref()
        .map(|choice| choice.as_ref().map(|choice| choice.path.clone()))
}

#[gpui_test_core::test]
fn repository_picker_opens_immediately_and_cancel_preserves_the_current_comparison(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("版本库");
    let invalid = temp.path().join("普通目录");
    let left = temp.path().join("left.txt");
    fs::create_dir(&root).unwrap();
    // The test temp directory can itself be inside a checkout. An empty local
    // .git marker makes status fail here without probing that enclosing repo.
    fs::create_dir_all(invalid.join(".git")).unwrap();
    fs::write(&left, "left").unwrap();
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    h.update(cx, |view, window, cx| {
        view.assign_home(Some(LEFT), vec![left.clone()], window, cx)
    });
    h.render(cx);
    let pick = |cx: &mut TestAppContext, selection: Option<&Path>| {
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(!options.files && options.directories && !options.multiple);
            selection.map(|path| vec![path.to_owned()])
        });
        h.render(cx);
    };
    h.update(cx, |view, window, cx| {
        view.pick_home(PathPicker::Repository, window, cx)
    });
    pick(cx, None);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.home.mode, OpenMode::Auto);
        assert_eq!(paths(&view.home), [Some(left.clone()), None, None]);
        view.pick_home(PathPicker::Repository, window, cx);
    });
    pick(cx, Some(&invalid));
    h.update(cx, |view, window, cx| {
        assert!(view.tabs.is_empty() && view.home.error.is_some());
        assert_eq!(view.home.slot(LEFT).unwrap().path, left);
        view.pick_home(PathPicker::Repository, window, cx);
    });
    pick(cx, Some(&root));
    let id = h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 1);
        assert!(matches!(view.tabs[0].view, TabView::Repository(_)));
        let id = view.active.unwrap();
        view.start_comparison(OpenMode::Repository, Some(true), window, cx);
        assert_eq!(view.active, Some(id));
        id
    });
    pick(cx, None);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.active, Some(id));
        let TabView::Repository(repository) = &view.tabs[0].view else {
            panic!("repository tab")
        };
        repository.update(cx, |_, cx| cx.emit(super::WorkspacePicker::Repository));
    });
    h.render(cx);
    pick(cx, Some(&root));
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert_ne!(view.active, Some(id));
        assert_eq!(
            view.recent
                .iter()
                .filter(|req| req.mode == OpenMode::Repository)
                .count(),
            1
        );
        view.select(None, window, cx);
        assert_eq!(paths(&view.home), [Some(left.clone()), None, None]);
    });
    assert_eq!(fs::read(left).unwrap(), b"left");
}

#[gpui_test_core::test]
fn switching_tabs_during_a_picker_scan_discards_success_and_late_errors(cx: &mut TestAppContext) {
    use super::OpenRequest;
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let roots = ["one", "two", "three"].map(|name| tmp.path().join(name));
    for root in &roots {
        fs::create_dir(root).unwrap();
    }
    h.update(cx, |view, window, cx| {
        view.enqueue(
            [OpenRequest::new(roots[..2].to_vec(), OpenMode::Folder)],
            window,
            cx,
        );
    });
    h.render(cx);
    let first = h.update(cx, |view, _, _| view.active.unwrap());
    for from_home in [false, true] {
        for succeeds in [true, false] {
            h.update(cx, |view, window, cx| {
                view.select(if from_home { None } else { Some(first) }, window, cx);
                let second_root = if succeeds {
                    roots[2].clone()
                } else {
                    tmp.path().join("removed")
                };
                view.open_from_current_view(
                    OpenRequest::new(vec![roots[0].clone(), second_root], OpenMode::Folder),
                    window,
                    cx,
                );
                assert!(view.opening.is_some());
                // Switch before returning to the event loop, even on a fast filesystem.
                if !from_home {
                    view.select(None, window, cx);
                }
                view.select(Some(first), window, cx);
            });
            h.render(cx);
            h.update(cx, |view, _, _| {
                assert_eq!(view.active, Some(first));
                assert_eq!(view.tabs.len(), 1);
                assert_eq!(view.recent.len(), 1);
                assert!(
                    view.opening.is_none() && view.error.is_none() && view.home.error.is_none()
                );
            });
        }
    }
}

#[gpui_test_core::test]
fn composer_targets_right_then_opens_merge_with_a_separate_result(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let [local, result, remote, missing] =
        ["本地.txt", "结果.txt", "远端.txt", "missing.txt"].map(|name| temp.path().join(name));
    for (path, text) in [&local, &result, &remote]
        .into_iter()
        .zip(["local\n", "result\n", "remote\n"])
    {
        fs::write(path, text).unwrap();
    }
    h.render(cx);
    let right = h.update(cx, |view, _, _| {
        let [left, middle, right] = view.home.bounds.get().map(Option::unwrap);
        assert_eq!(left.origin.y, right.origin.y);
        assert_eq!(left.origin.y, middle.origin.y);
        assert!(left.right() < middle.origin.x && middle.right() < right.origin.x);
        right.center()
    });
    h.drop_paths(cx, vec![remote.clone()], right);
    h.update(cx, |view, window, cx| {
        assert_eq!(paths(&view.home), [None, None, Some(remote.clone())]);
        view.assign_home(Some(LEFT), vec![missing.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.active.is_none());
        assert!(view.home.error.as_ref().unwrap().contains("missing.txt"));
        assert!(view.error.is_none());
        assert_eq!(paths(&view.home), [None, None, Some(remote.clone())]);
        view.assign_home(Some(LEFT), vec![local.clone()], window, cx);
    });
    h.render(cx);
    let pair = h.update(cx, |view, window, cx| {
        let [tab] = view.tabs.as_slice() else {
            panic!("separately selected files should open a pair automatically");
        };
        let pair = tab.id;
        assert_eq!(view.active, Some(pair));
        assert_eq!(tab.saved_comparison(cx).unwrap().0, "File");
        view.resume_home_pair(pair, window, cx);
        assert_eq!(view.active, None);
        view.assign_home(Some(RIGHT), vec![temp.path().to_owned()], window, cx);
        pair
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.home.error.is_some());
        assert_eq!(
            paths(&view.home),
            [Some(local.clone()), None, Some(remote.clone())]
        );
        assert_eq!(
            view.home.request().unwrap().paths,
            [local.clone(), remote.clone()]
        );
        assert!(!view.home.picker_types(None).folders);
        view.assign_home(Some(MIDDLE), vec![remote.clone()], window, cx);
    });
    h.render(cx);
    h.resize(cx, px(540.), px(450.));
    h.update(cx, |view, window, cx| {
        let [Some(left), Some(middle), Some(right)] = view.home.bounds.get() else {
            panic!("all three merge inputs should be laid out")
        };
        assert_eq!(left.origin.x, middle.origin.x);
        assert_eq!(middle.origin.x, right.origin.x);
        assert!(left.bottom() < middle.origin.y);
        assert!(middle.bottom() < right.origin.y);
        assert!(view.home.error.is_some());
        assert!(view.home.slot(MIDDLE).is_none());
        // A classified regular file can still fail when its contents are opened.
        fs::write(&result, b"binary\x00\xff").unwrap();
        view.assign_home(Some(MIDDLE), vec![result.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(view.tabs[0].id, pair);
        let filename = result.file_name().unwrap().to_str().unwrap();
        let error = view
            .home
            .error
            .as_deref()
            .expect("the binary result failed to open");
        assert!(error.contains(filename), "{error}");
        assert_eq!(
            paths(&view.home),
            [
                Some(local.clone()),
                Some(result.clone()),
                Some(remote.clone())
            ]
        );
    });
    h.update(cx, |view, window, cx| {
        view.change_home_selection(Some(MIDDLE), window, cx)
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(pair));
        assert_eq!(view.tabs.len(), 1);
        view.resume_home_pair(pair, window, cx);
        view.assign_home(Some(MIDDLE), vec![result.clone()], window, cx);
    });
    h.render(cx);
    fs::write(&result, "result\n").unwrap();
    h.update(cx, |view, window, cx| view.open_home_selection(window, cx));
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let TabView::Text(workspace) = &view.tabs[1].view else {
            panic!("expected merge")
        };
        let workspace = workspace.read(cx);
        assert!(workspace.merge.is_some());
        for (side, expected) in Side::MERGE.into_iter().zip([local, result, remote]) {
            assert_eq!(
                Path::new(&workspace.pane(side).doc.as_ref().unwrap().path),
                expected
            );
        }
    });
    h.update(cx, |view, window, cx| {
        view.start_comparison(OpenMode::Auto, None, window, cx);
        assert!(view.active.is_none() && view.tabs.len() == 2);
        assert_eq!(paths(&view.home), [None, None, None]);
        assert!(view.home.error.is_none());
    });
}

#[gpui_test_core::test]
fn optional_middle_input_opens_files_or_folder_and_archive_in_order(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let files = ["甲.txt", "乙.txt"].map(|name| tmp.path().join(name));
    for path in &files {
        fs::write(path, "内容").unwrap();
    }
    let folder = tmp.path().join("目录");
    let archive = tmp.path().join("旧版.tar");
    fs::create_dir(&folder).unwrap();
    tar::Builder::new(fs::File::create(&archive).unwrap())
        .finish()
        .unwrap();
    for (mode, inputs) in [
        (OpenMode::Text, files),
        (OpenMode::Folder, [folder, archive]),
    ] {
        h.update(cx, |view, window, cx| {
            view.start_comparison(mode, None, window, cx);
            view.assign_home(Some(MIDDLE), vec![inputs[0].clone()], window, cx);
            view.assign_home(Some(RIGHT), vec![inputs[1].clone()], window, cx);
        });
        h.render(cx);
        h.update(cx, |view, window, cx| {
            assert!(view.home.slots[LEFT].is_none());
            assert_eq!(view.home.request().unwrap().paths, inputs);
            let tab = view
                .tabs
                .iter()
                .find(|t| Some(t.id) == view.active)
                .unwrap();
            let (kind, paths) = tab.saved_comparison(cx).unwrap();
            assert_eq!(
                kind,
                if mode == OpenMode::Text {
                    "File"
                } else {
                    "Folder"
                }
            );
            assert_eq!(
                paths.into_iter().map(PathBuf::from).collect::<Vec<_>>(),
                inputs
            );
            view.select(None, window, cx);
            view.home.clear();
            assert_eq!(view.home.mode, OpenMode::Auto);
            assert!(view.home.slots.iter().all(Option::is_none));
        });
    }
}

#[gpui_test_core::test]
fn saved_folder_pairs_can_add_the_other_supported_root_type(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let directories = ["first-dir", "last-dir"].map(|name| tmp.path().join(name));
    for path in &directories {
        fs::create_dir(path).unwrap();
    }
    let archives = ["first.tar", "last.tar"].map(|name| tmp.path().join(name));
    for path in &archives {
        tar::Builder::new(fs::File::create(path).unwrap()).finish().unwrap();
    }
    let h = Harness::new(cx);
    for (pair, middle) in [(&archives, &directories[0]), (&directories, &archives[0])] {
        let saved = tmp.path().join("pair.meldcmp");
        ccmp_config::write_saved_comparison(&saved, "Folder", &pair.each_ref().map(|p| p.display().to_string())).unwrap();
        let original = h.open(cx, super::OpenRequest::new(vec![saved], OpenMode::Saved));
        h.update(cx, |view, window, cx| {
            view.resume_home_pair(original, window, cx);
            let picker = view.home.picker_types(Some(MIDDLE));
            assert!(picker.folders && picker.files && picker.archives);
            view.assign_home(Some(MIDDLE), vec![middle.clone()], window, cx);
        });
        h.render(cx);
        h.update(cx, |view, _, cx| {
            let tab = view.tabs.iter().find(|tab| Some(tab.id) == view.active).unwrap();
            let TabView::Folder(folder) = &tab.view else { panic!("expected folder comparison") };
            let roots: Vec<_> = folder.read(cx).roots().iter().map(PathBuf::from).collect();
            assert_eq!(roots, [pair[0].clone(), middle.clone(), pair[1].clone()]);
            assert!(view.tabs.iter().any(|tab| tab.id == original));
        });
    }
}

#[gpui_test_core::test]
fn extending_folder_pairs_uses_scanned_root_types_and_rejects_extracted_inputs(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let disk = tmp.path().join("directory.zip");
    fs::create_dir(&disk).unwrap();
    let file = disk.join("entry.txt");
    fs::write(&file, "entry").unwrap();
    let archive = tmp.path().join("source.tar");
    let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
    tar.append_path_with_name(&file, "entry.txt").unwrap();
    drop(tar.into_inner().unwrap());
    let pair = vec![archive.clone(), disk.clone()];
    let id = h.open(cx, super::OpenRequest::new(pair.clone(), OpenMode::Folder));
    let extracted = h.update(cx, |view, window, cx| {
        let TabView::Folder(folder) = &view.tabs[0].view else { panic!("expected folder") };
        let at = folder.read(cx).revision();
        let rows = view.folders.flat(at, 0, false).unwrap();
        let entry = view.folders.file_path(at, rows.rows[0].id, 0).unwrap();
        view.resume_home_pair(id, window, cx);
        assert_eq!(view.home.mode, OpenMode::Folder);
        assert_eq!(view.home.slot(LEFT).unwrap().kind, super::Kind::Archive);
        assert_eq!(view.home.slot(RIGHT).unwrap().kind, super::Kind::Directory);
        view.assign_home(Some(MIDDLE), vec![tmp.path().to_owned()], window, cx);
        entry
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let tab = view.tabs.iter().find(|tab| Some(tab.id) == view.active).unwrap();
        let TabView::Folder(folder) = &tab.view else { panic!("expected three roots") };
        let roots: Vec<_> = folder.read(cx).roots().iter().map(PathBuf::from).collect();
        assert_eq!(roots, [archive, tmp.path().to_owned(), disk.clone()]);
    });
    for (mode, inputs) in [
        (OpenMode::Folder, vec![extracted.parent().unwrap().to_owned(), disk]),
        (OpenMode::Text, vec![extracted, file]),
    ] {
        h.update(cx, |view, window, cx| {
            view.start_comparison(mode, None, window, cx);
            view.assign_home(None, inputs, window, cx);
        });
        h.render(cx);
        h.update(cx, |view, window, cx| {
            let tab = view.tabs.iter().find(|tab| Some(tab.id) == view.active).unwrap();
            let id = tab.id;
            assert!(!tab.can_export(cx));
            assert!(!view.can_resume_home_pair(tab, cx));
            view.resume_home_pair(id, window, cx);
            assert_eq!(view.active, Some(id));
        });
    }
}

#[gpui_test_core::test]
fn archive_selected_on_the_right_accepts_an_archive_but_rejects_a_directory(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let archives = ["左.tar", "右.tar"].map(|name| temp.path().join(name));
    for path in &archives {
        tar::Builder::new(fs::File::create(path).unwrap())
            .finish()
            .unwrap();
    }
    h.render(cx);
    let [left, _, right] = h.update(cx, |view, _, _| {
        view.home.bounds.get().map(|slot| slot.unwrap().center())
    });
    h.drop_paths(cx, vec![archives[1].clone()], right);
    h.drop_paths(cx, vec![temp.path().to_owned()], left);
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.home.error,
            Some(super::family_required(Family::Archives))
        );
        assert_eq!(paths(&view.home), [None, None, Some(archives[1].clone())]);
        assert!(view.home.picker_types(None).archives && !view.home.picker_types(None).folders);
        assert!(view.tabs.is_empty());
    });
    h.drop_paths(cx, vec![archives[0].clone()], left);
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.home.request().unwrap().paths, archives);
        assert!(matches!(&view.tabs[0].view, TabView::Folder(_)));
    });
}

#[gpui_test_core::test]
fn first_folder_in_the_middle_locks_all_slots_and_three_folders_open_in_order(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let roots = ["左目录", "中目录", "右目录"].map(|name| temp.path().join(name));
    for path in &roots {
        fs::create_dir(path).unwrap();
    }
    let file = temp.path().join("普通文件.txt");
    fs::write(&file, b"text").unwrap();
    h.render(cx);
    let [left, middle, right] = h.update(cx, |view, _, _| {
        view.home.bounds.get().map(|slot| slot.unwrap().center())
    });
    h.drop_paths(cx, vec![roots[1].clone()], middle);
    let archive = temp.path().join("快照.tar");
    tar::Builder::new(fs::File::create(&archive).unwrap())
        .finish()
        .unwrap();
    h.drop_paths(cx, vec![archive], right);
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.home.error,
            Some(super::family_required(Family::Directories))
        );
        assert_eq!(paths(&view.home), [None, Some(roots[1].clone()), None]);
        assert!(view.tabs.is_empty());
    });
    h.drop_paths(cx, vec![file], left);
    h.update(cx, |view, _, _| {
        assert!(matches!(view.home.family(), Some(Family::Directories)));
        assert!(view.home.picker_types(None).folders && !view.home.picker_types(None).archives);
        assert!(view.home.error.is_some());
        assert_eq!(paths(&view.home), [None, Some(roots[1].clone()), None]);
    });
    h.drop_paths(cx, vec![roots[2].clone()], right);
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.home.request().unwrap().paths, roots[1..]);
        let [tab] = view.tabs.as_slice() else {
            panic!("the second folder should open automatically");
        };
        let id = tab.id;
        assert_eq!(view.active, Some(id));
        view.resume_home_pair(id, window, cx);
        assert_eq!(view.active, None);
    });
    h.render(cx);
    h.drop_paths(cx, vec![roots[0].clone()], left);
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let (kind, inputs) = view.tabs[1].saved_comparison(cx).unwrap();
        assert_eq!(kind, "Folder");
        assert_eq!(inputs.iter().map(PathBuf::from).collect::<Vec<_>>(), roots);
    });
}

#[gpui_test_core::test]
fn replacing_the_only_home_input_can_change_the_input_type(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let roots = ["左目录", "右目录"].map(|name| temp.path().join(name));
    for root in &roots {
        fs::create_dir(root).unwrap();
    }
    let file = temp.path().join("普通文件.txt");
    fs::write(&file, "text\n").unwrap();
    h.render(cx);
    let [left, middle, right] = h.update(cx, |view, _, _| {
        view.home.bounds.get().map(|slot| slot.unwrap().center())
    });

    h.drop_paths(cx, vec![file.clone()], middle);
    h.drop_paths(cx, vec![roots[0].clone()], left);
    h.update(cx, |view, _, _| {
        assert_eq!(paths(&view.home), [None, Some(file.clone()), None]);
        assert_eq!(view.home.error, Some(super::family_required(Family::Files)));
        assert!(view.tabs.is_empty());
    });

    h.update(cx, |view, window, cx| {
        view.pick_home(PathPicker::Folders(Some(LEFT)), window, cx);
        assert!(!view.picker);
        view.pick_home(PathPicker::Folders(Some(MIDDLE)), window, cx);
        assert!(view.picker);
    });
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![roots[0].clone()])
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(paths(&view.home), [None, Some(roots[0].clone()), None]);
        assert!(view.home.error.is_none() && view.home.picker_types(None).folders);
        assert!(view.tabs.is_empty());
    });
    h.drop_paths(cx, vec![file], left);
    h.update(cx, |view, _, _| {
        assert_eq!(paths(&view.home), [None, Some(roots[0].clone()), None]);
        assert_eq!(
            view.home.error,
            Some(super::family_required(Family::Directories))
        );
        assert!(view.tabs.is_empty());
    });

    h.drop_paths(cx, vec![roots[1].clone()], right);
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let [tab] = view.tabs.as_slice() else {
            panic!("the second folder should open automatically");
        };
        assert_eq!(view.active, Some(tab.id));
        let (kind, inputs) = tab.saved_comparison(cx).unwrap();
        assert_eq!(kind, "Folder");
        assert_eq!(inputs.iter().map(PathBuf::from).collect::<Vec<_>>(), roots);
    });
}

#[gpui_test_core::test]
fn complete_groups_open_automatically_and_keep_the_input_order(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let inputs = ["local.txt", "result.txt", "remote.txt"].map(|name| temp.path().join(name));
    for (index, path) in inputs.iter().enumerate() {
        fs::write(path, format!("text {index}\n")).unwrap();
    }
    h.update(cx, |view, window, cx| {
        view.pick_home(PathPicker::Files(None), window, cx)
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple);
        Some(vec![inputs[0].clone(), inputs[2].clone()])
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 1);
        let (kind, actual) = view.tabs[0].saved_comparison(cx).unwrap();
        assert_eq!(kind, "File");
        assert_eq!(
            actual.iter().map(PathBuf::from).collect::<Vec<_>>(),
            [inputs[0].clone(), inputs[2].clone()]
        );
        assert_eq!(
            paths(&view.home),
            [Some(inputs[0].clone()), None, Some(inputs[2].clone())]
        );
        view.start_comparison(OpenMode::Auto, None, window, cx);
    });
    h.render(cx);
    let last = h.update(cx, |view, _, _| {
        view.home.bounds.get()[RIGHT].unwrap().center()
    });
    h.drop_paths(cx, inputs.to_vec(), last);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let (kind, actual) = view.tabs[1].saved_comparison(cx).unwrap();
        assert_eq!(kind, "Merge");
        assert_eq!(actual.iter().map(PathBuf::from).collect::<Vec<_>>(), inputs);
    });
}

#[gpui_test_core::test]
fn home_rejects_a_parent_directory_alias_without_replacing_the_first_choice(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let nested = temp.path().join("nested");
    fs::create_dir(&nested).unwrap();
    let name = "左.txt";
    let selected = temp.path().join(name);
    let alias = nested.join("..").join(name);
    fs::write(&selected, "left").unwrap();
    h.update(cx, |view, window, cx| {
        view.assign_home(Some(MIDDLE), vec![alias.clone()], window, cx);
        view.assign_home(Some(LEFT), vec![selected], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(paths(&view.home), [None, Some(alias.clone()), None]);
        assert!(view.tabs.is_empty());
        assert_eq!(view.home.error.as_deref(), Some(tr!(
            "该输入已在另一个槽位。", "That input is already in another slot."
        )));
        let other = temp.path().join("右.txt");
        fs::write(&other, "right").unwrap();
        view.assign_home(Some(RIGHT), vec![other], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let [tab] = view.tabs.as_slice() else { panic!("expected one comparison"); };
        let TabView::Text(pair) = &tab.view else { panic!("expected a text comparison"); };
        assert_eq!(pair.read(cx).pane(Side::Left).committed.to_string(), "left");
        assert_eq!(pair.read(cx).pane(Side::Right).committed.to_string(), "right");
        assert!(view.home.error.is_none());
    });
}

#[gpui_test_core::test]
#[cfg(windows)]
fn home_compares_distinct_windows_files_with_the_same_unicode_lowercase(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let files = ["İ.txt", "i\u{307}.txt"].map(|name| temp.path().join(name));
    for (path, content) in files.iter().zip(["first", "second"]) {
        fs::File::create_new(path).unwrap();
        fs::write(path, content).unwrap();
    }
    h.update(cx, |view, window, cx| view.open_paths(files.to_vec(), window, cx));
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let [tab] = view.tabs.as_slice() else { panic!("expected one comparison"); };
        let TabView::Text(pair) = &tab.view else { panic!("expected a text comparison"); };
        assert_eq!(pair.read(cx).pane(Side::Left).committed.to_string(), "first");
        assert_eq!(pair.read(cx).pane(Side::Right).committed.to_string(), "second");
    });
}

#[gpui_test_core::test]
fn explicit_text_after_auto_reuses_the_dirty_editor_and_undo(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let inputs = ["left.txt", "right.txt"].map(|name| temp.path().join(name));
    for path in &inputs {
        fs::write(path, "saved").unwrap();
    }
    h.update(cx, |view, window, cx| view.assign_home(None, inputs.to_vec(), window, cx));
    h.render(cx);
    let id = h.update(cx, |view, window, cx| {
        let tab = &view.tabs[0];
        tab.text().unwrap().update(cx, |text, cx| {
            text.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
                editor.replace("草稿 ", window, cx);
            });
        });
        tab.id
    });
    h.render(cx);
    for mode in [OpenMode::Text, OpenMode::Auto] {
        h.update(cx, |view, window, cx| {
            view.resume_home_pair(id, window, cx);
            assert!(view.active.is_none());
            view.choose_home_mode(mode, window, cx);
        });
        h.render(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.active, Some(id));
            assert_eq!(view.tabs.len(), 1);
            let text = view.tabs[0].text().unwrap().read(cx);
            assert!(text.has_unsaved(cx));
            assert_eq!(text.pane(Side::Left).editor.read(cx).text(), "草稿 saved");
        });
    }
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |text, cx| {
            text.edit_action(&gpui_kit::component::input::Undo, window, cx);
        });
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let text = view.tabs[0].text().unwrap().read(cx);
        assert_eq!(text.pane(Side::Left).editor.read(cx).text(), "saved");
    });
    assert_eq!(fs::read(&inputs[0]).unwrap(), b"saved");
}

#[gpui_test_core::test]
fn home_mode_switch_keeps_choices_and_opens_the_requested_format(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let inputs = ["first.txt", "second.txt"].map(|name| temp.path().join(name));
    for path in &inputs {
        fs::write(path, "sample").unwrap();
    }
    h.update(cx, |view, window, cx| view.assign_home(Some(MIDDLE), vec![inputs[0].clone()], window, cx));
    h.render(cx);
    h.update(cx, |view, window, cx| {
        view.choose_home_mode(OpenMode::Image, window, cx);
        assert_eq!(view.home.mode, OpenMode::Auto);
        assert!(view.home.error.is_some());
        view.choose_home_mode(OpenMode::Text, window, cx);
        assert!(view.home.error.is_none());
        assert_eq!(paths(&view.home), [None, Some(inputs[0].clone()), None]);
        view.assign_home(Some(RIGHT), vec![inputs[1].clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        let original = view.active.unwrap();
        view.resume_home_pair(original, window, cx);
        view.choose_home_mode(OpenMode::Hex, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        let [original, hex] = view.tabs.as_slice() else { panic!("expected two tabs") };
        assert!(matches!(original.view, TabView::Text(_)));
        assert!(matches!(hex.view, TabView::Hex(_)));
        assert_eq!(view.active, Some(hex.id));
        assert_eq!(paths(&view.home), [None, Some(inputs[0].clone()), Some(inputs[1].clone())]);
    });
}

#[gpui_test_core::test]
fn a_batch_dropped_on_the_selected_result_fills_local_and_remote(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let files = ["local.txt", "result.txt", "remote.txt"].map(|name| temp.path().join(name));
    for (i, path) in files.iter().enumerate() {
        fs::write(path, format!("text {i}\n")).unwrap();
    }
    h.render(cx);
    let middle = h.update(cx, |view, _, _| {
        view.home.bounds.get()[MIDDLE].unwrap().center()
    });
    h.drop_paths(cx, vec![files[1].clone()], middle);
    h.drop_paths(cx, vec![files[0].clone(), files[2].clone()], middle);
    h.update(cx, |view, _, cx| {
        assert!(view.home.error.is_none());
        let [tab] = view.tabs.as_slice() else { panic!("expected one merge tab") };
        let (kind, paths) = tab.saved_comparison(cx).unwrap();
        assert_eq!(kind, "Merge");
        assert_eq!(paths.iter().map(PathBuf::from).collect::<Vec<_>>(), files);
    });
}

#[gpui_test_core::test]
fn complete_home_batches_replace_inputs_when_the_open_slots_are_insufficient(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let original = ["old-left.txt", "old-right.txt"].map(|name| temp.path().join(name));
    let pair = ["left.txt", "right.txt"].map(|name| temp.path().join(name));
    let merge = ["local.txt", "result.txt", "remote.txt"].map(|name| temp.path().join(name));
    for path in original.iter().chain(&pair).chain(&merge) {
        fs::write(path, "sample\n").unwrap();
    }

    h.update(cx, |view, window, cx| {
        view.open_paths(original.to_vec(), window, cx);
    });
    h.render(cx);
    let original_id = h.update(cx, |view, window, cx| {
        let id = view.active.unwrap();
        view.resume_home_pair(id, window, cx);
        assert!(view.active.is_none());
        view.open_paths(vec![pair[0].clone(), pair[0].clone()], window, cx);
        id
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(
            view.home.error.as_deref(),
            Some(tr!(
                "该输入已在另一个槽位。",
                "That input is already in another slot."
            ))
        );
        assert_eq!(view.reusable_home_tab(cx), Some(original_id));
        assert_eq!(
            paths(&view.home),
            [Some(original[0].clone()), None, Some(original[1].clone())]
        );
        assert_eq!(view.tabs.len(), 1);
        view.open_paths(pair.to_vec(), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        let [original, replacement] = view.tabs.as_slice() else {
            panic!("expected the original and replacement comparisons");
        };
        assert_eq!(original.id, original_id);
        assert_eq!(view.active, Some(replacement.id));
        let (kind, actual) = replacement.saved_comparison(cx).unwrap();
        assert_eq!(kind, "File");
        assert_eq!(actual.iter().map(PathBuf::from).collect::<Vec<_>>(), pair);
        assert_eq!(
            paths(&view.home),
            [Some(pair[0].clone()), None, Some(pair[1].clone())]
        );
        view.resume_home_pair(replacement.id, window, cx);
        view.open_paths(merge.to_vec(), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let [_, _, replacement] = view.tabs.as_slice() else {
            panic!("expected a three-way comparison after both pairs");
        };
        assert_eq!(view.active, Some(replacement.id));
        let (kind, actual) = replacement.saved_comparison(cx).unwrap();
        assert_eq!(kind, "Merge");
        assert_eq!(actual.iter().map(PathBuf::from).collect::<Vec<_>>(), merge);
        assert!(view.home.error.is_none());
    });
}

#[test]
fn home_batch_replacement_preserves_the_type_of_retained_inputs() {
    let mut home = Composer::default();
    let choice = |path: &str, kind| super::Choice {
        path: PathBuf::from(path),
        kind,
    };
    use super::Kind::{Directory, File};

    home.assign(Some(MIDDLE), vec![choice("middle.txt", File)], &Default::default())
        .unwrap();
    home.assign(Some(RIGHT), vec![choice("right.txt", File)], &Default::default())
        .unwrap();
    let before = paths(&home);
    let epoch = home.epoch;
    let result = home.assign(
        None,
        vec![choice("folder1", Directory), choice("folder2", Directory)],
        &Default::default(),
    );
    assert_eq!(result.err(), Some(super::family_required(Family::Files)));
    assert_eq!(paths(&home), before);
    assert_eq!(home.epoch, epoch);
}

#[gpui_test_core::test]
fn pending_home_paths_do_not_reappear_after_clear_and_auto_groups_keep_input_order(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let [stale, left, middle, right] =
        ["stale.txt", "l.txt", "m.txt", "r.txt"].map(|name| temp.path().join(name));
    for path in [&stale, &left, &middle, &right] {
        fs::write(path, "sample\n").unwrap();
    }
    h.update(cx, |view, window, cx| {
        view.open_paths(vec![stale], window, cx);
        view.home.clear();
        view.open_paths(vec![left.clone()], window, cx);
        view.open_paths(vec![middle.clone(), right.clone()], window, cx);
        view.open_help(window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert!(!view.home.busy());
        assert!(view.settings.has_overlay());
        let [tab] = view.tabs.as_slice() else {
            panic!("the two new inputs should complete one three-way comparison");
        };
        assert_eq!(view.active, Some(tab.id));
        let (kind, actual) = tab.saved_comparison(cx).unwrap();
        assert_eq!(kind, "Merge");
        assert_eq!(
            actual.iter().map(PathBuf::from).collect::<Vec<_>>(),
            [left, middle, right]
        );
    });
}

#[gpui_test_core::test]
fn a_rejected_queued_input_keeps_the_valid_pair_ready_from_home(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let files = ["左.txt", "右.txt"].map(|name| temp.path().join(name));
    for (path, bytes) in files.iter().zip(["左侧🧪", "右侧🧪"]) {
        fs::write(path, bytes).unwrap();
    }
    let folder = temp.path().join("目录");
    fs::create_dir(&folder).unwrap();
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.assign_home(Some(RIGHT), vec![files[1].clone()], window, cx);
        view.assign_home(Some(LEFT), vec![files[0].clone()], window, cx);
        view.assign_home(Some(MIDDLE), vec![folder], window, cx);
    });
    h.render(cx);
    let id = h.update(cx, |view, _, cx| {
        assert!(view.active.is_none());
        assert_eq!(view.home.error, Some(super::family_required(Family::Files)));
        assert_eq!(
            paths(&view.home),
            [Some(files[0].clone()), None, Some(files[1].clone())]
        );
        let [tab] = view.tabs.as_slice() else {
            panic!("the accepted pair should be available");
        };
        let TabView::Text(text) = &tab.view else {
            panic!("expected a text comparison");
        };
        assert!(!text.read(cx).visible);
        assert_eq!(view.reusable_home_tab(cx), Some(tab.id));
        tab.id
    });
    h.update(cx, |view, window, cx| view.select(Some(id), window, cx));
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let TabView::Text(text) = &view.tabs[0].view else {
            panic!("expected a text comparison");
        };
        assert!(text.read(cx).visible);
        for (side, expected) in Side::ALL.into_iter().zip(["左侧🧪", "右侧🧪"]) {
            assert_eq!(text.read(cx).pane(side).editor.read(cx).text(), expected);
        }
    });
}

#[gpui_test_core::test]
fn choosing_or_rejecting_a_third_input_reuses_a_completed_pair_when_possible(
    cx: &mut TestAppContext,
) {
    use super::{Choice, Kind, OpenOrigin, OpenRequest};
    use crate::workbench::{Loaded, Opening, PendingFolder};

    let temp = tempfile::tempdir().unwrap();
    let roots = ["左", "中", "右"].map(|name| temp.path().join(name));
    for root in &roots {
        fs::create_dir(root).unwrap();
    }
    let wrong = temp.path().join("ordinary.txt");
    fs::write(&wrong, "not a folder or archive").unwrap();
    let pair = vec![roots[0].clone(), roots[2].clone()];

    for answer in [None, Some(wrong.clone()), Some(roots[1].clone())] {
        let h = Harness::new(cx);
        let (pages, inbox) = async_channel::bounded(1);
        let (complete, result) = async_channel::bounded(1);
        let old = h.update(cx, |view, window, cx| {
            view.home
                .assign(
                    None,
                    pair.iter()
                        .cloned()
                        .map(|path| Choice {
                            path,
                            kind: Kind::Directory,
                        })
                        .collect(),
                    &Default::default(),
                )
                .unwrap();
            let store = view.folders.clone();
            let summary = store.open(pair.clone(), Default::default()).unwrap();
            let work = cx.background_spawn(async move { result.recv().await.unwrap() });
            view.observe_open(
                Opening::new(Some(OpenOrigin::Composer(view.home.epoch))),
                inbox,
                work,
                window,
                cx,
            );
            view.pick_home(PathPicker::Folders(Some(MIDDLE)), window, cx);
            assert!(!view.opening.as_ref().unwrap().cancelled());
            PendingFolder {
                children: None,
                store,
                summary: Some(summary),
            }
        });
        assert!(cx.did_prompt_for_paths());
        let at = old.summary.as_ref().unwrap().revision();
        drop(pages);
        assert!(
            complete
                .try_send(Ok((
                    OpenRequest::new(pair.clone(), OpenMode::Folder),
                    Loaded::Folder(old)
                )))
                .is_ok()
        );
        h.render(cx);
        h.update(cx, |view, _, _| {
            assert!(view.picker && view.tabs.is_empty());
            assert!(view.folders.flat(at, 0, false).is_ok());
        });

        cx.simulate_path_prompt_response(|_| answer.clone().map(|path| vec![path]));
        h.render(cx);
        h.update(cx, |view, _, cx| {
            let [tab] = view.tabs.as_slice() else {
                panic!("expected exactly one folder comparison");
            };
            let TabView::Folder(folder) = &tab.view else {
                panic!("expected a folder view");
            };
            assert!(view.opening.is_none() && view.queue.is_empty());
            let (_, inputs) = tab.saved_comparison(cx).unwrap();
            let inputs: Vec<_> = inputs.into_iter().map(PathBuf::from).collect();
            if answer.as_ref() == Some(&roots[1]) {
                assert_eq!(inputs, roots);
                assert!(view.folders.flat(at, 0, false).is_err());
                assert_eq!(view.active, Some(tab.id));
            } else {
                assert_eq!(inputs, pair);
                assert_eq!(folder.read(cx).revision(), at);
                if answer.is_some() {
                    assert_eq!(
                        view.home.error,
                        Some(super::family_required(Family::Directories))
                    );
                    assert!(view.active.is_none());
                    assert_eq!(view.reusable_home_tab(cx), Some(tab.id));
                } else {
                    assert!(view.home.error.is_none());
                    assert_eq!(view.active, Some(tab.id));
                }
            }
        });
    }
}

#[gpui_test_core::test]
fn a_third_folder_added_during_the_pair_scan_replaces_the_pending_open(cx: &mut TestAppContext) {
    use super::{Choice, Kind, OpenOrigin};
    use crate::workbench::{Opening, tests::folder_preview};

    let tmp = tempfile::tempdir().unwrap();
    let roots = ["左", "中", "右"].map(|name| tmp.path().join(name));
    for path in &roots {
        fs::create_dir(path).unwrap();
    }
    let h = Harness::new(cx);
    let (pages, inbox) = async_channel::bounded(1);
    let (complete, result) = async_channel::bounded(1);
    h.update(cx, |view, window, cx| {
        view.home
            .assign(
                None,
                [roots[0].clone(), roots[2].clone()]
                    .into_iter()
                    .map(|path| Choice {
                        path,
                        kind: Kind::Directory,
                    })
                    .collect(),
                &Default::default(),
            )
            .unwrap();
        let work = cx.background_spawn(async move { result.recv().await.unwrap() });
        view.observe_open(
            Opening::new(Some(OpenOrigin::Composer(view.home.epoch))),
            inbox,
            work,
            window,
            cx,
        );
    });
    pages
        .try_send(folder_preview(
            vec![roots[0].clone(), roots[2].clone()],
            ccmp_service::FolderRootListing {
                complete: true,
                observed: 0,
                rows: vec![],
            },
        ))
        .unwrap();
    h.render(cx);
    h.update(cx, |view, window, cx| {
        let (_, _, list_bounds) = view.visible_opening_list(cx).unwrap().drawn_rows();
        let [left, middle, right] = view.home.bounds.get().map(Option::unwrap);
        assert!(left.right() < middle.left() && middle.right() < right.left());
        assert!(list_bounds.top() > middle.bottom());
        let prefs = ccmp_config::native::FolderPreferences {
            shallow: true,
            ..Default::default()
        };
        view.apply_folder_preferences(&prefs, true, window, cx);
        assert!(view.opening.as_ref().unwrap().restart_folder);
        view.pick_home(PathPicker::Folders(Some(MIDDLE)), window, cx);
        assert!(view.opening.as_ref().unwrap().cancelled());
        assert!(view.opening.as_ref().unwrap().restart_folder);
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![roots[1].clone()])
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(view.tabs.is_empty() && !view.home.busy());
        assert!(!view.opening.as_ref().unwrap().restart_folder);
    });
    drop(pages);
    complete
        .try_send(Err("superseded pair scan".into()))
        .unwrap();
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let [tab] = view.tabs.as_slice() else {
            panic!("only the newest selection should open");
        };
        assert_eq!(view.active, Some(tab.id));
        assert!(view.home.error.is_none() && view.error.is_none());
        let (kind, inputs) = tab.saved_comparison(cx).unwrap();
        assert_eq!(kind, "Folder");
        assert_eq!(inputs.iter().map(PathBuf::from).collect::<Vec<_>>(), roots);
    });
}

#[gpui_test_core::test]
fn recent_open_supersedes_pending_home_drops_even_if_the_recent_file_is_gone(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let [left, right, draft, saved] =
        ["left.txt", "right.txt", "draft.txt", "pending.meldcmp"].map(|name| tmp.path().join(name));
    for path in [&left, &right, &draft] {
        fs::write(path, "text").unwrap();
    }
    h.update(cx, |view, window, cx| {
        view.enqueue(
            [super::OpenRequest::new(
                vec![left.clone(), right.clone()],
                OpenMode::Text,
            )],
            window,
            cx,
        );
    });
    h.render(cx);
    fs::remove_file(&right).unwrap();
    ccmp_config::write_saved_comparison(
        &saved,
        "File",
        &[left.display().to_string(), draft.display().to_string()],
    )
    .unwrap();
    h.update(cx, |view, window, cx| {
        view.select(None, window, cx);
        view.assign_home(Some(LEFT), vec![draft.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        view.assign_home(None, vec![saved], window, cx);
        view.assign_home(Some(RIGHT), vec![left], window, cx);
        assert!(view.home.busy());
        view.open_recent(view.recent[0].clone(), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(view.active.is_none() && view.opening.is_none() && !view.home.busy());
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(view.recent.len(), 1);
        assert!(view.home.error.is_some());
        assert_eq!(paths(&view.home), [Some(draft), None, None]);
    });
}

#[gpui_test_core::test]
fn blank_launch_follows_queued_opens_and_clears_home_without_losing_a_draft(
    cx: &mut TestAppContext,
) {
    use super::OpenRequest;

    let h = Harness::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let files = ["left.txt", "right.txt", "later.txt"].map(|name| dir.path().join(name));
    for (path, text) in files.iter().zip(["left", "right", "later"]) {
        fs::write(path, text).unwrap();
    }
    let first = h.open(cx, OpenRequest::new(files[..2].to_vec(), OpenMode::Text));
    let blank = || ccmp_config::build_launch_spec([String::from("@blank")]);
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |text, cx| {
            text.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
                editor.replace("草稿🧪 ", window, cx);
            });
        });
        view.start_comparison(OpenMode::Text, None, window, cx);
        view.assign_home(Some(MIDDLE), vec![files[1].clone()], window, cx);
    });
    h.render(cx);
    let second = ccmp_config::build_launch_spec([
        files[0].display().to_string(),
        files[2].display().to_string(),
    ]);
    h.update(cx, |view, window, cx| {
        assert_eq!(paths(&view.home), [None, Some(files[1].clone()), None]);
        assert!(view.tabs[0].dirty(cx));
        view.apply_launch(second, window, cx);
        assert!(view.opening.is_some());
        view.apply_launch(blank(), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.opening.is_none() && view.queue.is_empty());
        assert_eq!(view.active, None);
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(view.tabs[0].id, first);
        let original = view.tabs[0].text().unwrap().read(cx);
        assert!(original.has_unsaved(cx));
        assert_eq!(
            original.pane(Side::Left).editor.read(cx).text(),
            "草稿🧪 left"
        );
        assert_eq!(view.home.mode, OpenMode::Auto);
        assert_eq!(paths(&view.home), [None, None, None]);
        view.assign_home(Some(RIGHT), vec![files[0].clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.home.slot(RIGHT).is_some());
        view.pick_home(PathPicker::Files(Some(LEFT)), window, cx);
        view.apply_launch(blank(), window, cx);
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| Some(vec![files[1].clone()]));
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.active, None);
        assert_eq!(paths(&view.home), [None, None, None]);
        assert!(!view.home.busy() && !view.picker && view.home.error.is_none());
    });
    assert_eq!(fs::read(&files[0]).unwrap(), b"left");
}

#[gpui_test_core::test]
fn image_picker_follows_the_active_mode_and_target_slot(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let photo = tmp.path().join("图像.TiFf");
    fs::write(&photo, []).unwrap(); // The composer only classifies the extension.
    for (mode, target, images) in [
        (OpenMode::Auto, Some(RIGHT), true),
        (OpenMode::Auto, Some(MIDDLE), false),
        (OpenMode::Hex, Some(RIGHT), false),
        (OpenMode::Image, None, true),
    ] {
        h.update(cx, |view, window, cx| {
            view.start_comparison(mode, None, window, cx);
            view.assign_home(Some(MIDDLE), vec![photo.clone()], window, cx);
        });
        h.render(cx);
        h.update(cx, |view, window, cx| {
            view.pick_home(PathPicker::Files(target), window, cx);
        });
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.files && !options.directories);
            assert_eq!(options.multiple, target.is_none());
            let title = if images {
                tr!("选择要比较的图片", "Choose images to compare")
            } else {
                tr!("选择文件或归档", "Choose files or archives")
            };
            assert_eq!(options.prompt.as_deref(), Some(title));
            None
        });
        h.render(cx);
        h.update(cx, |view, _, _| {
            assert!(!view.picker);
            assert_eq!(view.home.slot(MIDDLE).unwrap().path, photo);
        });
    }
    let archive = tmp.path().join("候选.zip");
    fs::write(&archive, b"PK\x03\x04").unwrap();
    h.update(cx, |view, window, cx| {
        view.start_comparison(OpenMode::Hex, None, window, cx);
        view.assign_home(Some(MIDDLE), vec![photo.clone()], window, cx);
        view.assign_home(Some(RIGHT), vec![archive.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(matches!(view.tabs.as_slice(), [tab] if matches!(tab.view, TabView::Hex(_))));
        assert_eq!(view.recent[0].paths, [photo, archive]);
        assert_eq!(view.recent[0].mode, OpenMode::Hex);
    });
}

#[gpui_test_core::test]
fn explicit_merge_reads_recognized_extensions_in_slot_order(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let inputs = ["local.png", "result.meldcmp", "remote.zip"].map(|name| tmp.path().join(name));
    for (path, content) in inputs.iter().zip(["本地", "结果", "远端"]) {
        fs::write(path, content).unwrap();
    }
    h.update(cx, |view, window, cx| {
        view.start_comparison(OpenMode::Merge, None, window, cx);
        view.assign_home(Some(MIDDLE), vec![inputs[MIDDLE].clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.tabs.is_empty() && view.home.error.is_none());
        view.assign_home(None, vec![inputs[LEFT].clone(), inputs[RIGHT].clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let [tab] = view.tabs.as_slice() else { panic!("expected one merge tab") };
        let merge = tab.text().unwrap().read(cx);
        assert!(merge.merge.is_some());
        for (side, content) in [(Side::Left, "本地"), (Side::Result, "结果"), (Side::Right, "远端")] {
            assert_eq!(merge.pane(side).editor.read(cx).text(), content);
        }
    });
}

#[gpui_test_core::test]
fn explicit_file_modes_read_saved_comparisons_and_mislabeled_files_as_data(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let manifest = tmp.path().join("sample.meldcmp");
    fs::write(&manifest, "原始配置").unwrap();
    for (mode, name) in [(OpenMode::Text, "sample.png"), (OpenMode::Hex, "sample.zip")] {
        let other = tmp.path().join(name);
        fs::write(&other, "另一文件").unwrap();
        h.update(cx, |view, window, cx| {
            view.start_comparison(mode, None, window, cx);
            view.assign_home(Some(MIDDLE), vec![manifest.clone()], window, cx);
            view.assign_home(Some(RIGHT), vec![other.clone()], window, cx);
        });
        h.render(cx);
        h.update(cx, |view, _, cx| {
            let tab = view.tabs.iter().find(|tab| Some(tab.id) == view.active).unwrap();
            match (&tab.view, mode) {
                (TabView::Text(editor), OpenMode::Text) => {
                    assert_eq!(editor.read(cx).pane(Side::Left).committed.to_string(), "原始配置");
                    assert_eq!(editor.read(cx).pane(Side::Right).committed.to_string(), "另一文件");
                }
                (TabView::Hex(_), OpenMode::Hex) => {}
                _ => panic!("explicit file mode was lost"),
            }
            assert_eq!(view.recent[0].paths, [manifest.clone(), other]);
        });
    }
}

#[gpui_test_core::test]
fn automatic_image_intake_preserves_the_first_slot_and_rejects_mixed_or_extra_inputs(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let photos = [".PnG", "第二张.png", "第三张.png"].map(|name| temp.path().join(name));
    for path in &photos {
        image::RgbaImage::from_pixel(2, 2, image::Rgba([90, 120, 150, 255]))
            .save_with_format(path, image::ImageFormat::Png)
            .unwrap();
    }
    let text = temp.path().join("说明.txt");
    fs::write(&text, "plain text").unwrap();

    h.update(cx, |view, window, cx| {
        view.assign_home(None, photos.to_vec(), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.tabs.is_empty() && view.home.error.is_some());
        assert_eq!(paths(&view.home), [None, None, None]);
        view.assign_home(Some(MIDDLE), vec![photos[0].clone()], window, cx);
    });
    h.render(cx);
    let right = h.update(cx, |view, window, cx| {
        assert!(!view.home.picker_types(None).folders);
        view.pick_home(PathPicker::Folders(Some(RIGHT)), window, cx);
        view.home.bounds.get()[RIGHT].unwrap().center()
    });
    assert!(!cx.did_prompt_for_paths());
    h.drop_paths(cx, vec![text], right);
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.tabs.is_empty() && view.home.error.is_some());
        assert_eq!(paths(&view.home), [None, Some(photos[0].clone()), None]);
        view.assign_home(None, photos[1..].to_vec(), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.home.error.is_some());
        assert_eq!(paths(&view.home), [None, Some(photos[0].clone()), None]);
        view.pick_home(PathPicker::Files(Some(RIGHT)), window, cx);
    });
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        assert_eq!(
            options.prompt.as_deref(),
            Some(tr!("选择要比较的图片", "Choose images to compare"))
        );
        Some(vec![photos[1].clone()])
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(matches!(view.tabs.as_slice(), [tab] if matches!(tab.view, TabView::Image(_))));
        assert_eq!(view.recent[0].paths, photos[..2]);
        assert!(view.home.error.is_none());
    });
}

#[gpui_test_core::test]
fn saved_comparisons_and_single_workspace_drops_open_the_expected_views(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let [left, right, saved, archive] =
        ["甲.txt", "乙.txt", ".MELDCMP", "single.zip"].map(|name| root.join(name));
    fs::write(&left, "one\n").unwrap();
    fs::write(&right, "two\n").unwrap();
    fs::write(&archive, b"not opened as a file").unwrap();
    ccmp_config::write_saved_comparison(
        &saved,
        "File",
        &[left.display().to_string(), right.display().to_string()],
    )
    .unwrap();
    h.update(cx, |view, window, cx| {
        view.pick_home(PathPicker::Files(None), window, cx)
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && options.multiple);
        Some(vec![left.clone()])
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        view.assign_home(Some(RIGHT), vec![right.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        let pair = view.active.expect("the two files opened automatically");
        view.resume_home_pair(pair, window, cx);
        view.assign_home(None, vec![saved.clone(), right.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.home.error.is_some());
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(
            view.home.request().unwrap().paths,
            [left.clone(), right.clone()]
        );
        view.assign_home(Some(LEFT), vec![saved], window, cx);
    });
    h.render(cx);
    let (state, kind) = h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let (kind, inputs) = view.tabs[1].saved_comparison(cx).unwrap();
        assert_eq!(
            inputs.iter().map(PathBuf::from).collect::<Vec<_>>(),
            [left.clone(), right.clone()]
        );
        (view.state.clone(), kind)
    });
    h.update(cx, |view, window, cx| view.save_comparison(window, cx));
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(!view.picker && view.error.is_none() && view.info.is_none());
        assert!(view.active.is_some());
        view.save_comparison(window, cx);
    });
    cx.simulate_new_path_selection(|_| Some(left.clone()));
    h.render(cx);
    h.update(cx, |view, _, _| assert!(view.error.is_some()));
    assert_eq!(fs::read_to_string(&left).unwrap(), "one\n");
    assert!(
        export_comparison(
            &state,
            &archive,
            "File",
            &[archive.display().to_string()],
            None,
            &[],
            &[],
        )
        .is_err()
    );
    assert_eq!(fs::read(&archive).unwrap(), b"not opened as a file");
    let exported = root.join("round trip.meldcmp");
    h.update(cx, |view, window, cx| view.save_comparison(window, cx));
    cx.simulate_new_path_selection(|_| Some(exported.clone()));
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(view.error.is_none());
        assert!(view.info.as_ref().unwrap().contains("round trip.meldcmp"));
    });
    let saved_again = ccmp_config::read_saved_comparison(&exported).unwrap();
    assert_eq!(saved_again.kind, kind);
    assert_eq!(
        saved_again
            .paths
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>(),
        [left.clone(), right.clone()]
    );
    let center = point(px(470.), px(280.));
    h.drop_paths(cx, vec![left.clone()], center);
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 3);
        assert_eq!(
            view.tabs[2]
                .saved_comparison(cx)
                .unwrap()
                .1
                .into_iter()
                .map(PathBuf::from)
                .collect::<Vec<_>>(),
            [left.clone(), left.clone()]
        );
    });
    h.drop_paths(cx, vec![archive.clone()], center);
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.tabs.len(), 3);
        assert!(view.error.is_some());
    });
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    h.drop_paths(cx, vec![root.to_owned()], center);
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(matches!(&view.tabs[3].view, TabView::Repository(_)));
        view.select(None, window, cx);
        assert_eq!(view.home.request().unwrap().paths, [left, right]);
        view.home.clear();
        view.open_paths(vec![root.to_owned(), archive], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.home.error,
            Some(super::family_required(Family::Directories))
        );
        assert_eq!(paths(&view.home), [None, None, None]);
    });
}

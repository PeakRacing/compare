use std::{fs, path::PathBuf, sync::Arc};

use ccmp_config::native::{
    ComparePreferences, FolderPreferences, NativeLanguage, NativeTheme, RecentKind, SettingsFile,
};
use ccmp_service::SaveError;
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, Context, Entity, ExternalPaths, FileDropEvent, Pixels,
    PlatformInput, Point, TestAppContext, Window, WindowBounds, WindowOptions, point, px, size,
};

use crate::{SaveProblem, Side};

use super::pair_format::PairFormat;
use super::preferences::{PreferencesChanged, SettingsState};
use super::{
    CloseTarget, FolderOpen, FolderOpenProgress, OpenMode, OpenRequest, Opening, TabView,
    Workbench, bind_keys,
};

pub(super) fn folder_preview(
    roots: Vec<PathBuf>,
    page: ccmp_service::FolderRootListing,
) -> FolderOpenProgress {
    FolderOpenProgress {
        folder: Arc::new(FolderOpen {
            request: OpenRequest::new(roots, OpenMode::Folder),
            options: Default::default(),
        }),
        page: Some(page),
    }
}

#[gpui_test_core::test]
#[ignore = "requires the real folder-scan-perf.py fixtures"]
fn benchmark_folder_first_page(cx: &mut TestAppContext) {
    use std::time::Instant;
    let fixtures = PathBuf::from(
        std::env::var_os("CCMP_FOLDER_BENCH_FIXTURES")
            .expect("set CCMP_FOLDER_BENCH_FIXTURES to the folder-scan-perf.py fixtures"),
    );
    for count in [10_000usize, 100_000] {
        let roots = ["left", "right"].map(|side| fixtures.join(format!("folder-{count}-{side}")));
        for sample in 0..6 {
            let h = Harness::new(cx);
            h.render(cx);
            let (pages, inbox) = async_channel::bounded(1);
            let (worker_pages, worker_inbox) = async_channel::bounded(2);
            let (done, result) = async_channel::bounded(1);
            let (state, folders, cancel) = h.update(cx, |view, window, cx| {
                let work = cx.background_spawn(async move { result.recv().await.unwrap() });
                let opening = Opening::new(None);
                let cancel = opening.cancel.clone();
                view.observe_open(opening, inbox, work, window, cx);
                (view.state.clone(), view.folders.clone(), cancel)
            });
            // Use an OS worker: the GPUI test executor normally runs work and
            // drawing on the same thread, hiding all intermediate frames.
            let mut request = OpenRequest::new(roots.to_vec(), OpenMode::Auto);
            let start = Instant::now();
            let worker = std::thread::spawn(move || {
                let loaded = super::load(
                    state,
                    folders,
                    &mut request,
                    Default::default(),
                    &cancel,
                    worker_pages,
                )
                .unwrap();
                let super::Loaded::Folder(folder) = &loaded else {
                    panic!("expected folder")
                };
                let summary = folder.summary.as_ref().unwrap();
                assert!(summary.problems.is_empty());
                assert_eq!(summary.counts.files, count as u64);
                assert_eq!(summary.counts.modified, count as u64 / 200);
                let timings = summary.timings.clone();
                (request, loaded, start.elapsed(), timings)
            });
            let first = loop {
                let update = worker_inbox.recv_blocking().expect("root listing");
                if update.page.is_some() {
                    break update;
                }
            };
            let listed = start.elapsed();
            let first_page = first.page.as_ref().unwrap();
            let shown = first_page.rows.len();
            assert_eq!(shown, (count / 200).min(ccmp_service::FOLDER_PAGE_SIZE));
            assert_eq!(first_page.observed, count / 200);
            pages.try_send(first).unwrap();
            h.render(cx);
            let drawn = start.elapsed();
            h.update(cx, |view, _, cx| {
                let (n, _, bounds) = view.visible_opening_list(cx).unwrap().drawn_rows();
                assert_eq!(n, shown);
                assert!(bounds.size.height > px(0.));
            });
            let confirmed = worker_inbox
                .recv_blocking()
                .expect("completed root entries");
            let confirmed_page = confirmed.page.as_ref().unwrap();
            let confirmed_rows = confirmed_page
                .rows
                .iter()
                .filter(|row| row.states[0].is_some())
                .count();
            assert!(confirmed_rows > 0 && confirmed_rows < shown);
            assert!(
                confirmed_page
                    .rows
                    .iter()
                    .filter_map(|row| row.states[0])
                    .all(|state| state == ccmp_service::FolderFileState::Modified)
            );
            pages.try_send(confirmed).unwrap();
            h.render(cx);
            let confirmed_draw = start.elapsed();
            h.update(cx, |view, _, cx| {
                assert_eq!(
                    view.visible_opening_list(cx).unwrap().confirmed_rows(),
                    confirmed_rows
                )
            });
            let mut finished_rows = confirmed_rows;
            while let Ok(update) = worker_inbox.recv_blocking() {
                pages.try_send(update).unwrap();
                h.render(cx);
                h.update(cx, |view, _, cx| {
                    let ready = view.visible_opening_list(cx).unwrap().confirmed_rows();
                    assert!(ready > finished_rows && ready <= shown);
                    finished_rows = ready;
                });
            }
            assert!(finished_rows > confirmed_rows);
            drop(pages);
            let (request, loaded, service, timings) = worker.join().unwrap();
            assert!(
                drawn < confirmed_draw && confirmed_draw < service,
                "root list must have been drawn while the worker was scanning"
            );
            // Wake the GPUI test scheduler only from its owning thread.
            assert!(done.try_send(Ok((request, loaded))).is_ok());
            h.render(cx);
            let completed = start.elapsed();
            h.update(cx, |view, window, _| {
                assert!(view.opening_list.is_none() && matches!(view.tabs.as_slice(), [tab] if matches!(&tab.view, TabView::Folder(_))));
                window.remove_window();
            });
            println!(
                "folder_progress files={count} sample={sample} page={shown} listed_us={} first_draw_us={} confirmed_rows={confirmed_rows} confirmed_draw_us={} last_preview_rows={finished_rows} complete_service_us={} complete_draw_us={} walk_us={} build_us={} compare_us={} index_us={}",
                listed.as_micros(),
                drawn.as_micros(),
                confirmed_draw.as_micros(),
                service.as_micros(),
                completed.as_micros(),
                timings.walk.as_micros(),
                timings.build.as_micros(),
                timings.compare.as_micros(),
                timings.index.as_micros()
            );
        }
    }
}

#[gpui_test_core::test]
fn provisional_folder_page_disappears_on_navigation_and_late_errors_keep_the_draft(
    cx: &mut TestAppContext,
) {
    use super::OpenOrigin;
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["a.txt", "b.txt"].map(|name| tmp.path().join(name));
    for path in &paths {
        fs::write(path, "disk").unwrap();
    }
    let existing = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto));
    h.edit(cx, existing, Side::Left, "draft");
    h.update(cx, |view, window, cx| view.select(None, window, cx));

    let (pages, inbox) = async_channel::bounded(1);
    let (finish, result) = async_channel::bounded(1);
    h.update(cx, |view, window, cx| {
        let work = cx.background_spawn(async move { result.recv().await.unwrap() });
        view.observe_open(
            Opening::new(Some(OpenOrigin::Home(view.home.epoch))),
            inbox,
            work,
            window,
            cx,
        );
    });
    pages
        .try_send(folder_preview(
            vec![tmp.path().join("left"), tmp.path().join("right")],
            ccmp_service::FolderRootListing {
                complete: true,
                observed: 1,
                rows: vec![ccmp_service::FolderRootListingRow {
                    entries: [
                        Some(("源码".into(), ccmp_service::FolderEntryKind::Directory)),
                        None,
                        None,
                    ],
                    states: [None; 3],
                }],
            },
        ))
        .unwrap();
    h.render(cx);
    h.update(cx, |view, window, cx| {
        let (rows, total, bounds) = view.visible_opening_list(cx).unwrap().drawn_rows();
        assert_eq!((rows, total), (1, 1));
        assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
        assert!(view.opening.is_some() && view.active.is_none() && view.tabs.len() == 1);
        view.select(Some(existing), window, cx);
        assert!(view.opening.as_ref().unwrap().cancelled());
        assert!(view.visible_opening_list(cx).is_none());
    });
    drop(pages);
    finish.try_send(Err("stale scan".into())).unwrap();
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert!(view.opening.is_none() && view.opening_list.is_none());
        assert!(view.home.error.is_none() && view.error.is_none());
        assert!(view.active == Some(existing) && view.tabs[0].dirty(cx));
    });
    assert_eq!(fs::read(&paths[0]).unwrap(), b"disk");
}

#[gpui_test_core::test]
fn cancelling_open_from_the_toolbar_drops_a_late_scan_and_opens_the_next_comparison(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Modifiers, VisualTestContext};

    let h = Harness::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let roots = ["left", "right"].map(|side| temp.path().join(side));
    let paths: Vec<_> = roots.iter().map(|root| root.join("file.txt")).collect();
    for (root, path) in roots.iter().zip(&paths) {
        fs::create_dir(root).unwrap();
        fs::write(path, "sample").unwrap();
    }
    let store = h.update(cx, |view, _, _| view.folders.clone());
    let summary = store.open(roots.to_vec(), Default::default()).unwrap();
    let revision = summary.revision();
    let (pages, inbox) = async_channel::bounded(1);
    let (finish, result) = async_channel::bounded(1);
    h.update(cx, |view, window, cx| {
        let work = cx.background_spawn(async move { result.recv().await.unwrap() });
        view.observe_open(Opening::new(None), inbox, work, window, cx);
        view.enqueue([OpenRequest::new(paths, OpenMode::Auto)], window, cx);
    });
    h.render(cx);
    let button = h.update(cx, |view, _, _| view.chrome_bounds[5].get());
    assert!(button.size.width >= px(24.));
    let mut visual = VisualTestContext::from_window(h.window, cx);
    visual.simulate_click(button.center(), Modifiers::default());
    h.update(cx, |view, _, _| {
        assert!(view.opening.as_ref().unwrap().cancelled())
    });
    drop(pages);
    assert!(
        finish
            .try_send(Ok((
                OpenRequest::new(roots.to_vec(), OpenMode::Folder),
                super::Loaded::Folder(super::PendingFolder {
                    children: None,
                    store: store.clone(),
                    summary: Some(summary),
                }),
            )))
            .is_ok()
    );
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(view.opening.is_none() && view.queue.is_empty());
        assert!(view.opening_list.is_none() && view.error.is_none());
        assert!(matches!(view.tabs.as_slice(), [tab] if matches!(tab.view, TabView::Text(_))));
    });
    assert!(store.children(revision, 0, 0).is_err());
}

#[gpui_test_core::test]
fn recent_menu_reopens_the_tenth_record_with_its_decoder(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, VisualTestContext};

    let dir = tempfile::tempdir().unwrap();
    let right = dir.path().join("right.txt");
    fs::write(&right, b"right").unwrap();
    let mut settings = SettingsState::load(None);
    for i in 0..ccmp_config::native::RECENT_LIMIT {
        let left = dir.path().join(format!("{i}.txt"));
        fs::write(&left, [0xd6, 0xd0]).unwrap();
        settings.data.remember(ccmp_config::native::RecentComparison {
            kind: RecentKind::Text,
            paths: vec![left, right.clone()],
            encodings: vec![Some("EUC-CN".into()), None],
            labels: vec![],
            auto_detect: false,
        });
    }
    let h = Harness::with_settings(cx, settings);
    h.render(cx);
    let trigger = h.update(cx, |view, _, _| view.chrome_bounds[7].get());
    assert!(trigger.size.width > px(0.));
    VisualTestContext::from_window(h.window, cx).simulate_click(trigger.center(), Modifiers::default());
    h.render(cx);
    cx.simulate_keystrokes(h.window, "down down down down down down down down down down enter");
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let pair = view.tabs[0].text().unwrap().read(cx);
        let pane = pair.pane(Side::Left);
        assert_eq!(pane.doc.as_ref().unwrap().name, "0.txt");
        assert_eq!(pane.editor.read(cx).text(), "中");
        assert_eq!(crate::DECODERS[pane.decoder], "EUC-CN");
        assert_eq!(view.recent[0].paths[0], dir.path().join("0.txt"));
    });
}

#[gpui_test_core::test]
fn a_recent_pair_can_add_a_third_input_with_its_decoders_locks_and_draft(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let [left, result, right] = ["left.txt", "result.txt", "right.txt"].map(|name| tmp.path().join(name));
    fs::write(&left, "left").unwrap();
    fs::write(&result, "result").unwrap();
    fs::write(&right, [0xd6, 0xd0, 0xce, 0xc4]).unwrap();
    let mut request = OpenRequest::new(vec![left.clone(), right.clone()], OpenMode::Text);
    request.decoders[1] = crate::DECODERS.iter().position(|item| *item == "GB2312").unwrap();
    request.access[1].readonly = true;
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| view.open_recent(request, window, cx));
    h.render(cx);
    let id = h.update(cx, |view, _, _| view.active.unwrap());
    h.edit(cx, id, Side::Left, "草稿");
    h.update(cx, |view, window, cx| {
        view.resume_home_pair(id, window, cx);
        assert!(view.active.is_none());
        view.assign_home(Some(1), vec![result], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let [original, added] = view.tabs.as_slice() else { panic!("expected both comparisons") };
        assert_eq!(original.id, id);
        assert_eq!(original.text().unwrap().read(cx).pane(Side::Left).editor.read(cx).text(), "草稿left");
        let merge = added.text().unwrap().read(cx);
        assert!(merge.merge.is_some());
        let remote = merge.pane(Side::Right);
        assert_eq!(remote.editor.read(cx).text(), "中文");
        assert_eq!(crate::DECODERS[remote.decoder], "GB2312");
        assert!(remote.doc.as_ref().unwrap().readonly);
        assert_eq!(fs::read(&left).unwrap(), b"left");
    });
}

#[gpui_test_core::test]
fn reopening_folders_from_the_cli_preserves_the_original_slot_order(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let [left, middle, right] = ["left", "middle", "right"].map(|name| tmp.path().join(name));
    for root in [&left, &middle, &right] {
        fs::create_dir(root).unwrap();
    }
    let h = Harness::new(cx);
    for (slot, path) in [(2, &right), (1, &middle)] {
        h.update(cx, |view, window, cx| view.assign_home(Some(slot), vec![path.clone()], window, cx));
        h.render(cx);
    }
    let original = h.update(cx, |view, _, _| view.active.unwrap());
    let mut launch = ccmp_config::build_launch_spec(["middle", "right"].map(str::to_owned));
    launch.resolve_relative_to(tmp.path());
    h.update(cx, |view, window, cx| view.apply_launch(launch, window, cx));
    h.render(cx);
    h.update(cx, |view, window, cx| {
        let reopened = view.active.unwrap();
        assert_ne!(original, reopened);
        view.resume_home_pair(reopened, window, cx);
        assert!(view.active.is_none());
        view.assign_home(Some(0), vec![left.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let tab = view.tabs.iter().find(|tab| Some(tab.id) == view.active).unwrap();
        let TabView::Folder(folder) = &tab.view else { panic!("expected directory comparison") };
        let roots: Vec<_> = folder.read(cx).roots().iter().map(std::path::Path::new).collect();
        assert_eq!(roots, [left.as_path(), middle.as_path(), right.as_path()]);
        assert!(!view.can_resume_home_pair(tab, cx));
    });
}

#[gpui_test_core::test]
fn adding_a_third_input_uses_the_same_composer_and_keeps_the_pair_draft(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, VisualTestContext};

    let tmp = tempfile::tempdir().unwrap();
    let [left, result, right] =
        ["left.txt", "result.txt", "right.txt"].map(|name| tmp.path().join(name));
    for (path, contents) in [
        (&left, "left\n"),
        (&result, "result\n"),
        (&right, "right\n"),
    ] {
        fs::write(path, contents).unwrap();
    }
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::English, window, cx)
    });
    h.update(cx, |view, window, cx| {
        view.assign_home(Some(2), vec![right.clone()], window, cx);
        view.assign_home(Some(0), vec![left.clone()], window, cx);
    });
    h.render(cx);
    let first = h.update(cx, |view, _, _| view.active.unwrap());
    h.edit(cx, first, Side::Left, "草稿🧪 ");
    let first_editor = h.update(cx, |view, _, cx| {
        view.tabs[0]
            .text()
            .unwrap()
            .read(cx)
            .pane(Side::Left)
            .editor
            .clone()
    });

    let click = |cx: &mut TestAppContext, open_new: bool| {
        let at = h.update(cx, |view, window, _| {
            let bounds = if open_new {
                view.chrome_bounds[4].get()
            } else {
                let bounds = view.add_input_bounds.get();
                assert!(bounds.right() <= view.chrome_bounds[0].get().left());
                bounds
            };
            assert!(bounds.left() >= px(0.) && bounds.right() <= window.viewport_size().width);
            assert!(bounds.size.width >= px(24.));
            bounds.center()
        });
        let mut visual = VisualTestContext::from_window(h.window, cx);
        visual.simulate_click(at, Modifiers::default());
        h.render(cx);
    };
    click(cx, false);
    h.update(cx, |view, window, cx| {
        assert!(view.active.is_none() && view.tabs.len() == 1);
        assert!(view.tabs[0].dirty(cx));
        view.assign_home(Some(1), vec![result.clone()], window, cx);
    });
    h.render(cx);
    let second = h.update(cx, |view, _, cx| {
        let id = view.active.unwrap();
        assert_ne!(id, first);
        assert_eq!(view.tabs.len(), 2);
        let merge = view.tabs[1].text().unwrap().read(cx);
        assert!(merge.merge.is_some());
        assert_eq!(merge.pane(Side::Result).editor.read(cx).text(), "result\n");
        id
    });
    h.edit(cx, second, Side::Result, "合并草稿 ");
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::Chinese, window, cx)
    });
    h.resize(cx, px(540.), px(600.));
    click(cx, true);
    h.update(cx, |view, window, cx| {
        assert!(view.active.is_none() && view.tabs.len() == 2);
        // The new two-pane form opens two inputs without requesting a result.
        view.assign_home(None, vec![left.clone(), right.clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 3);
        assert_eq!(view.active, Some(view.tabs[2].id));
        assert!(view.tabs[2].text().unwrap().read(cx).merge.is_none());
        assert_eq!(
            view.tabs[1]
                .text()
                .unwrap()
                .read(cx)
                .pane(Side::Result)
                .editor
                .read(cx)
                .text(),
            "合并草稿 result\n"
        );
        let original = view.tabs[0].text().unwrap().read(cx);
        assert_eq!(original.pane(Side::Left).editor, first_editor);
        assert_eq!(first_editor.read(cx).text(), "草稿🧪 left\n");
    });
    click(cx, false);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, None);
        view.select(Some(first), window, cx);
    });
    h.render(cx);
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(first_editor.read(cx).text(), "left\n");
        assert!(view.tabs[1].dirty(cx));
    });
    assert_eq!(fs::read_to_string(left).unwrap(), "left\n");
    assert_eq!(fs::read_to_string(result).unwrap(), "result\n");
}

#[gpui_test_core::test]
fn overflowing_tabs_keep_new_comparison_visible_and_restore_the_selected_draft(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, VisualTestContext};

    let tmp = tempfile::tempdir().unwrap();
    let left = tmp
        .path()
        .join("a-long-source-file-name-for-the-tab-strip.txt");
    fs::write(&left, "left\n").unwrap();
    let h = Harness::new(cx);
    let ids: Vec<_> = (0..7)
        .map(|number| {
            let right = tmp
                .path()
                .join(format!("{number}-另一个比较文件-with-a-long-name.txt"));
            fs::write(&right, "right\n").unwrap();
            h.open(
                cx,
                OpenRequest::new(vec![left.clone(), right], OpenMode::Text),
            )
        })
        .collect();
    for (language, width) in [
        (NativeLanguage::English, 960.),
        (NativeLanguage::Chinese, 540.),
    ] {
        h.update(cx, |view, window, cx| {
            view.set_language(language, window, cx)
        });
        h.resize(cx, px(width), px(600.));
        h.render(cx);
        h.update(cx, |view, _, _| {
            let [save, theme, prefs, help, new, ..] =
                view.chrome_bounds.each_ref().map(|b| b.get());
            for control in [save, theme, prefs, help, new] {
                assert!(control.size.width >= px(24.));
                assert!(control.origin.x >= px(0.) && control.right() <= px(width));
            }
            assert_eq!(save.center().y, help.center().y);
            assert_eq!(theme.center().y, prefs.center().y);
            assert!(help.bottom() < new.top());
            let active = view.tab_scroll.bounds_for_item(ids.len() - 1).unwrap();
            let viewport = view.tab_scroll.bounds();
            let offset = view.tab_scroll.offset().x;
            assert!(active.left() + offset >= viewport.left() - px(1.));
            assert!(
                active.right() + offset <= viewport.right() + px(1.),
                "window: {width}, active: {active:?}, viewport: {viewport:?}, offset: {offset:?}"
            );
        });
    }
    let (theme_button, new_tab, strip, scrolled) = h.update(cx, |view, _, _| {
        assert_eq!(view.active, ids.last().copied());
        assert!(view.tab_scroll.offset().x < px(0.));
        (
            view.chrome_bounds[1].get().center(),
            view.chrome_bounds[4].get().center(),
            view.tab_scroll.bounds().center(),
            view.tab_scroll.offset().x,
        )
    });
    let mut visual = VisualTestContext::from_window(h.window, cx);
    visual.simulate_event(ScrollEvent {
        position: strip,
        delta: ScrollDelta::Pixels(point(px(0.), px(160.))),
        ..Default::default()
    });
    h.render(cx);
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(view.tab_scroll.offset().x > scrolled)
    });
    for theme in [NativeTheme::Light, NativeTheme::Dark, NativeTheme::System] {
        visual.simulate_click(theme_button, Modifiers::default());
        h.render(cx);
        h.update(cx, |view, _, _| assert_eq!(view.settings.data.theme, theme));
    }
    visual.simulate_click(new_tab, Modifiers::default());
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert!(view.active.is_none());
        assert_eq!(view.tabs.len(), ids.len());
    });
    cx.simulate_keystrokes(h.window, "ctrl-tab");
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.active, Some(ids[0]));
        assert_eq!(view.tab_scroll.offset().x, px(0.));
    });
    h.edit(cx, ids[0], Side::Left, "草稿🧪 ");
    cx.simulate_keystrokes(h.window, "ctrl-tab");
    h.render(cx);
    h.update(cx, |view, _, _| assert_eq!(view.active, Some(ids[1])));
    // Select the first tab by clicking the revealed part of the strip.
    let first_tab = h.update(cx, |view, _, _| {
        let bounds = view.tab_scroll.bounds_for_item(0).unwrap();
        point(
            bounds.left() + view.tab_scroll.offset().x + px(25.),
            bounds.center().y,
        )
    });
    visual.simulate_click(first_tab, Modifiers::default());
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.active, Some(ids[0]));
        assert!(view.tabs[0].dirty(cx));
        let workspace = view.tabs[0].text().unwrap().read(cx);
        assert_eq!(
            workspace.pane(Side::Left).editor.read(cx).text(),
            "草稿🧪 left\n"
        );
    });
    assert_eq!(fs::read_to_string(left).unwrap(), "left\n");
}

#[gpui_test_core::test]
fn file_return_reuses_the_last_visited_tab_and_falls_back_after_close(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let [left_dir, right_dir] = ["目录甲", "目录乙"].map(|name| tmp.path().join(name));
    fs::create_dir(&left_dir).unwrap();
    fs::create_dir(&right_dir).unwrap();
    let left = tmp.path().join("a.txt");
    let right = tmp.path().join("b.txt");
    fs::write(&left, "first\n").unwrap();
    fs::write(&right, "second\n").unwrap();
    let h = Harness::new(cx);
    let switch = |cx: &mut TestAppContext, id: usize| {
        h.update(cx, |view, window, cx| view.select(Some(id), window, cx));
        h.render(cx);
    };
    let back = |cx: &mut TestAppContext| {
        cx.simulate_keystrokes(h.window, "alt-shift-home");
        h.render(cx);
        h.update(cx, |view, _, _| view.active)
    };
    let folder_id = h.open(
        cx,
        OpenRequest::new(vec![left_dir, right_dir], OpenMode::Folder),
    );
    let folder = h.update(cx, |view, _, _| {
        let TabView::Folder(folder) = &view.tabs[0].view else {
            panic!("missing folder tab")
        };
        folder.clone()
    });
    assert_eq!(back(cx), None);

    let files = vec![left.clone(), right.clone()];
    let pair_id = h.open(cx, OpenRequest::new(files.clone(), OpenMode::Text));
    let hex_id = h.open(cx, OpenRequest::new(files, OpenMode::Hex));
    switch(cx, pair_id);
    h.edit(cx, pair_id, Side::Left, "修改🧪 ");
    let (workspace, editor, caret) = h.update(cx, |view, _, cx| {
        let pair = view
            .tabs
            .iter()
            .find(|tab| tab.id == pair_id)
            .unwrap()
            .text()
            .unwrap();
        let editor = &pair.read(cx).pane(Side::Left).editor;
        (
            pair.clone(),
            editor.clone(),
            editor.read(cx).selected_range(),
        )
    });
    switch(cx, folder_id);
    assert_eq!(
        back(cx),
        Some(pair_id),
        "last visit wins over creation order"
    );
    h.update(cx, |view, window, cx| {
        let tab = view.tabs.iter().find(|tab| tab.id == pair_id).unwrap();
        assert_eq!(tab.text(), Some(&workspace));
        assert!(tab.dirty(cx));
        assert_eq!(editor.read(cx).selected_range(), caret);
        assert_eq!(editor.read(cx).text(), "修改🧪 first\n");
        workspace.update(cx, |view, cx| {
            view.active = Side::Left;
            view.edit_action(&gpui_kit::component::input::Undo, window, cx);
        });
    });
    h.render(cx);
    h.update(cx, |_, _, cx| {
        assert_eq!(editor.read(cx).text(), "first\n");
        let work = workspace.read(cx);
        let id = work.pane(Side::Left).doc.as_ref().unwrap().doc_id;
        assert_eq!(work.state.text(id).unwrap(), "first\n");
    });
    switch(cx, folder_id);
    h.update(cx, |view, window, cx| {
        view.close(CloseTarget::Tab(pair_id), window, cx)
    });
    h.render(cx);
    assert_eq!(back(cx), Some(hex_id));
    switch(cx, folder_id);
    h.update(cx, |view, window, cx| {
        view.close(CloseTarget::Tab(hex_id), window, cx)
    });
    h.render(cx);
    assert_eq!(back(cx), None);
    h.update(cx, |view, _, _| {
        assert_eq!(view.tabs.len(), 1);
        assert!(matches!(&view.tabs[0].view, TabView::Folder(current) if *current == folder));
    });
    assert_eq!(fs::read(&left).unwrap(), b"first\n");
    assert_eq!(fs::read(&right).unwrap(), b"second\n");
}

#[cfg(windows)]
#[gpui_test_core::test]
fn folder_session_export_reopens_and_saves_the_literal_ntfs_name(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let roots = ["left", "right"].map(|side| temp.path().join(side));
    for (side, root) in roots.iter().enumerate() {
        fs::create_dir(root).unwrap();
        let exact = root.canonicalize().unwrap();
        fs::write(exact.join("same"), "ordinary sibling").unwrap();
        fs::write(exact.join("same."), ["left literal", "right literal"][side]).unwrap();
    }
    let h = Harness::new(cx);
    h.open(cx, OpenRequest::new(roots.to_vec(), OpenMode::Folder));
    cx.simulate_keystrokes(h.window, "end enter");
    h.render(cx);
    let session = temp.path().join("从目录保存.meldcmp");
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 2);
        let text = view.tabs[1].text().unwrap().read(cx);
        assert_eq!(text.pane(Side::Left).editor.read(cx).text(), "left literal");
        view.save_comparison(window, cx);
    });
    cx.simulate_new_path_selection(|_| Some(session.clone()));
    h.render(cx);
    let reopened = h.open(cx, OpenRequest::new(vec![session], OpenMode::Saved));
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 3);
        let text = view.tabs[2].text().unwrap().read(cx);
        assert_eq!(
            text.pane(Side::Right).editor.read(cx).text(),
            "right literal"
        );
    });
    h.edit(cx, reopened, Side::Left, "更新 ");
    h.update(cx, |view, _, cx| {
        let pane = view.tabs[2].text().unwrap().read(cx).pane(Side::Left);
        assert_eq!(pane.editor.read(cx).text(), "更新 left literal");
        assert!(pane.dirty(cx));
    });
    cx.simulate_keystrokes(h.window, "ctrl-s");
    h.render(cx);
    for (i, root) in roots.iter().enumerate() {
        let exact = root.canonicalize().unwrap();
        assert_eq!(fs::read(exact.join("same")).unwrap(), b"ordinary sibling");
        assert_eq!(
            fs::read_to_string(exact.join("same.")).unwrap(),
            ["更新 left literal", "right literal"][i]
        );
    }
}

#[gpui_test_core::test]
fn saved_text_and_merge_restore_manual_decoders_and_redetect_the_automatic_pane(
    cx: &mut TestAppContext,
) {
    use crate::{DECODERS, Side};
    let temp = tempfile::tempdir().unwrap();
    let paths = ["自动.txt", "中文.txt", "远端.txt"].map(|p| temp.path().join(p));
    fs::write(&paths[1], b"\xd6\xd0\xce\xc4").unwrap();
    fs::write(&paths[2], b"\0R\0!").unwrap();
    let index = |name| DECODERS.iter().position(|item| *item == name).unwrap();
    let h = Harness::new(cx);
    for (mode, count, record_ending) in [
        (OpenMode::Text, 2, None),
        (OpenMode::Merge, 3, None),
        (OpenMode::Merge, 3, Some("\r\n")),
        (OpenMode::Text, 2, Some("\r")),
    ] {
        fs::write(&paths[0], "自动").unwrap();
        let mut request = OpenRequest::new(paths[..count].to_vec(), mode);
        request.decoders = [0, index("GB2312"), index("UTF-16BE")];
        let labels = ["本地;\"甲\"", "", "远端🧪"];
        request.labels = labels[..count].iter().map(|s| s.to_string()).collect();
        let original = h.open(cx, request);
        let saved = temp.path().join(format!("{count}-{}.meldcmp", record_ending.is_some()));
        h.update(cx, |view, window, cx| view.save_comparison(window, cx));
        cx.simulate_new_path_selection(|_| Some(saved.clone()));
        h.render(cx);
        if let Some(ending) = record_ending {
            let session = fs::read_to_string(&saved).unwrap();
            let session = session
                .replace("type = Merge", "type: Merge")
                .replace("uris = ", "uris: ")
                .replace(";file://", ";\n    FiLe:")
                .replace('\n', ending);
            fs::write(&saved, format!("\u{feff}{session}")).unwrap();
        }
        let choices = ccmp_config::read_saved_comparison(&saved)
            .unwrap()
            .encodings;
        assert_eq!(
            choices,
            [None, Some("GB2312".into()), Some("UTF-16BE".into())][..count]
        );
        fs::write(&paths[0], b"\xff\xfe\x2d\x4e").unwrap();
        let reopened = if record_ending == Some("\r") {
            // Positional launch (e.g. a file association) must restore the saved
            // text workspace even when its file uses legacy record endings.
            let launch = ccmp_config::build_os_launch_spec([saved.into_os_string()]).unwrap();
            h.update(cx, |view, window, cx| view.apply_launch(launch, window, cx));
            h.render(cx);
            h.update(cx, |view, _, _| view.active.unwrap())
        } else {
            h.open(cx, OpenRequest::new(vec![saved], OpenMode::Saved))
        };
        assert_ne!(original, reopened);
        h.update(cx, |view, _, cx| {
            let ws = view
                .tabs
                .iter()
                .find(|tab| tab.id == reopened)
                .unwrap()
                .text()
                .unwrap()
                .read(cx);
            let expected = ["中", "中文", "R!"];
            for (idx, &side) in ws.sides().iter().enumerate() {
                let doc = ws.pane(side).doc.as_ref().unwrap();
                assert_eq!(fs::canonicalize(&doc.path).unwrap(), paths[idx].canonicalize().unwrap());
                assert_eq!(ws.pane(side).editor.read(cx).text(), expected[idx]);
                assert_eq!(ws.labels[side.index()].as_deref().unwrap_or(""), labels[idx]);
                assert_eq!(
                    ws.pane(side).decoder,
                    [0, index("GB2312"), index("UTF-16BE")][idx]
                );
            }
            assert_eq!(
                ws.pane(Side::Left).doc.as_ref().unwrap().encoding,
                "UTF-16LE"
            );
        });
    }
}

#[gpui_test_core::test]
fn saved_hex_comparison_reopens_plain_text_inputs_in_hex(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let paths = ["左.txt", "右.txt"].map(|name| temp.path().join(name));
    fs::write(&paths[0], "left\n").unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    h.open(cx, OpenRequest::new(paths.into(), OpenMode::Hex));
    let saved = temp.path().join("hex.meldcmp");
    h.update(cx, |view, window, cx| view.save_comparison(window, cx));
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    h.render(cx);
    let ini = fs::read_to_string(&saved).unwrap();
    assert!(ini.contains("\ntype = File\n"));
    let config = ccmp_config::read_saved_comparison(&saved).unwrap();
    assert_eq!(config.file_view, Some(ccmp_config::SavedFileView::Hex));
    let reopened = h.open(cx, OpenRequest::new(vec![saved], OpenMode::Saved));
    h.update(cx, |view, _, _| {
        let tab = view.tabs.iter().find(|tab| tab.id == reopened).unwrap();
        assert!(matches!(tab.view, TabView::Hex(_)));
    });
}

#[gpui_test_core::test]
fn saved_repository_uses_canonical_type_and_an_old_export_still_opens(cx: &mut TestAppContext) {
    use std::io::ErrorKind;
    use std::process::Command;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("仓库 ; 样本");
    fs::create_dir(&root).unwrap();
    let init = match Command::new("git")
        .current_dir(&root)
        .args(["init", "-q"])
        .output()
    {
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        other => other.unwrap(),
    };
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let h = Harness::new(cx);
    h.open(
        cx,
        OpenRequest::new(vec![root.clone()], OpenMode::Repository),
    );
    let exported = temp.path().join("repo.meldcmp");
    h.update(cx, |view, window, cx| view.save_comparison(window, cx));
    cx.simulate_new_path_selection(|_| Some(exported.clone()));
    h.render(cx);
    let saved = fs::read_to_string(&exported).unwrap();
    assert!(saved.contains("\ntype = Version control\n"));
    assert!(saved.contains("%3B"));
    let older = temp.path().join("old-repo.meldcmp");
    fs::write(
        &older,
        format!(
            "\u{feff}{}",
            saved.replace("Version control", "Version Control")
        ),
    )
    .unwrap();
    for file in [exported, older] {
        let reopened = h.open(cx, OpenRequest::new(vec![file], OpenMode::Saved));
        h.update(cx, |view, _, cx| {
            assert!(view.error.is_none());
            let TabView::Repository(repo) = &view
                .tabs
                .iter()
                .find(|tab| tab.id == reopened)
                .unwrap()
                .view
            else {
                panic!("expected a repository tab")
            };
            assert_eq!(
                PathBuf::from(repo.read(cx).root()).canonicalize().unwrap(),
                root.canonicalize().unwrap()
            );
        });
    }
    h.update(cx, |view, _, _| assert_eq!(view.tabs.len(), 3));
}

#[gpui_test_core::test]
fn default_pair_aligns_insertions_and_only_projects_when_needed(cx: &mut TestAppContext) {
    use std::{sync::Arc, time::Duration};

    let tmp = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|name| tmp.path().join(name));
    let inputs = [
        "header\n短🧪\nfooter\n".to_owned(),
        format!("header\n{}\nfooter\n", "很长的文本🧪".repeat(80)),
    ];
    for (path, input) in paths.iter().zip(&inputs) {
        fs::write(path, input).unwrap();
    }
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    let (workspace, diff) = h.update(cx, |workbench, _, cx| {
        let workspace = workbench
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .unwrap()
            .text()
            .unwrap()
            .clone();
        let view = workspace.read(cx);
        assert!(view.display.align_changes && !view.display.wrap);
        assert!(
            view.alignment
                .result
                .as_ref()
                .is_some_and(|(_, rows)| rows.is_none())
        );
        assert!(view.projected_rows(cx).is_none());
        assert!(
            view.panes
                .iter()
                .all(|pane| pane.measured_scroll_width.is_none())
        );
        (workspace, view.diff.as_ref().unwrap().1.clone())
    });
    let set_wrap = |cx: &mut TestAppContext, wrap| {
        h.update(cx, |workbench, window, cx| {
            let mut display = workbench.settings.data.text;
            display.wrap = wrap;
            workbench.apply_preferences(&PreferencesChanged::Text(display), window, cx);
        });
        for _ in 0..4 {
            h.render(cx);
        }
    };
    set_wrap(cx, true);
    h.update(cx, |_, _, cx| {
        let view = workspace.read(cx);
        assert!(Arc::ptr_eq(&diff, &view.diff.as_ref().unwrap().1));
        let rows = view
            .projected_rows(cx)
            .expect("the long wrapped line needs padding");
        assert!(rows.has_padding());
        assert!(view.alignment.measured_viewport(Side::Left).is_some());
    });
    set_wrap(cx, false);
    h.update(cx, |_, _, cx| {
        assert!(workspace.read(cx).projected_rows(cx).is_none())
    });

    h.edit(cx, id, Side::Right, "插入\n");
    cx.executor().advance_clock(Duration::from_millis(80));
    h.render(cx);
    h.render(cx);
    h.update(cx, |_, _, cx| {
        let view = workspace.read(cx);
        let rows = view
            .projected_rows(cx)
            .expect("the new line should align automatically");
        assert_eq!(rows.logical(Side::Left.index(), 0), None);
        assert_eq!(
            rows.visual(Side::Left.index(), 0),
            rows.visual(Side::Right.index(), 1)
        );
        assert!(view.alignment.measured_viewport(Side::Right).is_some());
    });
    for (path, input) in paths.iter().zip(inputs) {
        assert_eq!(fs::read_to_string(path).unwrap(), input);
    }
}

#[gpui_test_core::test]
fn projected_merge_scroll_and_right_arrow_keep_result_and_sources_separate(
    cx: &mut TestAppContext,
) {
    use crate::{Side, geometry, ui};
    use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, VisualTestContext};

    let input = |insert: bool, replace: bool| {
        (0..120)
            .flat_map(|i| {
                let added = if i == 4 && insert { 0..48 } else { 0..0 };
                let line = if i == 18 && replace {
                    "remote-018\n".into()
                } else {
                    format!("same-{i:03}\n")
                };
                added
                    .map(|n| format!("local-insert-{n:03}\n"))
                    .chain([line])
            })
            .collect::<String>()
    };
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
    let texts = [input(true, false), input(false, false), input(false, true)];
    for (path, text) in paths.iter().zip(&texts) {
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Merge));
    let workspace = h.update(cx, |view, _, cx| {
        let tab = view.tabs.iter().find(|tab| tab.id == id).unwrap();
        let workspace = tab.text().unwrap().clone();
        assert!(workspace.read(cx).display.align_changes);
        workspace
    });
    h.render(cx);
    h.render(cx);
    let middle = h.update(cx, |_, _, cx| {
        let view = workspace.read(cx);
        let merge = view.merge.as_ref().unwrap();
        assert_eq!(
            merge.gutters[0]
                .bands
                .iter()
                .map(|b| b.index)
                .collect::<Vec<_>>(),
            [0]
        );
        assert!(merge.gutters[1].bands.is_empty());
        view.alignment.measured_viewport(Side::Result).unwrap()
    });
    let mut visual = VisualTestContext::from_window(h.window, cx);
    visual.simulate_event(ScrollEvent {
        position: middle.bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), middle.line_height * -57.5)),
        ..Default::default()
    });
    let tops = |cx: &mut TestAppContext| {
        h.update(cx, |_, _, cx| {
            let view = workspace.read(cx);
            Side::MERGE.map(|side| view.alignment.measured_viewport(side).unwrap().top)
        })
    };
    h.render(cx);
    h.render(cx);
    assert_eq!(tops(cx), [57.5; 3]);
    h.update(cx, |view, window, cx| view.select(None, window, cx));
    h.render(cx);
    h.update(cx, |view, window, cx| view.select(Some(id), window, cx));
    h.render(cx);
    h.render(cx);
    assert_eq!(tops(cx), [57.5; 3]);
    let copy = h.update(cx, |_, _, cx| {
        let view = workspace.read(cx);
        let merge = view.merge.as_ref().unwrap();
        assert!(merge.gutters[0].bands.is_empty());
        let right = &merge.gutters[1];
        assert!(matches!(
            right.layout,
            Some(geometry::GutterLayout::Projected(_))
        ));
        let [band] = right.bands.as_slice() else {
            panic!("one visible remote change")
        };
        assert_eq!(band.index, 1);
        assert_eq!(band.top[0], band.top[1]);
        let half = px(geometry::ARROW_SIZE / 2.);
        view.test_merge_gutter_bounds[1].get().origin
            + point(
                ui::arrow_left(Some(Side::Right), Side::Right) + half,
                band.arrow[1].unwrap() + half,
            )
    });
    let check = |cx: &mut TestAppContext, result: &str| {
        h.update(cx, |_, _, cx| {
            let view = workspace.read(cx);
            for (side, text) in
                Side::MERGE
                    .into_iter()
                    .zip([texts[0].as_str(), result, texts[2].as_str()])
            {
                assert_eq!(view.pane(side).editor.read(cx).text(), text);
            }
        });
    };
    visual.simulate_click(copy, Modifiers::default());
    h.render(cx);
    check(cx, &texts[2]);
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    h.render(cx);
    check(cx, &texts[1]);
    for (path, text) in paths.iter().zip(&texts) {
        assert_eq!(fs::read_to_string(path).unwrap(), *text);
    }
}

#[gpui_test_core::test]
fn merge_scroll_uses_the_result_pane_as_a_driver_and_survives_tab_switches(
    cx: &mut TestAppContext,
) {
    use crate::Side;

    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
    for (path, cols) in paths.iter().zip([360, 280, 64]) {
        let line = "x".repeat(cols);
        let input = (0..120)
            .map(|i| format!("{i:03} {line}\n"))
            .collect::<String>();
        fs::write(path, input).unwrap();
    }
    let id = h.open(cx, OpenRequest::new(paths.into(), OpenMode::Merge));
    let workspace = h.update(cx, |view, _, _| {
        let tab = view.tabs.iter().find(|tab| tab.id == id).unwrap();
        let TabView::Text(workspace) = &tab.view else {
            panic!("expected three editors")
        };
        workspace.clone()
    });
    for _ in 0..3 {
        h.render(cx);
    }
    let requested = point(px(-550.), px(-240.));
    h.update(cx, |_, _, cx| {
        let editor = workspace.read(cx).pane(Side::Result).editor.clone();
        editor.update(cx, |editor, cx| editor.set_scroll_offset(requested, cx));
    });
    for _ in 0..5 {
        h.render(cx);
    }
    let positions = |cx: &mut TestAppContext| {
        h.update(cx, |_, _, cx| {
            Side::MERGE.map(|side| {
                workspace
                    .read(cx)
                    .pane(side)
                    .editor
                    .read(cx)
                    .scroll_offset()
            })
        })
    };
    let [local, result, remote] = positions(cx);
    assert_eq!(result, requested);
    assert_eq!(local, requested);
    assert_eq!(remote.y, requested.y);
    assert!(remote.x > requested.x);
    h.update(cx, |view, window, cx| view.select(None, window, cx));
    h.render(cx);
    h.update(cx, |view, window, cx| view.select(Some(id), window, cx));
    for _ in 0..3 {
        h.render(cx);
    }
    assert_eq!(positions(cx), [local, result, remote]);
}

#[gpui_test_core::test]
fn text_view_controls_follow_tabs_and_keep_local_navigation_and_scroll(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, VisualTestContext};

    let mut settings = SettingsState::load(None);
    settings.data.text.align_changes = false;
    let h = Harness::with_settings(cx, settings);
    let dir = tempfile::tempdir().unwrap();
    let [left, right, result] =
        ["left.txt", "right.txt", "result.txt"].map(|name| dir.path().join(name));
    let original = (0..120)
        .map(|row| format!("line {row}\n"))
        .collect::<String>();
    let changed = original
        .replace("line 18\n", "changed 18\n")
        .replace("line 67\n", "changed 67\n");
    fs::write(&left, &original).unwrap();
    fs::write(&right, &changed).unwrap();
    fs::write(&result, &original).unwrap();
    let pair = h.open(
        cx,
        OpenRequest::new(vec![left.clone(), right.clone()], OpenMode::Text),
    );
    let text = h.update(cx, |view, _, cx| {
        let text = view.tabs[0].text().unwrap().clone();
        assert!(text.read(cx).sync_scroll());
        assert!(!text.read(cx).navigation_open());
        text.update(cx, |text, cx| text.toggle_scroll_sync(cx));
        text
    });
    let toggle = h.update(cx, |_, _, cx| {
        text.read(cx).test_layout.navigation_toggle.get()
    });
    VisualTestContext::from_window(h.window, cx)
        .simulate_click(toggle.center(), Modifiers::default());
    h.render(cx);
    h.update(cx, |_, window, cx| {
        text.update(cx, |text, cx| {
            assert!(text.navigation_open());
            text.jump_to_change(1, window, cx);
        });
    });
    h.render(cx);

    let scroll_left = |cx: &mut TestAppContext, top| {
        h.update(cx, |_, _, cx| {
            let editor = text.read(cx).pane(Side::Left).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_scroll_offset(point(px(0.), px(top)), cx);
            });
        });
        for _ in 0..3 {
            h.render(cx);
        }
    };
    let pair_positions = |cx: &mut TestAppContext| {
        h.update(cx, |_, _, cx| {
            let text = text.read(cx);
            Side::ALL.map(|side| {
                let editor = text.pane(side).editor.read(cx);
                (editor.cursor(), editor.scroll_offset())
            })
        })
    };
    scroll_left(cx, -440.);
    let before = pair_positions(cx);
    assert_ne!(before[0].1, before[1].1);

    let merge = h.open(
        cx,
        OpenRequest::new(vec![left, result, right], OpenMode::Merge),
    );
    h.update(cx, |view, window, cx| {
        let merge = view.tabs[1].text().unwrap();
        merge.update(cx, |merge, cx| {
            assert!(merge.navigation_open());
            assert!(merge.test_layout.navigation.get().size.width > px(0.));
            assert!(!merge.sync_scroll());
            merge.jump_to_change(0, window, cx);
        });
    });
    cx.simulate_keystrokes(h.window, "ctrl-tab");
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.active, Some(pair));
        assert!(text.read(cx).navigation_open());
        assert_eq!(text.read(cx).selected, Some(1));
    });
    assert_eq!(pair_positions(cx), before);

    cx.simulate_keystrokes(h.window, "ctrl-tab");
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.active, Some(merge));
        let merge = view.tabs[1].text().unwrap();
        assert_eq!(merge.read(cx).selected, Some(0));
        merge.update(cx, |merge, cx| merge.toggle_scroll_sync(cx));
    });
    cx.simulate_keystrokes(h.window, "escape");
    h.render(cx);
    cx.simulate_keystrokes(h.window, "ctrl-tab");
    for _ in 0..3 {
        h.render(cx);
    }
    h.update(cx, |view, _, cx| {
        assert_eq!(view.active, Some(pair));
        assert!(!text.read(cx).navigation_open());
        assert!(text.read(cx).sync_scroll());
        assert_eq!(text.read(cx).selected, Some(1));
    });
    assert_eq!(pair_positions(cx), before);
    scroll_left(cx, -600.);
    assert_ne!(pair_positions(cx)[1].1, before[1].1);
    assert_eq!(
        fs::read_to_string(dir.path().join("left.txt")).unwrap(),
        original
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("right.txt")).unwrap(),
        changed
    );
}

#[gpui_test_core::test]
fn window_find_preserves_query_when_switching_tabs_closing_and_reopening(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let open = |cx: &mut TestAppContext, name: &str, text: &[u8]| {
        let left = dir.path().join(format!("{name}-left.txt"));
        let right = dir.path().join(format!("{name}-right.txt"));
        fs::write(&left, text).unwrap();
        fs::write(&right, b"unrelated\n").unwrap();
        h.open(cx, OpenRequest::new(vec![left, right], OpenMode::Text))
    };
    let first = open(cx, "first", b"more text needle\n");
    let second = open(cx, "second", b"start needle then more\n");
    let find = if cfg!(target_os = "macos") {
        "cmd-shift-f"
    } else {
        "ctrl-shift-f"
    };
    let close = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    let press = |cx: &mut TestAppContext, keys| {
        cx.simulate_keystrokes(h.window, keys);
        h.render(cx);
    };
    let assert_search = |cx: &mut TestAppContext, id, open, selected: &str| {
        h.update(cx, |workbench, _, cx| {
            assert_eq!(workbench.active, Some(id));
            for tab in &workbench.tabs {
                let TabView::Text(view) = &tab.view else {
                    panic!("expected a text comparison")
                };
                let view = view.read(cx);
                assert_eq!(view.find_all_open(), open && tab.id == id);
                if tab.id == id {
                    let editor = view.pane(Side::Left).editor.read(cx);
                    assert_eq!(
                        editor.text().slice(editor.selected_range()).to_string(),
                        selected
                    );
                }
            }
        });
    };

    press(cx, find);
    press(cx, "n e e d l e");
    // Switch with the query in the debounce window, before the original tab
    // has finished searching. The new tab builds results against its own text.
    press(cx, "ctrl-tab");
    press(cx, "f3");
    assert_search(cx, first, true, "needle");
    press(cx, "escape");
    press(cx, "ctrl-tab");
    assert_search(cx, second, false, "");
    press(cx, find);
    press(cx, "f3");
    assert_search(cx, second, true, "needle");

    press(cx, find);
    press(cx, "m o r e");
    press(cx, close);
    press(cx, "f3");
    assert_search(cx, first, true, "more");
}

pub(super) struct Harness {
    window: AnyWindowHandle,
    workbench: Entity<Workbench>,
}

impl Harness {
    pub(super) fn new(cx: &mut TestAppContext) -> Self {
        Self::with_settings(cx, SettingsState::load(None))
    }

    pub(super) fn with_settings(cx: &mut TestAppContext, settings: SettingsState) -> Self {
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::ui::bind_keys(cx);
            bind_keys(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(960.), px(600.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        Workbench::with_preferences(Default::default(), settings, window, cx)
                    })
                },
            )
        });
        cx.run_until_parked();
        let (window, workbench) = futures_lite::future::block_on(pending_window).unwrap();
        Self { window, workbench }
    }

    pub(super) fn update<R>(
        &self,
        cx: &mut TestAppContext,
        update: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) -> R,
    ) -> R {
        cx.update_window(self.window, |_, window, cx| {
            self.workbench
                .update(cx, |view, cx| update(view, window, cx))
        })
        .unwrap()
    }

    pub(super) fn render(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    pub(super) fn resize(&self, cx: &mut TestAppContext, width: Pixels, height: Pixels) {
        cx.simulate_window_resize(self.window, size(width, height));
        self.render(cx);
    }

    pub(super) fn drop_paths(
        &self,
        cx: &mut TestAppContext,
        paths: Vec<PathBuf>,
        position: Point<Pixels>,
    ) {
        cx.update_window(self.window, |_, window, cx| {
            for event in [
                FileDropEvent::Entered {
                    position,
                    paths: ExternalPaths(paths.into()),
                },
                FileDropEvent::Submit { position },
                FileDropEvent::Ended,
            ] {
                window.dispatch_event(PlatformInput::FileDrop(event), cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
    }

    pub(super) fn open(&self, cx: &mut TestAppContext, request: OpenRequest) -> usize {
        self.update(cx, |view, window, cx| view.enqueue([request], window, cx));
        self.render(cx);
        self.update(cx, |view, _, _| view.active.expect("open tab"))
    }

    fn edit(&self, cx: &mut TestAppContext, id: usize, side: crate::Side, insert: &str) {
        self.update(cx, |workbench, window, cx| {
            let TabView::Text(view) = &workbench.tabs.iter().find(|tab| tab.id == id).unwrap().view
            else {
                panic!("expected text comparison");
            };
            view.update(cx, |view, cx| {
                let editor = &view.pane(side).editor;
                editor.update(cx, |editor, cx| {
                    editor.set_selected_range(0..0, cx);
                    editor.replace(insert, window, cx);
                });
            });
        });
        self.render(cx);
    }

    fn switch_format(&self, cx: &mut TestAppContext, id: usize, format: PairFormat) {
        self.update(cx, |view, window, cx| {
            view.switch_pair_format(id, format, window, cx)
        });
        self.render(cx);
    }
}

#[gpui_test_core::test]
fn workspace_drop_hint_tracks_file_drag_and_keeps_the_existing_draft(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let [left, right, other] =
        ["left.txt", "right.txt", "other.txt"].map(|name| tmp.path().join(name));
    fs::write(&left, "left\n").unwrap();
    fs::write(&right, "right\n").unwrap();
    fs::write(&other, "dropped\n").unwrap();
    let old = h.open(
        cx,
        OpenRequest::new(vec![left.clone(), right], OpenMode::Text),
    );
    h.edit(cx, old, Side::Left, "未保存 ");

    let position = point(px(420.), px(296.));
    let event = |cx: &mut TestAppContext, event: FileDropEvent| {
        cx.update_window(h.window, |_, window, cx| {
            window.dispatch_event(PlatformInput::FileDrop(event), cx);
        })
        .unwrap();
        h.render(cx);
    };
    let enter = |cx: &mut TestAppContext| {
        event(
            cx,
            FileDropEvent::Entered {
                position,
                paths: ExternalPaths(vec![other.clone()].into()),
            },
        );
    };
    let visible = |cx: &mut TestAppContext| {
        h.update(cx, |_, window, cx| {
            let color: gpui_kit::Hsla = crate::ui::Palette::current(cx).teal.into();
            window.painted_quads().iter().any(|quad| {
                quad.border_style == gpui_kit::BorderStyle::Dashed
                    && quad.border_color == color
                    && f64::from(quad.bounds.size.width) >= 950.
            })
        })
    };
    assert!(!visible(cx));
    enter(cx);
    assert!(visible(cx));
    event(
        cx,
        FileDropEvent::Pending {
            position: point(px(23.), px(29.)),
        },
    );
    assert!(visible(cx));
    event(cx, FileDropEvent::Exited);
    assert!(!visible(cx));
    h.update(cx, |view, _, _| assert_eq!(view.tabs.len(), 1));

    enter(cx);
    event(cx, FileDropEvent::Submit { position });
    event(cx, FileDropEvent::Ended);
    assert!(!visible(cx));
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let original = view
            .tabs
            .iter()
            .find(|tab| tab.id == old)
            .unwrap()
            .text()
            .unwrap()
            .read(cx);
        assert_eq!(
            original.pane(Side::Left).editor.read(cx).text(),
            "未保存 left\n"
        );
        assert!(original.has_unsaved(cx));
        let added = view.tabs[1].text().unwrap().read(cx);
        assert!(
            Side::ALL
                .into_iter()
                .all(|side| added.pane(side).editor.read(cx).text() == "dropped\n")
        );
    });
    assert_eq!(fs::read_to_string(left).unwrap(), "left\n");

    h.update(cx, |view, window, cx| view.open_preferences(window, cx));
    h.render(cx);
    enter(cx);
    assert!(!visible(cx));
    event(cx, FileDropEvent::Submit { position });
    event(cx, FileDropEvent::Ended);
    h.update(cx, |view, _, _| {
        assert!(view.settings.has_overlay());
        assert_eq!(view.tabs.len(), 2);
    });
}

#[gpui_test_core::test]
fn a_workspace_drop_cannot_open_a_tab_or_report_an_error_after_navigation(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let first = ["a-left.txt", "a-right.txt"].map(|name| tmp.path().join(name));
    let second = ["b-left.txt", "b-right.txt"].map(|name| tmp.path().join(name));
    let dropped = ["drop-left.txt", "drop-right.txt"].map(|name| tmp.path().join(name));
    for path in first.iter().chain(&second).chain(&dropped) {
        fs::write(path, "original\n").unwrap();
    }
    let h = Harness::new(cx);
    let origin = h.open(cx, OpenRequest::new(first.to_vec(), OpenMode::Text));
    let other = h.open(cx, OpenRequest::new(second.to_vec(), OpenMode::Text));
    h.edit(cx, origin, Side::Left, "来源草稿 ");
    h.edit(cx, other, Side::Left, "当前草稿 ");

    for return_to_origin in [false, true] {
        for unavailable in [false, true] {
            let mut paths = dropped.to_vec();
            if unavailable {
                paths[1] = tmp.path().join("unavailable.txt");
            }
            h.update(cx, |view, window, cx| {
                view.select(Some(origin), window, cx);
                view.open_paths(paths, window, cx);
                assert!(view.opening.is_some());
                // Change the navigation before the worker's result can reach the tab strip.
                view.select(Some(other), window, cx);
                if return_to_origin {
                    view.select(Some(origin), window, cx);
                }
            });
            h.render(cx);
            h.update(cx, |view, _, cx| {
                assert!(view.opening.is_none() && view.queue.is_empty());
                assert_eq!(
                    view.active,
                    Some(if return_to_origin { origin } else { other })
                );
                assert_eq!(view.tabs.len(), 2);
                assert!(view.error.is_none());
                for (id, draft) in [
                    (origin, "来源草稿 original\n"),
                    (other, "当前草稿 original\n"),
                ] {
                    let tab = view.tabs.iter().find(|tab| tab.id == id).unwrap();
                    assert_eq!(
                        tab.text()
                            .unwrap()
                            .read(cx)
                            .pane(Side::Left)
                            .editor
                            .read(cx)
                            .text(),
                        draft
                    );
                    assert!(tab.dirty(cx));
                }
            });
        }
    }
}

#[gpui_test_core::test]
fn changing_language_preserves_open_document_and_undo_history(cx: &mut TestAppContext) {
    use crate::Side;
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("native-settings.json");
    let paths = ["甲.txt", "乙.txt"].map(|name| tmp.path().join(name));
    fs::write(&paths[0], "first\n").unwrap();
    fs::write(&paths[1], "second\n").unwrap();
    let h = Harness::with_settings(
        cx,
        SettingsState::load(Some(SettingsFile::new(profile.clone()))),
    );
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::English, window, cx)
    });
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.edit(cx, id, Side::Left, "中文 ");
    h.update(cx, |view, window, cx| {
        assert_eq!(OpenMode::Merge.label(), "Three-way merge");
        view.open_preferences(window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::Chinese, window, cx);
        assert_eq!(OpenMode::Merge.label(), "三方合并");
        let TabView::Text(tab) = &view.tabs[0].view else {
            panic!("text comparison");
        };
        let tab = tab.read(cx);
        assert_eq!(tab.side_label(Side::Left), "左侧");
        assert_eq!(tab.pane(Side::Left).editor.read(cx).text(), "中文 first\n");
        assert!(tab.has_unsaved(cx));
        view.flush_settings(window);
        assert!(view.close_overlay(window, cx));
    });
    h.render(cx);
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.update(cx, |view, _, cx| {
        let TabView::Text(tab) = &view.tabs[0].view else {
            panic!("text comparison");
        };
        assert_eq!(
            tab.read(cx).pane(Side::Left).editor.read(cx).text(),
            "first\n"
        );
    });
    let saved = SettingsFile::new(profile.clone()).read().unwrap();
    assert_eq!(saved.language, NativeLanguage::Chinese);
    assert_eq!(saved.recent[0].paths, paths);
    let restarted =
        Harness::with_settings(cx, SettingsState::load(Some(SettingsFile::new(profile))));
    restarted.render(cx);
    assert_eq!(OpenMode::Text.label(), "文本");
}

#[cfg(windows)]
#[gpui_test_core::test]
fn forwarded_launch_reuses_the_workbench_and_keeps_dirty_tabs(cx: &mut TestAppContext) {
    use crate::Side;
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|name| tmp.path().join(name));
    fs::write(&paths[0], "left\n").unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    let first = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.edit(cx, first, Side::Left, "unsaved ");
    let (sender, inbox) = async_channel::bounded(1);
    h.update(cx, |_, window, cx| {
        Workbench::listen_for_launches(inbox, window, cx)
    });
    let mut launch = ccmp_config::build_launch_spec(
        ["-L", "New left", "left.txt", "right.txt"].map(str::to_owned),
    );
    launch.resolve_relative_to(tmp.path());
    sender.try_send(launch).unwrap();
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert_ne!(view.active, Some(first));
        let TabView::Text(original) = &view.tabs[0].view else {
            panic!("text comparison");
        };
        assert_eq!(
            original.read(cx).pane(Side::Left).editor.read(cx).text(),
            "unsaved left\n"
        );
        assert!(original.read(cx).has_unsaved(cx));
        let TabView::Text(incoming) = &view.tabs[1].view else {
            panic!("text comparison");
        };
        assert_eq!(incoming.read(cx).labels[0].as_deref(), Some("New left"));
    });
}

#[gpui_test_core::test]
fn close_confirmation_keeps_focus_and_rechecks_drafts_before_discarding(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["original.txt", "modified.txt"].map(|name| dir.path().join(name));
    for (path, text) in paths.iter().zip(["original\n", "modified\n"]) {
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.edit(cx, id, Side::Left, "未保存 ");
    let previous = h.update(cx, |_, window, cx| window.focused(cx).unwrap());
    let close = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    let press = |cx: &mut TestAppContext, keys| {
        cx.simulate_keystrokes(h.window, keys);
        h.render(cx);
    };
    let discard = |cx: &mut TestAppContext| {
        press(cx, "tab");
        cx.update_window(h.window, |_, window, cx| {
            // The button converts a complete key press into a click.
            let keystroke = gpui_kit::Keystroke::parse("enter").unwrap();
            window.dispatch_event(
                PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }), cx);
        })
        .unwrap();
        h.render(cx);
    };
    press(cx, close);
    let first = h.update(cx, |view, window, cx| {
        let prompt = view.confirm_close.clone().expect("close confirmation");
        assert_eq!(prompt.drafts.len(), 1);
        assert_eq!(prompt.drafts[0].name.as_ref(), "original.txt");
        assert_eq!(
            prompt.drafts[0].file.as_ref().unwrap().path.as_ref(),
            paths[0].to_string_lossy()
        );
        assert_eq!(window.focused(cx).unwrap(), prompt.cancel);
        prompt
    });
    press(cx, "shift-tab");
    h.update(cx, |_, window, cx| {
        assert!(first.focus.contains_focused(window, cx))
    });
    press(cx, "tab x f1");
    h.update(cx, |view, window, cx| {
        assert_eq!(window.focused(cx).unwrap(), first.cancel);
        assert!(!view.settings.has_overlay());
        assert_eq!(
            view.tabs[0]
                .text()
                .unwrap()
                .read(cx)
                .pane(Side::Left)
                .editor
                .read(cx)
                .text(),
            "未保存 original\n"
        );
    });

    // Model an edit that finishes after the close prompt has already opened.
    h.edit(cx, id, Side::Left, "later ");
    discard(cx);
    h.update(cx, |view, window, cx| {
        let prompt = view
            .confirm_close
            .as_ref()
            .expect("review the edited draft");
        assert!(prompt.changed);
        assert_eq!(prompt.drafts.len(), 1);
        assert_eq!(prompt.drafts[0].text, "later 未保存 original\n");
        assert_eq!(window.focused(cx).unwrap(), prompt.cancel);
    });
    h.edit(cx, id, Side::Right, "late ");
    discard(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(id));
        let prompt = view
            .confirm_close
            .as_ref()
            .expect("review the updated drafts");
        assert!(prompt.changed);
        assert_eq!(prompt.drafts.len(), 2);
        assert_eq!(prompt.drafts[1].name.as_ref(), "modified.txt");
        assert_eq!(window.focused(cx).unwrap(), prompt.cancel);
    });
    press(cx, "escape");
    h.update(cx, |view, window, cx| {
        assert!(view.confirm_close.is_none());
        assert_eq!(window.focused(cx).unwrap(), previous);
        assert!(view.tabs[0].dirty(cx));
    });

    press(cx, close);
    let other = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.update(cx, |view, window, cx| {
        assert_ne!(id, other);
        let prompt = view.confirm_close.as_ref().unwrap();
        assert_eq!(window.focused(cx).unwrap(), prompt.cancel);
    });
    press(cx, "escape");
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(other));
        assert_ne!(window.focused(cx).unwrap(), previous);
        let open = view
            .tabs
            .iter()
            .find(|tab| tab.id == other)
            .unwrap()
            .text()
            .unwrap();
        assert_eq!(open.read(cx).focused_editor(window, cx), Some(Side::Left));
        view.select(Some(id), window, cx);
    });
    h.render(cx);
    press(cx, close);
    discard(cx);
    h.update(cx, |view, _, _| {
        assert!(view.confirm_close.is_none());
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(view.active, Some(other));
    });
    assert_eq!(fs::read(&paths[0]).unwrap(), b"original\n");
    assert_eq!(fs::read(&paths[1]).unwrap(), b"modified\n");
}

#[gpui_test_core::test]
fn save_and_close_writes_independent_panes_but_keeps_conflicted_and_locked_drafts(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| dir.path().join(name));
    for (path, text) in paths.iter().zip(["local\n", "result\n", "remote\n"]) {
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Merge));
    for side in Side::MERGE {
        h.edit(cx, id, side, "draft ");
    }
    fs::write(&paths[0], "external\n").unwrap();
    h.update(cx, |view, window, cx| {
        view.tabs[0]
            .text()
            .unwrap()
            .update(cx, |view, cx| view.toggle_lock(Side::Right, window, cx));
        view.request_close(id, window, cx);
        let prompt = view.confirm_close.clone().unwrap();
        assert!(matches!(prompt.target, CloseTarget::Tab(tab) if tab == id));
        assert_eq!(prompt.drafts.len(), 3);
        view.confirm_close_drafts(&prompt, true, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(view.active, Some(id));
        assert!(view.saving_close.is_none());
        let text = view.tabs[0].text().unwrap().read(cx);
        assert!(text.pane(Side::Left).dirty(cx));
        assert!(!text.pane(Side::Result).dirty(cx));
        assert!(text.pane(Side::Right).dirty(cx));
        assert_eq!(
            text.pane(Side::Left).editor.read(cx).text(),
            "draft local\n"
        );
        assert_eq!(
            text.pane(Side::Right).editor.read(cx).text(),
            "draft remote\n"
        );
        assert_eq!(text.save_report.saved, 1);
        assert_eq!(text.save_report.issues.len(), 2);
        assert!(matches!(
            text.save_issue_at(Side::Left).map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::ExternalChange { .. }))
        ));
        assert!(matches!(
            text.save_issue_at(Side::Right).map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::ReadOnly))
        ));
    });
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "external\n");
    assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "draft result\n");
    assert_eq!(fs::read_to_string(&paths[2]).unwrap(), "remote\n");
}

#[gpui_test_core::test]
fn window_save_and_close_does_not_write_drafts_changed_after_confirmation(cx: &mut TestAppContext) {
    for approve_second in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            "first.txt",
            "first-right.txt",
            "second.txt",
            "second-right.txt",
        ]
        .map(|name| dir.path().join(name));
        for path in &paths {
            fs::write(path, "disk\n").unwrap();
        }
        let h = Harness::new(cx);
        let first = h.open(cx, OpenRequest::new(paths[..2].to_vec(), OpenMode::Text));
        let second = h.open(cx, OpenRequest::new(paths[2..].to_vec(), OpenMode::Text));
        h.edit(cx, first, Side::Left, "确认 ");
        if approve_second {
            h.edit(cx, second, Side::Left, "approved ");
        }

        h.update(cx, |workbench, window, cx| {
            assert!(!workbench.on_window_close(window, cx));
            let prompt = workbench.confirm_close.clone().unwrap();
            assert!(matches!(prompt.target, CloseTarget::Window));
            assert_eq!(prompt.drafts.len(), if approve_second { 2 } else { 1 });
            workbench.confirm_close_drafts(&prompt, true, window, cx);
            assert!(workbench.saving_close.is_some());
            assert!(workbench.busy(CloseTarget::Tab(first), cx));

            // Interleave an edit on a different tab before the first save completes.
            workbench.select(Some(second), window, cx);
            let text = workbench.tabs[1].text().unwrap();
            let editor = text.read(cx).pane(Side::Left).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
                editor.replace("后来😀 ", window, cx);
            });
        });
        cx.run_until_parked();

        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "确认 disk\n");
        assert_eq!(fs::read_to_string(&paths[2]).unwrap(), "disk\n");
        h.update(cx, |workbench, _, cx| {
            assert!(workbench.saving_close.is_none());
            assert_eq!(workbench.active, Some(second));
            assert_eq!(workbench.tabs.len(), 2);
            assert!(workbench.tabs[1].dirty(cx));
            let text = workbench.tabs[1].text().unwrap().read(cx);
            assert_eq!(
                text.pane(Side::Left).editor.read(cx).text(),
                if approve_second {
                    "后来😀 approved disk\n"
                } else {
                    "后来😀 disk\n"
                }
            );
        });
    }
}

#[gpui_test_core::test]
fn window_save_and_close_keeps_its_approval_when_another_close_is_requested(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let paths = [
        "first.txt",
        "first-right.txt",
        "second.txt",
        "second-right.txt",
    ]
    .map(|name| dir.path().join(name));
    for path in &paths {
        fs::write(path, "disk\n").unwrap();
    }
    let h = Harness::new(cx);
    let first = h.open(cx, OpenRequest::new(paths[..2].to_vec(), OpenMode::Text));
    let second = h.open(cx, OpenRequest::new(paths[2..].to_vec(), OpenMode::Text));
    h.edit(cx, first, Side::Left, "first ");
    h.edit(cx, second, Side::Left, "second ");

    h.update(cx, |workbench, window, cx| {
        assert!(!workbench.on_window_close(window, cx));
        let prompt = workbench.confirm_close.clone().unwrap();
        assert_eq!(prompt.drafts.len(), 2);
        workbench.confirm_close_drafts(&prompt, true, window, cx);
        assert!(workbench.busy(CloseTarget::Tab(first), cx));
        assert!(!workbench.busy(CloseTarget::Tab(second), cx));
        workbench.request_close(second, window, cx);
        assert!(workbench.confirm_close.is_none());
        assert_eq!(workbench.tabs.len(), 2);
    });
    cx.run_until_parked();

    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "first disk\n");
    assert_eq!(fs::read_to_string(&paths[2]).unwrap(), "second disk\n");
    assert!(cx.update_window(h.window, |_, _, _| ()).is_err());
}

#[gpui_test_core::test]
fn a_recent_open_cannot_replace_a_draft_or_report_an_error_after_navigation(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|name| tmp.path().join(name));
    for path in &paths {
        fs::write(path, "original\n").unwrap();
    }
    let h = Harness::new(cx);
    let original = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.edit(cx, original, Side::Left, "draft ");
    for from_home in [false, true] {
        for missing in [false, true] {
            h.update(cx, |view, window, cx| {
                let source = if from_home { None } else { Some(original) };
                view.select(source, window, cx);
                let mut recent = view.recent[0].clone();
                if missing {
                    recent.paths[1] = tmp.path().join("moved.txt");
                }
                view.open_recent(recent, window, cx);
                assert!(view.opening.is_some());
                // Switching away and back must cancel even on the fastest filesystem.
                view.select(if from_home { Some(original) } else { None }, window, cx);
                view.select(source, window, cx);
            });
            h.render(cx);
            h.update(cx, |view, _, cx| {
                assert_eq!(view.tabs.len(), 1);
                assert_eq!(view.active, if from_home { None } else { Some(original) });
                assert!(view.error.is_none() && view.home.error.is_none());
                let text = view.tabs[0].text().unwrap().read(cx);
                assert_eq!(
                    text.pane(Side::Left).editor.read(cx).text(),
                    "draft original\n"
                );
                assert!(view.tabs[0].dirty(cx));
            });
        }
    }
    assert_eq!(fs::read(&paths[0]).unwrap(), b"original\n");
}

#[gpui_test_core::test]
fn a_new_recent_selection_supersedes_a_pending_interactive_open(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let current = ["current-left", "current-right"].map(|name| tmp.path().join(name));
    let stale = ["stale-left", "stale-right"].map(|name| tmp.path().join(name));
    let skipped = ["skipped-left", "skipped-right"].map(|name| tmp.path().join(name));
    let newest = ["newest-left", "newest-right"].map(|name| tmp.path().join(name));
    for path in current.iter().chain(&stale).chain(&skipped).chain(&newest) {
        fs::write(path, "original\n").unwrap();
    }
    let h = Harness::new(cx);
    let original = h.open(cx, OpenRequest::new(current.to_vec(), OpenMode::Text));
    h.edit(cx, original, Side::Left, "draft ");

    let (done, result) = async_channel::bounded(1);
    let (outdated, doc_ids) = h.update(cx, |view, window, cx| {
        let opening = Opening::new(Some(view.begin_tab_open(original)));
        let mut request = OpenRequest::new(stale.to_vec(), OpenMode::Text);
        let (progress, inbox) = async_channel::bounded(2);
        let loaded = super::load(
            view.state.clone(),
            view.folders.clone(),
            &mut request,
            Default::default(),
            &opening.cancel,
            progress,
        )
        .unwrap();
        let super::Loaded::Text(pending) = &loaded else {
            panic!("expected pending text documents");
        };
        let doc_ids = pending
            .docs
            .as_ref()
            .unwrap()
            .each_ref()
            .map(|doc| doc.meta.doc_id);
        let work = cx.background_spawn(async move { result.recv().await.unwrap() });
        view.observe_open(opening, inbox, work, window, cx);
        assert!(view.can_open_recent());
        for paths in [&skipped, &newest] {
            view.open_recent(OpenRequest::new(paths.to_vec(), OpenMode::Text), window, cx);
        }
        assert!(view.opening.as_ref().unwrap().cancelled());
        assert_eq!(view.active, Some(original));
        ((request, loaded), doc_ids)
    });
    h.render(cx);
    assert!(done.try_send(Ok(outdated)).is_ok());
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(view.active, Some(view.tabs[1].id));
        let (_, paths) = view.tabs[1].saved_comparison(cx).unwrap();
        assert!(
            paths
                .iter()
                .map(|path| std::path::Path::new(path))
                .eq(newest.iter().map(PathBuf::as_path))
        );
        let current = view.tabs[0].text().unwrap().read(cx);
        assert_eq!(
            current.pane(Side::Left).editor.read(cx).text(),
            "draft original\n"
        );
        assert!(view.tabs[0].dirty(cx));
        assert!(
            doc_ids
                .into_iter()
                .all(|id| view.state.with_doc(id, |_| Ok(())).is_err())
        );
        assert!(view.opening.is_none() && view.queue.is_empty() && view.error.is_none());
    });
    assert_eq!(fs::read(&current[0]).unwrap(), b"original\n");
}

#[gpui_test_core::test]
fn recent_does_not_interrupt_an_ordered_open(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let ordered = ["ordered-left", "ordered-right"].map(|name| tmp.path().join(name));
    let recent = ["recent-left", "recent-right"].map(|name| tmp.path().join(name));
    for path in ordered.iter().chain(&recent) {
        fs::write(path, "original\n").unwrap();
    }
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.enqueue(
            [OpenRequest::new(ordered.to_vec(), OpenMode::Text)],
            window,
            cx,
        );
        assert!(!view.can_open_recent());
        view.open_recent(
            OpenRequest::new(recent.to_vec(), OpenMode::Text),
            window,
            cx,
        );
        assert!(!view.opening.as_ref().unwrap().cancelled());
        assert!(view.queue.is_empty());
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 1);
        let (_, paths) = view.tabs[0].saved_comparison(cx).unwrap();
        assert!(
            paths
                .iter()
                .map(|path| std::path::Path::new(path))
                .eq(ordered.iter().map(PathBuf::as_path))
        );
        assert!(view.can_open_recent());
    });
}

#[gpui_test_core::test]
fn shortcuts_from_window_chrome_target_only_the_active_text_comparison(cx: &mut TestAppContext) {
    use crate::{Notice, search_workspace::SearchScope};

    let dir = tempfile::tempdir().unwrap();
    let paths =
        ["old-l.txt", "old-r.txt", "left.txt", "right.txt"].map(|name| dir.path().join(name));
    let left = "opening\n左侧\ncommon\nsecond left\nend\n";
    let right = "opening\n右侧🧪\ncommon\nsecond right\nend\n";
    for (path, contents) in paths.iter().zip(["old left\n", "old right\n", left, right]) {
        fs::write(path, contents).unwrap();
    }
    let h = Harness::new(cx);
    let old = h.open(cx, OpenRequest::new(paths[..2].to_vec(), OpenMode::Text));
    let active = h.open(cx, OpenRequest::new(paths[2..].to_vec(), OpenMode::Text));
    h.edit(cx, old, Side::Left, "old draft ");
    h.edit(cx, active, Side::Left, "saved ");
    h.edit(cx, active, Side::Right, "saved ");
    let press = |cx: &mut TestAppContext, keys| {
        cx.simulate_keystrokes(h.window, keys);
        h.render(cx);
    };
    let chrome = |cx: &mut TestAppContext| {
        h.update(cx, |view, window, cx| view.focus.focus(window, cx));
        h.render(cx);
    };
    let [save, find, find_all, goto] = if cfg!(target_os = "macos") {
        ["cmd-s", "cmd-f", "cmd-shift-f", "cmd-i"]
    } else {
        ["ctrl-s", "ctrl-f", "ctrl-shift-f", "ctrl-i"]
    };

    chrome(cx);
    press(cx, "f1");
    press(cx, save);
    press(cx, "alt-delete");
    assert_eq!(fs::read_to_string(&paths[2]).unwrap(), left);
    assert_eq!(fs::read_to_string(&paths[3]).unwrap(), right);
    h.update(cx, |view, _, cx| {
        assert!(view.settings.has_overlay());
        assert!(view.tabs[1].text().unwrap().read(cx).notice.is_none());
    });
    press(cx, "escape");

    chrome(cx);
    press(cx, save);
    assert_eq!(
        fs::read_to_string(&paths[2]).unwrap(),
        format!("saved {left}")
    );
    assert_eq!(
        fs::read_to_string(&paths[3]).unwrap(),
        format!("saved {right}")
    );
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "old left\n");
    h.update(cx, |view, _, cx| {
        assert_eq!(view.active, Some(active));
        assert!(view.tabs[0].dirty(cx));
        assert!(!view.tabs[1].dirty(cx));
        view.tabs[1]
            .text()
            .unwrap()
            .update(cx, |text, cx| text.activate_pane(Side::Right, cx));
    });

    chrome(cx);
    press(cx, find);
    h.update(cx, |view, _, cx| {
        assert!(
            view.tabs[1]
                .text()
                .unwrap()
                .read(cx)
                .search_open(SearchScope::Pane(Side::Right))
        );
    });
    press(cx, "escape");
    chrome(cx);
    press(cx, find_all);
    h.update(cx, |view, _, cx| {
        assert!(view.tabs[1].text().unwrap().read(cx).find_all_open());
        assert!(!view.tabs[0].text().unwrap().read(cx).find_all_open());
    });
    chrome(cx);
    press(cx, "escape");
    h.update(cx, |view, _, cx| {
        assert!(!view.tabs[1].text().unwrap().read(cx).find_all_open());
    });
    chrome(cx);
    press(cx, goto);
    h.update(cx, |view, window, cx| {
        assert!(
            view.tabs[1]
                .text()
                .unwrap()
                .read(cx)
                .commands
                .input_has_focus(window, cx)
        );
    });
    press(cx, "escape");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(80));
    chrome(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs[1].text().unwrap().read(cx).change_count(), 2);
    });
    press(cx, "alt-down");
    h.update(cx, |view, _, cx| {
        assert!(view.tabs[1].text().unwrap().read(cx).selected.is_some());
    });
    chrome(cx);
    press(cx, "alt-delete");
    h.update(cx, |view, _, cx| {
        assert!(matches!(
            &view.tabs[1].text().unwrap().read(cx).notice,
            Some(Notice::Trash(confirmation))
                if confirmation.side == Side::Right
                    && std::path::Path::new(confirmation.file.path.as_ref()) == paths[3]
        ));
    });
    assert_eq!(
        fs::read_to_string(&paths[3]).unwrap(),
        format!("saved {right}")
    );
}

#[gpui_test_core::test]
fn global_launch_commands_keep_other_tabs_and_drafts(cx: &mut TestAppContext) {
    use crate::Side;
    let dir = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|name| dir.path().join(name));
    fs::write(&paths[0], "left\n").unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    let original = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.edit(cx, original, Side::Left, "draft ");
    h.update(cx, |view, window, cx| {
        let request = view.recent[0].clone();
        view.open_recent(request, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert_ne!(view.active, Some(original));
        assert!(view.tabs[0].dirty(cx));
        let text = view.tabs[1].text().unwrap().read(cx);
        assert_eq!(text.pane(Side::Left).editor.read(cx).text(), "left\n");
        view.start_comparison(OpenMode::Merge, None, window, cx);
        assert_eq!(view.active, None);
        assert_eq!(view.tabs.len(), 2);
        view.select(Some(original), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let text = view.tabs[0].text().unwrap().read(cx);
        assert_eq!(text.pane(Side::Left).editor.read(cx).text(), "draft left\n");
    });
}

#[gpui_test_core::test]
fn settings_propagate_to_existing_tabs_and_restore_typed_history(cx: &mut TestAppContext) {
    use crate::Side;
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("profile/settings.json");
    let [left, right, hex_left, hex_right] =
        ["左.txt", "右.txt", "a.bin", "b.bin"].map(|name| tmp.path().join(name));
    fs::write(&left, "甲\r\n").unwrap();
    fs::write(&right, "甲\n").unwrap();
    fs::write(&hex_left, [0, 1, 0, 3]).unwrap();
    fs::write(&hex_right, [0, 2, 0, 3]).unwrap();
    let h = Harness::with_settings(
        cx,
        SettingsState::load(Some(SettingsFile::new(profile.clone()))),
    );
    h.render(cx);
    cx.simulate_keystrokes(h.window, "f1");
    h.render(cx);
    h.update(cx, |view, _, _| assert!(view.settings.has_overlay()));
    cx.simulate_keystrokes(h.window, "f1");
    h.render(cx);
    h.update(cx, |view, _, _| assert!(!view.settings.has_overlay()));
    cx.simulate_keystrokes(h.window, "f1");
    h.render(cx);
    cx.simulate_keystrokes(h.window, "escape");
    h.update(cx, |view, _, _| assert!(!view.settings.has_overlay()));

    let pair = OpenRequest::new(vec![left, right], OpenMode::Auto);
    let first = h.open(cx, pair.clone());
    let second = h.open(cx, pair);
    h.update(cx, |view, window, cx| {
        let active = view.tabs.iter().find(|tab| tab.id == second).unwrap();
        let TabView::Text(active) = &active.view else {
            panic!("text tab")
        };
        active.update(cx, |workspace, cx| {
            workspace.run_display_command(crate::ui::DisplayCommand::Wrap, window, cx)
        });
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.settings.data.text.wrap);
        let mut display = view.settings.data.text;
        display.font_size = 17;
        display.whitespace = true;
        display.active_line = true;
        view.apply_preferences(&PreferencesChanged::Text(display), window, cx);
        view.apply_preferences(
            &PreferencesChanged::Compare(ComparePreferences {
                strict_eol: true,
                ..Default::default()
            }),
            window,
            cx,
        );
        view.set_theme(NativeTheme::Dark, window, cx);
        for id in [first, second] {
            let TabView::Text(tab) = &view.tabs.iter().find(|tab| tab.id == id).unwrap().view
            else {
                panic!("text tab")
            };
            let tab = tab.read(cx);
            assert_eq!(tab.display, display);
            assert!(tab.strict_eol);
            assert_eq!(tab.pane(Side::Left).editor.read(cx).text(), "甲\n");
            assert!(!tab.has_unsaved(cx));
        }
    });
    h.open(
        cx,
        OpenRequest::new(vec![hex_left, hex_right], OpenMode::Auto),
    );
    h.update(cx, |view, window, cx| {
        assert!(view.on_window_close(window, cx))
    });
    let saved = SettingsFile::new(profile.clone()).read().unwrap();
    assert_eq!(saved.theme, NativeTheme::Dark);
    assert!(saved.text.wrap && saved.text.active_line && saved.compare.strict_eol);
    assert_eq!(saved.text.font_size, 17);
    assert_eq!(
        saved
            .recent
            .iter()
            .map(|item| item.kind)
            .collect::<Vec<_>>(),
        [RecentKind::Hex, RecentKind::Text]
    );
    assert_eq!(
        saved.window.map(|bounds| (bounds.width, bounds.height)),
        Some((960., 600.))
    );

    let reopened = Harness::with_settings(
        cx,
        SettingsState::load(Some(SettingsFile::new(profile.clone()))),
    );
    let request = reopened.update(cx, |view, _, _| {
        assert!(view.settings.data.text.wrap);
        assert_eq!(view.recent[0].mode, OpenMode::Hex);
        assert!(!view.recent[0].auto_merge && view.recent[0].output.is_none());
        view.recent[0].clone()
    });
    reopened.open(cx, request);
    reopened.update(cx, |view, window, cx| {
        assert!(matches!(view.tabs[0].view, TabView::Hex(_)));
        view.clear_recent(window, cx);
        assert!(view.on_window_close(window, cx));
    });
    assert!(SettingsFile::new(profile).read().unwrap().recent.is_empty());
}

#[gpui_test_core::test]
fn toolbar_menus_update_rules_and_keep_edit_history_across_tabs(cx: &mut TestAppContext) {
    use std::{sync::Arc, time::Duration};

    use gpui_kit::{Modifiers, VisualTestContext};

    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("settings.json");
    fs::write(&profile, br#"{"text":{"alignChanges":false}}"#).unwrap();
    let [left, result, right] =
        ["left.txt", "result.txt", "right.txt"].map(|name| tmp.path().join(name));
    fs::write(&left, "甲\r\n同\r\n").unwrap();
    fs::write(&result, "甲\n\n同\n").unwrap();
    fs::write(&right, "甲\n\n同\n").unwrap();
    let h = Harness::with_settings(
        cx,
        SettingsState::load(Some(SettingsFile::new(profile.clone()))),
    );
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::English, window, cx)
    });
    let pair_id = h.open(
        cx,
        OpenRequest::new(vec![left.clone(), right.clone()], OpenMode::Text),
    );

    // Click the actual toolbar trigger, then operate the native menu with keys.
    let choose = |cx: &mut TestAppContext, slot: usize, keys: &str| {
        let bounds = h.update(cx, |view, _, cx| {
            let tab = view
                .tabs
                .iter()
                .find(|tab| Some(tab.id) == view.active)
                .unwrap();
            tab.text().unwrap().read(cx).test_menu_bounds[slot].get()
        });
        assert!(bounds.size.width > px(0.));
        let mut visual = VisualTestContext::from_window(h.window, cx);
        visual.simulate_click(bounds.center(), Modifiers::default());
        h.render(cx);
        visual.simulate_keystrokes(keys);
        h.render(cx);
    };
    let finish_diff = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(80));
        h.render(cx);
    };
    let pair = h.update(cx, |view, _, cx| {
        let pair = view.tabs[0].text().unwrap().clone();
        assert_eq!(pair.read(cx).change_count(), 1);
        pair
    });
    choose(cx, 0, "down enter"); // Ignore blank lines in a pair.
    finish_diff(cx);
    h.update(cx, |view, _, cx| {
        assert!(view.settings.data.compare.ignore_blank);
        assert_eq!(pair.read(cx).diff.as_ref().unwrap().1.chunks.len(), 0);
    });
    h.edit(cx, pair_id, Side::Left, "草稿🧪 ");
    finish_diff(cx);
    let (editor, selection, versions) = h.update(cx, |_, _, cx| {
        let pair = pair.read(cx);
        let editor = pair.pane(Side::Left).editor.clone();
        let selection = editor.read(cx).selected_range();
        assert!(pair.has_unsaved(cx));
        (editor, selection, pair.revision().unwrap().docs.versions)
    });
    let merge_id = h.open(
        cx,
        OpenRequest::new(vec![left.clone(), result, right], OpenMode::Merge),
    );
    let (merge, before) = h.update(cx, |view, _, cx| {
        let merge = view
            .tabs
            .iter()
            .find(|tab| tab.id == merge_id)
            .unwrap()
            .text()
            .unwrap();
        let before = merge
            .read(cx)
            .merge
            .as_ref()
            .unwrap()
            .diff
            .as_ref()
            .unwrap()
            .1
            .clone();
        (merge.clone(), before)
    });
    choose(cx, 1, "down enter"); // Wrap.
    choose(cx, 1, "down down enter"); // Line numbers.
    choose(cx, 1, "down down down enter"); // Active line.
    choose(cx, 1, "down down down down enter"); // Whitespace.
    choose(cx, 1, "down down down down down enter"); // Align change rows.
    choose(cx, 1, "up enter"); // Larger font.
    choose(cx, 1, "down escape"); // Dismiss without changing wrap.
    h.update(cx, |view, _, cx| {
        let display = view.settings.data.text;
        assert!(display.wrap && display.whitespace && display.active_line && display.align_changes);
        assert!(!display.line_numbers);
        assert_eq!(display.font_size, 14);
        assert_eq!(pair.read(cx).display, display);
        let merge = merge.read(cx);
        assert_eq!(merge.display, display);
        assert!(merge.projected_rows(cx).is_some());
        assert!(Arc::ptr_eq(
            &before,
            &merge.merge.as_ref().unwrap().diff.as_ref().unwrap().1
        ));
    });

    choose(cx, 0, "down enter"); // Merge skips disabled pair rules and selects EOL.
    finish_diff(cx);
    h.update(cx, |view, window, cx| {
        let merge = merge.read(cx);
        let after = merge.merge.as_ref().unwrap().diff.as_ref().unwrap();
        assert!(after.0.compare_eol && !Arc::ptr_eq(&before, &after.1));
        assert!(view.settings.data.compare.strict_eol && view.settings.data.compare.ignore_blank);
        view.flush_settings(window);
        view.select(Some(pair_id), window, cx);
    });
    h.render(cx);
    h.update(cx, |_, _, cx| {
        let pair = pair.read(cx);
        let version = pair.diff.as_ref().unwrap().0.docs;
        assert!(version.compare_eol);
        assert_eq!(version.versions, versions);
        assert_eq!(pair.pane(Side::Left).editor, editor);
        assert_eq!(editor.read(cx).selected_range(), selection);
        assert_eq!(editor.read(cx).text(), "草稿🧪 甲\n同\n");
        assert!(pair.has_unsaved(cx));
    });
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.update(cx, |_, _, cx| {
        assert_eq!(editor.read(cx).text(), "甲\n同\n");
    });
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-shift-z"
        } else {
            "ctrl-y"
        },
    );
    h.update(cx, |_, _, cx| {
        assert_eq!(editor.read(cx).text(), "草稿🧪 甲\n同\n");
        assert!(pair.read(cx).has_unsaved(cx));
    });
    assert_eq!(fs::read_to_string(left).unwrap(), "甲\r\n同\r\n");
    let saved = SettingsFile::new(profile).read().unwrap();
    assert!(
        saved.text.align_changes
            && saved.text.wrap
            && saved.compare.strict_eol
            && saved.compare.ignore_blank
    );
    assert_eq!(saved.text.font_size, 14);
}

#[gpui_test_core::test]
fn opening_a_folder_applies_the_last_scan_rules_even_before_the_first_page(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let roots = ["左", "右"].map(|name| tmp.path().join(name));
    for (root, name, bytes) in [
        (&roots[0], "File.txt", b"old "),
        (&roots[1], "file.txt", b"new "),
    ] {
        fs::create_dir(root).unwrap();
        fs::write(root.join(name), bytes).unwrap();
        fs::write(root.join("ignore.tmp"), b"irrelevant").unwrap();
    }
    let saved = tmp.path().join("folders.meldcmp");
    ccmp_config::write_saved_comparison(
        &saved,
        "Folder",
        &roots.each_ref().map(|root| root.display().to_string()),
    )
    .unwrap();
    for request in [
        OpenRequest::new(roots.to_vec(), OpenMode::Folder),
        OpenRequest::new(roots.to_vec(), OpenMode::Auto),
        OpenRequest::new(vec![saved.clone()], OpenMode::Saved),
    ] {
        let h = Harness::new(cx);
        let mut options = FolderPreferences {
            shallow: true,
            time_resolution_ms: 24 * 60 * 60 * 1000,
            ..Default::default()
        };
        h.update(cx, |view, window, cx| {
            view.enqueue([request], window, cx);
            assert!(view.opening.is_some());
            view.apply_preferences(&PreferencesChanged::Folder(options.clone()), window, cx);
            options.ignore_case = true;
            options.excludes = vec!["*.tmp".into()];
            view.apply_preferences(&PreferencesChanged::Folder(options.clone()), window, cx);
        });
        h.render(cx);
        h.update(cx, |view, _, cx| {
            let [tab] = view.tabs.as_slice() else {
                panic!("only the final folder scan should open a tab");
            };
            let TabView::Folder(folder) = &tab.view else {
                panic!("expected a folder comparison");
            };
            assert_eq!(view.active, Some(tab.id));
            assert!(view.opening.is_none() && view.queue.is_empty() && view.error.is_none());
            let at = folder.read(cx).revision();
            assert_eq!(view.folders.flat(at, 0, false).unwrap().total, 1);
            assert_eq!(view.folders.flat(at, 0, true).unwrap().total, 0);
            assert_eq!(view.settings.data.folder, options);
        });
    }
}

#[gpui_test_core::test]
fn folder_rule_restart_replaces_late_results_and_can_still_be_cancelled(cx: &mut TestAppContext) {
    use super::{Loaded, OpenJob, OpenOrigin, PendingFolder};
    use gpui_kit::{Modifiers, VisualTestContext};

    let tmp = tempfile::tempdir().unwrap();
    let roots = ["left", "right"].map(|name| tmp.path().join(name));
    for (root, bytes) in roots.iter().zip([b"old ", b"new "]) {
        fs::create_dir(root).unwrap();
        fs::write(root.join("difference.txt"), bytes).unwrap();
        fs::write(root.join("ignore.tmp"), b"irrelevant").unwrap();
    }
    for cancel_restart in [false, true] {
        let h = Harness::new(cx);
        let request = OpenRequest::new(roots.to_vec(), OpenMode::Folder);
        let (pages, inbox) = async_channel::bounded(1);
        let (complete, result) = async_channel::bounded(1);
        let (before, old) = h.update(cx, |view, window, cx| {
            let store = view.folders.clone();
            let summary = store.open(roots.to_vec(), Default::default()).unwrap();
            let before = summary.revision();
            assert_eq!(store.flat(before, 0, true).unwrap().total, 1);
            let work = cx.background_spawn(async move { result.recv().await.unwrap() });
            view.observe_open(
                Opening::new(Some(OpenOrigin::Home(view.home.epoch))),
                inbox,
                work,
                window,
                cx,
            );
            (
                before,
                PendingFolder {
                    children: None,
                    store,
                    summary: Some(summary),
                },
            )
        });
        pages
            .try_send(folder_preview(
                roots.to_vec(),
                ccmp_service::FolderRootListing {
                    complete: true,
                    observed: 0,
                    rows: vec![],
                },
            ))
            .unwrap();
        h.render(cx);
        h.update(cx, |view, window, cx| {
            let mut options = FolderPreferences {
                iso_dates: true,
                show_permissions: true,
                time_resolution_ms: 1000,
                ..Default::default()
            };
            view.apply_preferences(&PreferencesChanged::Folder(options.clone()), window, cx);
            assert!(!view.opening.as_ref().unwrap().cancelled());
            assert!(view.visible_opening_list(cx).is_some());
            options.excludes = vec!["*.tmp".into()];
            view.apply_preferences(&PreferencesChanged::Folder(options.clone()), window, cx);
            assert!(view.opening.as_ref().unwrap().restart_folder);
            assert!(view.opening.as_ref().unwrap().cancelled());
            assert!(view.visible_opening_list(cx).is_none());
            options.shallow = true;
            options.time_resolution_ms = 24 * 60 * 60 * 1000;
            view.apply_preferences(&PreferencesChanged::Folder(options), window, cx);
            assert!(
                view.queue.is_empty(),
                "the restart waits for the running scan"
            );
            if !cancel_restart {
                view.enqueue_jobs([OpenJob::Blank], window, cx);
            }
        });
        h.render(cx);
        if cancel_restart {
            let at = h.update(cx, |view, _, _| {
                let bounds = view.chrome_bounds[5].get();
                assert!(bounds.size.width > px(1.));
                bounds.center()
            });
            VisualTestContext::from_window(h.window, cx).simulate_click(at, Modifiers::default());
            h.update(cx, |view, _, _| {
                assert!(!view.opening.as_ref().unwrap().restart_folder);
            });
        }
        drop(pages);
        assert!(
            complete
                .try_send(Ok((request, Loaded::Folder(old))))
                .is_ok()
        );
        h.render(cx);
        h.update(cx, |view, _, cx| {
            assert!(view.active.is_none() && view.opening.is_none() && view.queue.is_empty());
            assert!(view.home.error.is_none() && view.error.is_none());
            assert!(view.folders.flat(before, 0, false).is_err());
            if cancel_restart {
                assert!(view.tabs.is_empty() && view.recent.is_empty());
            } else {
                let [tab] = view.tabs.as_slice() else {
                    panic!("expected one restarted scan")
                };
                let TabView::Folder(folder) = &tab.view else {
                    panic!("expected folder view")
                };
                let at = folder.read(cx).revision();
                assert_ne!(at.session_id, before.session_id);
                assert_eq!(view.folders.flat(at, 0, false).unwrap().total, 1);
                assert_eq!(view.folders.flat(at, 0, true).unwrap().total, 0);
                assert_eq!(view.recent.len(), 1);
            }
        });
    }
}

#[gpui_test_core::test]
fn folder_preferences_rescan_the_active_folder_and_preserve_background_tabs(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let roots = [tmp.path().join("left"), tmp.path().join("right")];
    for root in &roots {
        fs::create_dir_all(root.join("build")).unwrap();
        fs::write(root.join("keep.txt"), "same").unwrap();
        fs::write(root.join("hide.tmp"), "hidden by default").unwrap();
        fs::write(root.join("hide.log"), "hidden by default").unwrap();
        fs::write(root.join("build/generated.txt"), "hidden by default").unwrap();
    }
    let h = Harness::new(cx);
    let request = OpenRequest::new(roots.to_vec(), OpenMode::Folder);
    let defaults = FolderPreferences {
        excludes: vec!["*.{log,tmp}".into(), "**/build/**".into()],
        iso_dates: true,
        show_permissions: true,
        ..Default::default()
    };
    h.update(cx, |view, window, cx| {
        view.apply_preferences(&PreferencesChanged::Folder(defaults), window, cx)
    });
    let background_id = h.open(cx, request.clone());
    h.open(cx, request.clone());
    let (background, active) = h.update(cx, |workbench, window, cx| {
        let [background, active] =
            [&workbench.tabs[0], &workbench.tabs[1]].map(|tab| match &tab.view {
                TabView::Folder(folder) => folder.read(cx).revision(),
                _ => panic!("expected a folder comparison"),
            });
        for at in [background, active] {
            assert_eq!(workbench.folders.flat(at, 0, false).unwrap().total, 1);
        }
        workbench.apply_preferences(
            &PreferencesChanged::Folder(FolderPreferences::default()),
            window,
            cx,
        );
        (background, active)
    });
    h.render(cx);
    let rescanned = h.update(cx, |workbench, window, cx| {
        let TabView::Folder(folder) = &workbench.tabs[1].view else {
            panic!("expected an active folder")
        };
        let at = folder.read(cx).revision();
        assert_eq!(at.session_id, active.session_id);
        assert_eq!(at.scan_revision, active.scan_revision + 1);
        assert!(workbench.folders.flat(active, 0, false).is_err());
        assert_eq!(workbench.folders.flat(at, 0, false).unwrap().total, 4);
        assert_eq!(
            workbench.folders.flat(background, 0, false).unwrap().total,
            1
        );
        let display_only = FolderPreferences {
            iso_dates: true,
            show_permissions: true,
            ..FolderPreferences::default()
        };
        workbench.apply_preferences(&PreferencesChanged::Folder(display_only), window, cx);
        at
    });
    h.render(cx);
    h.update(cx, |workbench, window, cx| {
        assert_eq!(
            workbench.folders.flat(rescanned, 0, false).unwrap().total,
            4
        );
        workbench.select(Some(background_id), window, cx);
    });
    h.render(cx);
    h.update(cx, |workbench, _, _| {
        assert_eq!(
            workbench.folders.flat(background, 0, false).unwrap().total,
            1
        );
    });
    h.open(cx, request);
    h.update(cx, |workbench, _, cx| {
        let TabView::Folder(folder) = &workbench.tabs[2].view else {
            panic!("expected a new folder")
        };
        let at = folder.read(cx).revision();
        assert_eq!(at.scan_revision, 1);
        assert_eq!(workbench.folders.flat(at, 0, false).unwrap().total, 4);
    });
}

#[gpui_test_core::test]
fn folder_workspace_uses_the_shared_composer_and_preserves_the_original_selection(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Modifiers, VisualTestContext};
    let tmp = tempfile::tempdir().unwrap();
    let roots = ["左", "中", "右"].map(|name| tmp.path().join(name));
    for root in &roots {
        fs::create_dir(root).unwrap();
        fs::write(root.join("main.rs"), b"fn main() {}").unwrap();
    }
    let h = Harness::new(cx);
    let original = h.open(cx, OpenRequest::new(roots[..2].to_vec(), OpenMode::Folder));
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::English, window, cx)
    });
    h.render(cx);
    cx.simulate_keystrokes(h.window, "home right space");
    h.render(cx);
    let origin = h.update(cx, |view, _, _| {
        let TabView::Folder(folder) = &view.tabs[0].view else {
            panic!("folder tab")
        };
        folder.clone()
    });
    let click = |cx: &mut TestAppContext| {
        let center = h.update(cx, |_, window, cx| {
            let bounds = origin.read(cx).picker_controls[0].get();
            assert!(bounds.size.width >= px(20.) && bounds.size.height >= px(16.));
            assert!(bounds.left() >= px(0.) && bounds.right() <= window.viewport_size().width);
            bounds.center()
        });
        let mut visual = VisualTestContext::from_window(h.window, cx);
        visual.simulate_click(center, Modifiers::default());
        h.render(cx);
    };
    click(cx);
    assert!(!cx.did_prompt_for_paths());
    h.update(cx, |view, window, cx| {
        assert!(view.active.is_none() && view.tabs.len() == 1);
        view.assign_home(Some(1), vec![roots[0].clone()], window, cx);
        view.select(Some(original), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.active, Some(original));
        let (name, side, _, marked, _) = origin.read(cx).list_snapshot();
        assert_eq!((name, side, marked), (Some("main.rs"), Some(1), 1));
    });
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::Chinese, window, cx);
    });
    h.resize(cx, px(540.), px(600.));
    click(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.active.is_none() && view.tabs.len() == 1);
        view.assign_home(Some(2), vec![roots[1].clone()], window, cx);
        view.assign_home(Some(0), vec![roots[2].clone()], window, cx);
        view.assign_home(Some(1), vec![roots[0].clone()], window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let TabView::Folder(folder) = &view.tabs[1].view else {
            panic!("three roots")
        };
        let actual: Vec<_> = folder.read(cx).roots().iter().map(PathBuf::from).collect();
        assert_eq!(
            actual,
            [roots[2].clone(), roots[0].clone(), roots[1].clone()]
        );
    });
}

#[gpui_test_core::test]
fn folder_batch_marks_follow_opened_tabs_and_survive_interrupted_navigation(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let roots = [tmp.path().join("left"), tmp.path().join("right")];
    for root in &roots {
        fs::create_dir(root).unwrap();
        for name in ["a.txt", "b.txt"] {
            fs::write(root.join(name), root.to_string_lossy().as_bytes()).unwrap();
        }
    }
    fs::write(roots[0].join("z-only-left.txt"), "single side").unwrap();
    let h = Harness::new(cx);
    let source = h.open(cx, OpenRequest::new(roots.to_vec(), OpenMode::Folder));
    let folder = h.update(cx, |view, _, _| match &view.tabs[0].view {
        TabView::Folder(folder) => folder.clone(),
        _ => panic!("expected directory comparison"),
    });
    h.render(cx);
    // Re-marking the first file moves it to the end of the user's queue.
    cx.simulate_keystrokes(h.window, "end space");
    h.update(cx, |_, _, cx| {
        let (name, _, _, marks, _) = folder.read(cx).list_snapshot();
        assert_eq!((name, marks), (Some("z-only-left.txt"), 1));
    });
    cx.simulate_keystrokes(h.window, "home space down space up space space");
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(folder.read(cx).list_snapshot().3, 3);
        folder.update(cx, |f, cx| f.open_marked(window, cx));
        // Leave and return before the resolver can publish on the UI thread.
        view.select(None, window, cx);
        view.select(Some(source), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(folder.read(cx).list_snapshot().3, 3);
        assert!(!folder.read(cx).is_busy());
        folder.update(cx, |f, cx| f.open_marked(window, cx));
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 3);
        assert_eq!(view.active, Some(view.tabs[2].id));
        for (tab, name) in view.tabs[1..].iter().zip(["b.txt", "a.txt"]) {
            assert_eq!(view.folder_origin(tab), Some(source));
            assert_eq!(
                tab.text()
                    .unwrap()
                    .read(cx)
                    .pane(Side::Left)
                    .doc
                    .as_ref()
                    .unwrap()
                    .name,
                name
            );
        }
        assert_eq!(folder.read(cx).list_snapshot().3, 1);
        view.select(Some(source), window, cx);
    });
    h.render(cx);

    // Start one real load and queue a second. Navigation must discard both
    // the late result and any queued error without modifying history.
    for first in ["a.txt", "removed.txt"] {
        h.update(cx, |view, window, cx| {
            let event = super::OpenFolderFiles {
                navigation: view.navigation.get(),
                revision: folder.read(cx).revision(),
                files: [first, "b.txt"]
                    .map(|name| {
                        let paths = roots.iter().map(|root| root.join(name)).collect();
                        (OpenRequest::new(paths, OpenMode::AutoFiles), None)
                    })
                    .to_vec(),
            };
            view.open_folder_files(source, &event, window, cx);
            assert!(view.opening.is_some() && view.queue.len() == 1);
            view.select(None, window, cx);
        });
        h.render(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.tabs.len(), 3);
            assert!(view.active.is_none() && view.error.is_none());
            assert!(view.opening.is_none() && view.queue.is_empty());
            view.select(Some(source), window, cx);
        });
        h.render(cx);
    }
}

#[gpui_test_core::test]
fn folder_batch_stops_after_invalid_three_way_input_and_retries_the_remaining_marks(
    cx: &mut TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let roots = ["left", "middle", "right"].map(|name| temp.path().join(name));
    let names = [
        "00-conflict.txt",
        "01-partial.txt",
        "02-invalid.bin",
        "03-later.txt",
    ];
    for root in &roots {
        fs::create_dir(root).unwrap();
        fs::write(root.join(names[2]), b"\0binary\xff").unwrap();
        fs::write(root.join(names[3]), b"later").unwrap();
    }
    fs::write(roots[0].join(names[0]), b"left file").unwrap();
    fs::create_dir(roots[1].join(names[0])).unwrap();
    fs::write(roots[2].join(names[0]), b"right file").unwrap();
    fs::write(roots[1].join(names[1]), b"middle file").unwrap();
    fs::write(roots[2].join(names[1]), b"other right file").unwrap();

    let h = Harness::new(cx);
    let source = h.open(cx, OpenRequest::new(roots.to_vec(), OpenMode::Folder));
    let folder = h.update(cx, |view, _, _| match &view.tabs[0].view {
        TabView::Folder(folder) => folder.clone(),
        _ => panic!("expected directory comparison"),
    });
    cx.simulate_keystrokes(h.window, "home space down space down space down space");
    h.render(cx);
    h.update(cx, |_, window, cx| {
        assert_eq!(folder.read(cx).list_snapshot().3, 4);
        folder.update(cx, |view, cx| view.open_marked(window, cx));
    });
    h.render(cx);

    h.update(cx, |view, window, cx| {
        assert!(
            view.error
                .as_ref()
                .is_some_and(|error| error.contains(names[2]))
        );
        assert!(view.opening.is_none() && view.queue.is_empty());
        assert_eq!(view.tabs.len(), 3);
        assert_eq!(folder.read(cx).list_snapshot().3, 2);
        for (tab, paths, values) in [
            (
                &view.tabs[1],
                [roots[0].join(names[0]), roots[2].join(names[0])],
                ["left file", "right file"],
            ),
            (
                &view.tabs[2],
                [roots[1].join(names[1]), roots[2].join(names[1])],
                ["middle file", "other right file"],
            ),
        ] {
            assert_eq!(view.folder_origin(tab), Some(source));
            let text = tab.text().unwrap().read(cx);
            assert!(text.merge.is_none());
            for (side, (path, value)) in Side::ALL.into_iter().zip(paths.into_iter().zip(values)) {
                let pane = text.pane(side);
                let doc = pane.doc.as_ref().unwrap();
                assert_eq!(
                    fs::canonicalize(&doc.path).unwrap(),
                    fs::canonicalize(path).unwrap()
                );
                assert_eq!(pane.editor.read(cx).text(), value);
            }
        }
        assert_eq!(view.active, Some(view.tabs[2].id));
        assert!(view.back_to_folder(view.tabs[2].id, window, cx));
    });

    for (index, root) in roots.iter().enumerate() {
        fs::write(root.join(names[2]), format!("now text {index}")).unwrap();
    }
    h.update(cx, |_, window, cx| {
        folder.update(cx, |view, cx| view.open_marked(window, cx));
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert!(view.error.is_none());
        assert_eq!(view.tabs.len(), 5);
        assert_eq!(folder.read(cx).list_snapshot().3, 0);
        for (tab, name) in view.tabs[3..].iter().zip(&names[2..]) {
            let text = tab.text().unwrap().read(cx);
            assert!(text.merge.is_some());
            for (side, root) in Side::MERGE.into_iter().zip(&roots) {
                let path = &text.pane(side).doc.as_ref().unwrap().path;
                assert_eq!(
                    fs::canonicalize(path).unwrap(),
                    fs::canonicalize(root.join(name)).unwrap()
                );
            }
        }
    });
}

#[gpui_test_core::test]
fn cancelling_folder_batch_does_not_cancel_an_independent_open_from_the_same_scan(
    cx: &mut TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let roots = ["left", "right"].map(|name| temp.path().join(name));
    for root in &roots {
        fs::create_dir(root).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(root.join(name), name).unwrap();
        }
    }
    let h = Harness::new(cx);
    let source = h.open(cx, OpenRequest::new(roots.to_vec(), OpenMode::Folder));
    h.update(cx, |view, window, cx| {
        let TabView::Folder(folder) = &view.tabs[0].view else {
            panic!("expected folder comparison");
        };
        let revision = folder.read(cx).revision();
        let navigation = view.navigation.get();
        let open = |names: &[&str]| super::OpenFolderFiles {
            navigation,
            revision,
            files: names
                .iter()
                .map(|name| {
                    let paths = roots.iter().map(|root| root.join(name)).collect();
                    (OpenRequest::new(paths, OpenMode::AutoFiles), None)
                })
                .collect(),
        };
        view.open_folder_files(source, &open(&["a.txt", "b.txt"]), window, cx);
        view.open_folder_files(source, &open(&["c.txt"]), window, cx);
        assert_eq!(view.queue.len(), 2);
        view.cancel_opening(cx);
        assert!(view.opening.as_ref().unwrap().cancelled());
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert!(view.error.is_none());
        assert!(view.opening.is_none() && view.queue.is_empty());
        assert_eq!(view.tabs.len(), 2);
        let tab = &view.tabs[1];
        assert_eq!(view.active, Some(tab.id));
        assert_eq!(view.folder_origin(tab), Some(source));
        let text = tab.text().unwrap().read(cx);
        for side in Side::ALL {
            assert_eq!(text.pane(side).doc.as_ref().unwrap().name, "c.txt");
            assert_eq!(text.pane(side).editor.read(cx).text(), "c.txt");
        }
    });
}

#[gpui_test_core::test]
fn return_to_source_folder_restores_its_list_and_keeps_the_child_draft(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let roots = [tmp.path().join("left"), tmp.path().join("right")];
    for root in &roots {
        fs::create_dir_all(root.join("nested")).unwrap();
        for index in 0..64 {
            fs::write(root.join(format!("nested/{index:02}.txt")), b"same").unwrap();
        }
    }
    let left = roots[0].join("nested/63.txt");
    fs::write(&left, b"left").unwrap();
    let h = Harness::new(cx);
    let source = h.open(cx, OpenRequest::new(roots.to_vec(), OpenMode::Folder));
    h.render(cx);
    cx.simulate_keystrokes(h.window, "home enter");
    h.render(cx);
    cx.simulate_keystrokes(h.window, "end right space");
    h.render(cx);
    let origin = h.update(cx, |view, _, _| {
        let TabView::Folder(origin) = &view.tabs[0].view else {
            panic!("expected source folder")
        };
        origin.clone()
    });
    let (scroll_before, revision) = h.update(cx, |_, _, cx| {
        let (name, side, scroll, marked, revision) = origin.read(cx).list_snapshot();
        assert_eq!((name, side, marked), (Some("63.txt"), Some(1), 1));
        assert!(scroll < px(0.));
        (scroll, revision)
    });
    cx.simulate_keystrokes(h.window, "enter");
    h.render(cx);
    let child = h.update(cx, |view, _, _| {
        let id = view.active.unwrap();
        assert_ne!(id, source);
        assert_eq!(view.folder_origin(&view.tabs[1]), Some(source));
        id
    });
    h.edit(cx, child, Side::Left, "草稿");
    let other_folder = h.open(cx, OpenRequest::new(roots.to_vec(), OpenMode::Folder));
    assert_ne!(other_folder, source);
    h.update(cx, |view, window, cx| view.select(Some(child), window, cx));
    h.render(cx);
    cx.simulate_keystrokes(h.window, "alt-home");
    for _ in 0..2 {
        h.render(cx);
    }
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(source));
        let folder = origin.read(cx);
        assert_eq!(
            folder.list_snapshot(),
            (Some("63.txt"), Some(1), scroll_before, 1, revision)
        );
        assert!(folder.list_focus_handle().is_focused(window));
        assert!(view.tabs[1].dirty(cx));
        view.select(Some(child), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.tabs[1].dirty(cx));
        assert_eq!(fs::read(&left).unwrap(), b"left");
        view.request_close(source, window, cx);
        assert!(!view.back_to_folder(child, window, cx));
        assert_eq!(view.active, Some(child));
        assert!(view.tabs[0].dirty(cx));
    });
}

#[gpui_test_core::test]
fn reload_in_a_background_tab_keeps_its_view_and_the_current_editor_focus(cx: &mut TestAppContext) {
    use crate::{Busy, Replace};
    use gpui_kit::Focusable;

    let mut settings = SettingsState::load(None);
    settings.data.text.align_changes = false;
    let h = Harness::with_settings(cx, settings);
    let dir = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt", "notes.txt"].map(|name| dir.path().join(name));
    let original = "标题🧪\n".repeat(160);
    fs::write(&paths[0], &original).unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    fs::write(&paths[2], "notes\n").unwrap();
    let first = h.open(cx, OpenRequest::new(paths[..2].to_vec(), OpenMode::Text));
    let second = h.open(cx, OpenRequest::new(paths[1..].to_vec(), OpenMode::Text));
    h.edit(cx, second, Side::Left, "草稿🧪 ");
    h.update(cx, |view, window, cx| view.select(Some(first), window, cx));
    h.render(cx);

    let (left, other) = h.update(cx, |view, _, cx| {
        let left = view.tabs[0]
            .text()
            .unwrap()
            .read(cx)
            .pane(Side::Left)
            .editor
            .clone();
        let other = view.tabs[1]
            .text()
            .unwrap()
            .read(cx)
            .pane(Side::Left)
            .editor
            .clone();
        (left, other)
    });
    let start = "标题🧪\n".len() * 40;
    let range = start..start + "标题🧪".len();
    h.update(cx, |_, _, cx| {
        left.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(range.clone(), true, cx);
            editor.set_scroll_offset(point(px(0.), px(-760.)), cx);
        });
    });
    h.render(cx);
    let point_before = h.update(cx, |_, _, cx| left.read(cx).scroll_offset());
    assert!(point_before.y < px(0.));
    let on_disk = format!("\u{feff}{}", original.replace('\n', "\r\n"));
    fs::write(&paths[0], &on_disk).unwrap();
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |text, cx| {
            text.request_replace(Replace::Reload(Side::Left, None), window, cx);
            assert!(matches!(text.busy, Some(Busy::Reading)));
        });
        view.select(Some(second), window, cx);
    });
    for _ in 0..3 {
        h.render(cx);
    }
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(second));
        assert!(other.read(cx).focus_handle(cx).is_focused(window));
        assert_eq!(other.read(cx).text(), "草稿🧪 right\n");
        let reloaded = view.tabs[0].text().unwrap().read(cx);
        assert!(reloaded.busy.is_none());
        assert_eq!(reloaded.pane(Side::Left).doc.as_ref().unwrap().eol, "crlf");
    });
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    cx.simulate_keystrokes(h.window, undo);
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(other.read(cx).text(), "right\n");
        view.select(Some(first), window, cx);
    });
    h.render(cx);
    h.update(cx, |_, window, cx| {
        let editor = left.read(cx);
        assert!(editor.focus_handle(cx).is_focused(window));
        assert_eq!(editor.selected_range(), range);
        assert!(editor.is_selection_reversed());
        assert_eq!(editor.scroll_offset(), point_before);
        assert_eq!(editor.text(), original.as_str());
    });
    assert_eq!(fs::read(&paths[0]).unwrap(), on_disk.as_bytes());
    assert_eq!(fs::read(&paths[1]).unwrap(), b"right\n");
}

#[gpui_test_core::test]
fn closing_the_active_tab_returns_to_the_most_recently_used_comparison(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let paths = [temp.path().join("left.txt"), temp.path().join("right.txt")];
    fs::write(&paths[0], "left\n").unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    let [first, second, third] =
        std::array::from_fn(|_| h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto)));

    h.update(cx, |view, window, cx| view.select(Some(first), window, cx));
    h.render(cx);
    h.update(cx, |view, window, cx| view.select(Some(second), window, cx));
    h.render(cx);

    h.update(cx, |view, window, cx| {
        view.request_close(second, window, cx);
        assert_eq!(view.active, Some(first));
        assert_eq!(view.tabs.len(), 2);
        view.request_close(third, window, cx);
        assert_eq!(view.active, Some(first));
        view.request_close(first, window, cx);
        assert_eq!(view.active, None);
        assert!(view.tabs.is_empty());
    });
}

#[gpui_test_core::test]
fn tab_switch_keeps_editor_history_and_save_close_checks_the_actual_versions(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let paths = [tmp.path().join("left.txt"), tmp.path().join("right.txt")];
    fs::write(&paths[0], "left\n").unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    let first = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto));
    h.edit(cx, first, Side::Left, "甲");
    let first_doc = h.update(cx, |view, _, cx| {
        let TabView::Text(first) = &view.tabs[0].view else {
            panic!("text tab")
        };
        let pane = first.read(cx).pane(Side::Left);
        assert_eq!(pane.editor.read(cx).selected_range(), 3..3);
        pane.doc.as_ref().unwrap().doc_id
    });
    let second = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto));
    assert_ne!(first, second);
    h.update(cx, |view, window, cx| view.select(Some(first), window, cx));
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let TabView::Text(first) = &view.tabs[0].view else {
            panic!("text tab")
        };
        let pane = first.read(cx).pane(Side::Left);
        assert_eq!(pane.editor.read(cx).selected_range(), 3..3);
        assert_eq!(pane.editor.read(cx).text(), "甲left\n");
    });
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.update(cx, |view, _, _| {
        assert_eq!(view.state.text(first_doc).unwrap(), "left\n")
    });
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-shift-z"
        } else {
            "ctrl-y"
        },
    );
    h.update(cx, |view, _, _| {
        assert_eq!(view.state.text(first_doc).unwrap(), "甲left\n")
    });
    h.edit(cx, first, Side::Right, "乙");
    h.update(cx, |view, window, cx| {
        view.request_close(first, window, cx);
        let prompt = view.confirm_close.clone().unwrap();
        assert!(matches!(prompt.target, CloseTarget::Tab(id) if id == first));
        view.confirm_close_drafts(&prompt, true, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.active, Some(second));
        assert_eq!(view.tabs.len(), 1);
        assert!(view.state.view(first_doc).is_err());
    });
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "甲left\n");
    assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "乙right\n");

    // The other tab still has the old fingerprints. Save-and-close must
    // leave it open rather than overwrite the edits just saved by the first.
    h.edit(cx, second, Side::Left, "丙");
    h.update(cx, |view, window, cx| {
        view.request_close(second, window, cx);
        let prompt = view.confirm_close.clone().unwrap();
        view.confirm_close_drafts(&prompt, true, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let TabView::Text(second) = &view.tabs[0].view else {
            panic!("text tab")
        };
        assert!(matches!(
            second
                .read(cx)
                .save_issue_at(Side::Left)
                .map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::ExternalChange { .. }))
        ));
        assert!(second.read(cx).has_unsaved(cx));
    });
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "甲left\n");
    let retry = |cx: &mut TestAppContext| {
        h.update(cx, |workbench, window, cx| {
            workbench.tabs[0].text().unwrap().update(cx, |ws, cx| {
                ws.save(Side::Left, true, false, window, cx);
            });
        });
        assert!(cx.did_prompt_for_new_path());
    };
    retry(cx);
    cx.simulate_new_path_selection(|_| None);
    h.render(cx);
    h.update(cx, |workbench, _, cx| {
        let ws = workbench.tabs[0].text().unwrap().read(cx);
        assert!(ws.has_unsaved(cx));
        assert_eq!(ws.pane(Side::Left).editor.read(cx).text(), "丙left\n");
    });
    let copy = tmp.path().join("丙的副本.txt");
    retry(cx);
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    h.render(cx);
    h.update(cx, |workbench, _, cx| {
        let ws = workbench.tabs[0].text().unwrap().read(cx);
        assert!(!ws.has_unsaved(cx));
        assert_eq!(
            PathBuf::from(&ws.pane(Side::Left).doc.as_ref().unwrap().path),
            copy
        );
        assert_eq!(
            PathBuf::from(&ws.pane(Side::Right).doc.as_ref().unwrap().path),
            paths[1]
        );
    });
    assert_eq!(fs::read_to_string(copy).unwrap(), "丙left\n");
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "甲left\n");
    assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "乙right\n");
}

#[gpui_test_core::test]
fn automatic_hex_detection_and_explicit_text_open_make_separate_tabs(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let paths = [tmp.path().join("left.bin"), tmp.path().join("right.bin")];
    fs::write(&paths[0], b"A\0B").unwrap();
    fs::write(&paths[1], b"A\0C!").unwrap();
    let h = Harness::new(cx);
    h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto));
    h.update(cx, |view, _, cx| {
        let TabView::Hex(hex) = &view.tabs[0].view else {
            panic!("auto opens binary")
        };
        let comparison = hex.read(cx).comparison().unwrap();
        assert_eq!(comparison.changed_bytes(), 2);
        assert_eq!(comparison.row(0).unwrap().mask, 0b1100);
    });
    h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert!(matches!(view.tabs[0].view, TabView::Hex(_)));
        let TabView::Text(text) = &view.tabs[1].view else {
            panic!("explicit text override")
        };
        assert!(text.read(cx).panes[0].doc.as_ref().unwrap().lossy);
    });
}

#[gpui_test_core::test]
fn replacing_a_text_input_with_binary_opens_hex_without_losing_the_original(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let [left, right, binary] =
        ["left.txt", "right.txt", "replacement.zip"].map(|name| tmp.path().join(name));
    fs::write(&left, b"left\n").unwrap();
    fs::write(&right, b"right\n").unwrap();
    fs::write(&binary, b"PK\x03\x04\0A").unwrap();
    let h = Harness::new(cx);
    let id = h.open(
        cx,
        OpenRequest::new(vec![left.clone(), right.clone()], OpenMode::Auto),
    );
    let original = h.update(cx, |view, _, _| view.tabs[0].text().unwrap().clone());
    let document = h.update(cx, |_, _, cx| {
        original
            .read(cx)
            .pane(Side::Left)
            .doc
            .as_ref()
            .unwrap()
            .doc_id
    });

    for (index, dirty) in [false, true].into_iter().enumerate() {
        if dirty {
            h.update(cx, |view, window, cx| view.select(Some(id), window, cx));
            h.edit(cx, id, Side::Left, "draft ");
        }
        h.update(cx, |_, window, cx| {
            original.update(cx, |view, cx| view.pick(Side::Left, window, cx));
        });
        cx.simulate_path_prompt_response(|_| Some(vec![binary.clone()]));
        h.render(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.tabs.len(), index + 2);
            let old = original.read(cx);
            let pane = old.pane(Side::Left);
            assert_eq!(pane.doc.as_ref().unwrap().doc_id, document);
            assert!(!pane.readonly());
            assert_eq!(old.has_unsaved(cx), dirty);
            assert_eq!(
                pane.editor.read(cx).text(),
                if dirty { "draft left\n" } else { "left\n" }
            );
            let tab = view.tabs.last().unwrap();
            assert_eq!(view.active, Some(tab.id));
            let TabView::Hex(hex) = &tab.view else {
                panic!("expected a hex comparison")
            };
            let comparison = hex.read(cx).comparison().unwrap();
            assert_eq!(comparison.paths(), &[binary.clone(), right.clone()]);
            assert_eq!(
                comparison.row(0).unwrap().bytes,
                [b"PK\x03\x04\0A".as_slice(), b"right\n".as_slice()]
            );
            assert_eq!(view.recent[0].mode, OpenMode::Hex);
        });
    }
    assert_eq!(fs::read(&left).unwrap(), b"left\n");

    let forced = h.open(cx, OpenRequest::new(vec![left, right], OpenMode::Text));
    h.update(cx, |view, window, cx| {
        let text = view.tabs.last().unwrap().text().unwrap();
        text.update(cx, |view, cx| {
            view.open_input(Side::Right, binary.clone(), window, cx)
        });
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 4);
        assert_eq!(view.active, Some(forced));
        let text = view.tabs.last().unwrap().text().unwrap().read(cx);
        assert!(text.force_text);
        assert!(text.pane(Side::Right).doc.as_ref().unwrap().lossy);
    });
}

#[gpui_test_core::test]
fn replacing_a_pane_with_an_image_routes_two_image_paths_to_the_image_view(
    cx: &mut TestAppContext,
) {
    use image::{Rgba, RgbaImage};

    let tmp = tempfile::tempdir().unwrap();
    let [left, right, replacement] =
        ["left.txt", "right.png", "replacement.png"].map(|name| tmp.path().join(name));
    fs::write(&left, "left\n").unwrap();
    fs::write(&right, "text with an image extension\n").unwrap();
    RgbaImage::from_pixel(2, 2, Rgba([10, 20, 30, 255]))
        .save(&replacement)
        .unwrap();
    let h = Harness::new(cx);
    h.open(
        cx,
        OpenRequest::new(vec![left, right.clone()], OpenMode::Auto),
    );
    let original = h.update(cx, |view, _, _| view.tabs[0].text().unwrap().clone());
    RgbaImage::from_pixel(2, 2, Rgba([0, 0, 0, 255]))
        .save(&right)
        .unwrap();
    h.update(cx, |_, window, cx| {
        original.update(cx, |view, cx| {
            view.open_input(Side::Left, replacement.clone(), window, cx)
        });
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(
            original.read(cx).pane(Side::Right).editor.read(cx).text(),
            "text with an image extension\n"
        );
        let TabView::Image(image) = &view.tabs[1].view else {
            panic!("expected an image comparison")
        };
        let recent = image.read(cx).recent().unwrap();
        assert_eq!(recent.paths, [replacement, right]);
        assert_eq!(view.active, Some(view.tabs[1].id));
    });
}

#[gpui_test_core::test]
fn recent_decoders_survive_reload_hex_switch_and_profile_restart(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("profile.json");
    let paths = ["自动.txt", "中文.txt", "远端.txt"].map(|name| tmp.path().join(name));
    fs::write(&paths[0], "左").unwrap();
    fs::write(&paths[1], b"\xa1\xa4\xd6\xd0\xce\xc4").unwrap();
    fs::write(&paths[2], b"\0R\0!").unwrap();
    let decoder = |label| {
        crate::DECODERS
            .iter()
            .position(|name| *name == label)
            .unwrap()
    };
    let h = Harness::with_settings(
        cx,
        SettingsState::load(Some(SettingsFile::new(profile.clone()))),
    );
    let pair = h.open(cx, OpenRequest::new(paths[..2].to_vec(), OpenMode::Text));
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |ws, cx| {
            ws.choose_decoder(Side::Right, decoder("EUC-CN"), window, cx);
        });
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.recent[0].decoders, [0, decoder("EUC-CN"), 0])
    });
    h.switch_format(cx, pair, PairFormat::Hex);
    h.switch_format(cx, pair, PairFormat::Text);
    let mut merge = OpenRequest::new(paths.to_vec(), OpenMode::Merge);
    merge.decoders = [0, decoder("EUC-CN"), decoder("UTF-16BE")];
    h.open(cx, merge);
    h.update(cx, |view, window, _| view.flush_settings(window));
    // A profile may spell detection explicitly alongside the other panes' decoders.
    let mut stored: serde_json::Value =
        serde_json::from_slice(&fs::read(&profile).unwrap()).unwrap();
    let recent = stored["recent"].as_array_mut().unwrap();
    for entry in recent.iter_mut() {
        if let Some(labels) = entry
            .get_mut("encodings")
            .and_then(serde_json::Value::as_array_mut)
        {
            assert!(labels[0].is_null());
            labels[0] = serde_json::json!("auto");
        }
    }
    recent.insert(0, serde_json::json!({"kind":"future-comparison"}));
    fs::write(&profile, serde_json::to_vec(&stored).unwrap()).unwrap();
    fs::write(&paths[0], b"\xff\xfe\x2d\x4e").unwrap();
    let reopened =
        Harness::with_settings(cx, SettingsState::load(Some(SettingsFile::new(profile))));
    for mode in [OpenMode::Text, OpenMode::Merge] {
        reopened.update(cx, |view, window, cx| {
            let entry = view
                .recent
                .iter()
                .find(|entry| entry.mode == mode)
                .unwrap()
                .clone();
            view.open_recent(entry, window, cx);
        });
        reopened.render(cx);
        reopened.update(cx, |view, _, cx| {
            let tab = view
                .tabs
                .iter()
                .find(|tab| Some(tab.id) == view.active)
                .unwrap();
            let ws = tab.text().unwrap().read(cx);
            assert_eq!(ws.pane(Side::Left).decoder, 0);
            assert_eq!(ws.pane(Side::Left).editor.read(cx).text(), "中");
            let chinese = if mode == OpenMode::Merge {
                Side::Result
            } else {
                Side::Right
            };
            assert_eq!(ws.pane(chinese).decoder, decoder("EUC-CN"));
            assert_eq!(ws.pane(chinese).editor.read(cx).text(), "・中文");
            if mode == OpenMode::Merge {
                assert_eq!(ws.pane(Side::Right).decoder, decoder("UTF-16BE"));
                assert_eq!(ws.pane(Side::Right).editor.read(cx).text(), "R!");
            }
        });
    }
}

#[gpui_test_core::test]
fn format_menu_opens_disk_comparisons_in_new_tabs_and_keeps_the_original_draft(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Modifiers, VisualTestContext};

    let tmp = tempfile::tempdir().unwrap();
    let paths = ["原文.txt", "对照.txt"].map(|name| tmp.path().join(name));
    let legacy = b"\xd6\xd0\xce\xc4\r\n";
    let utf16 = b"\0R\0!";
    fs::write(&paths[0], legacy).unwrap();
    fs::write(&paths[1], utf16).unwrap();
    let decoder = |name| {
        crate::DECODERS
            .iter()
            .position(|label| *label == name)
            .unwrap()
    };
    let hints = [decoder("GB2312"), decoder("UTF-16BE"), 0];
    let h = Harness::new(cx);
    let mut request = OpenRequest::new(paths.to_vec(), OpenMode::Text);
    request.decoders = hints;
    request.access[1].readonly = true;
    request.labels = vec!["Source".into(), "Target".into()];
    let original = h.open(cx, request);
    h.edit(cx, original, Side::Left, "稿");
    let original_text = h.update(cx, |view, _, _| view.tabs[0].text().unwrap().clone());
    let open_alternate = |cx: &mut TestAppContext| {
        let compare = h.update(cx, |view, _, _| view.chrome_bounds[6].get());
        assert!(compare.size.width > px(0.));
        VisualTestContext::from_window(h.window, cx)
            .simulate_click(compare.center(), Modifiers::default());
        h.render(cx);
        cx.simulate_keystrokes(h.window, "down enter");
        h.render(cx);
    };
    open_alternate(cx);
    let (hex_id, hex) = h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let tab = &view.tabs[1];
        let TabView::Hex(hex) = &tab.view else {
            panic!("expected the selected item to open a hex tab");
        };
        assert_eq!(view.active, Some(tab.id));
        assert_eq!(
            hex.read(cx).comparison().unwrap().row(0).unwrap().bytes,
            [legacy.as_slice(), utf16.as_slice()]
        );
        assert_eq!(view.tabs[0].text(), Some(&original_text));
        assert!(view.tabs[0].dirty(cx));
        (tab.id, hex.clone())
    });

    fs::write(&paths[0], b"\xd6\xd0\xce\xc4\r\nupdated").unwrap();
    open_alternate(cx);
    let disk_id = h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 3);
        let tab = &view.tabs[2];
        let disk = tab.text().unwrap().read(cx);
        assert_eq!(view.active, Some(tab.id));
        assert!(disk.force_text && !disk.has_unsaved(cx));
        assert_eq!(
            disk.pane(Side::Left).editor.read(cx).text(),
            "中文\nupdated"
        );
        assert_eq!(disk.pane(Side::Right).editor.read(cx).text(), "R!");
        assert!(disk.pane(Side::Right).readonly());
        assert_eq!(disk.labels[0].as_deref(), Some("Source"));
        assert_eq!(disk.labels[1].as_deref(), Some("Target"));
        assert_eq!(disk.pane(Side::Left).decoder, hints[0]);
        assert_eq!(disk.pane(Side::Right).decoder, hints[1]);
        assert_eq!(view.recent[0].mode, OpenMode::Text);
        assert_eq!(view.recent[0].decoders, hints);
        assert_eq!(view.recent[1].mode, OpenMode::Hex);
        assert!(matches!(&view.tabs[1].view, TabView::Hex(value) if value == &hex));
        assert_eq!(view.tabs[1].id, hex_id);
        assert_eq!(
            hex.read(cx).comparison().unwrap().row(0).unwrap().bytes[0],
            legacy
        );
        tab.id
    });
    let saved = tmp.path().join("disk.meldcmp");
    h.update(cx, |view, window, cx| view.save_comparison(window, cx));
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    h.render(cx);
    assert_eq!(
        ccmp_config::read_saved_comparison(&saved)
            .unwrap()
            .encodings,
        [Some("GB2312".into()), Some("UTF-16BE".into())],
    );
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(disk_id));
        view.select(Some(original), window, cx);
    });
    h.render(cx);
    h.update(cx, |_, _, cx| {
        let pane = original_text.read(cx).pane(Side::Left);
        assert_eq!(pane.editor.read(cx).selected_range(), 3..3);
        assert_eq!(pane.editor.read(cx).text(), "稿中文\n");
    });
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.render(cx);
    h.update(cx, |_, _, cx| {
        assert_eq!(
            original_text
                .read(cx)
                .pane(Side::Left)
                .editor
                .read(cx)
                .text(),
            "中文\n"
        );
    });
    assert_eq!(fs::read(&paths[0]).unwrap(), b"\xd6\xd0\xce\xc4\r\nupdated");
}

#[gpui_test_core::test]
fn separate_format_open_rejects_stale_actions_and_preserves_the_draft_after_read_failure(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|name| tmp.path().join(name));
    fs::write(&paths[0], "left").unwrap();
    fs::write(&paths[1], "right").unwrap();
    let h = Harness::new(cx);
    let request = OpenRequest::new(paths.to_vec(), OpenMode::Text);
    let other = h.open(cx, request.clone());
    let source = h.open(cx, request);
    h.edit(cx, source, Side::Left, "草稿 ");

    h.update(cx, |view, window, cx| {
        view.open_pair_format_in_new_tab(source, PairFormat::Hex, window, cx);
        assert!(view.opening.is_some());
        view.select(Some(other), window, cx);
        view.open_pair_format_in_new_tab(source, PairFormat::Hex, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(other));
        assert_eq!(view.tabs.len(), 2);
        assert!(view.error.is_none());
        assert!(view.opening.is_none());
        view.select(Some(source), window, cx);
    });
    fs::remove_file(&paths[1]).unwrap();
    h.update(cx, |view, window, cx| {
        view.open_pair_format_in_new_tab(source, PairFormat::Hex, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert!(view.opening.is_none());
        assert!(view.error.is_some());
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(view.active, Some(source));
        assert!(view.tabs[1].dirty(cx));
        let text = view.tabs[1].text().unwrap().read(cx);
        assert_eq!(text.pane(Side::Left).editor.read(cx).text(), "草稿 left");
        assert_eq!(text.pane(Side::Right).editor.read(cx).text(), "right");
        assert_eq!(view.recent.len(), 1);
    });
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "left");
}

#[gpui_test_core::test]
fn recent_text_pair_keeps_its_format_choice_after_a_restart(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("settings.json");
    let [left, right, forced] =
        ["left.txt", "right.txt", "forced.txt"].map(|name| tmp.path().join(name));
    fs::write(&left, b"left\n").unwrap();
    fs::write(&right, b"right\n").unwrap();
    fs::write(&forced, b"binary\0").unwrap();
    let h = Harness::with_settings(
        cx,
        SettingsState::load(Some(SettingsFile::new(profile.clone()))),
    );
    let pair = h.open(
        cx,
        OpenRequest::new(vec![left.clone(), right.clone()], OpenMode::Auto),
    );
    h.switch_format(cx, pair, PairFormat::Hex);
    h.switch_format(cx, pair, PairFormat::Text);
    h.open(
        cx,
        OpenRequest::new(vec![left.clone(), forced.clone()], OpenMode::Text),
    );
    h.update(cx, |view, window, _| view.flush_settings(window));

    fs::write(&right, b"right\0").unwrap();
    let h = Harness::with_settings(cx, SettingsState::load(Some(SettingsFile::new(profile))));
    for (path, mode) in [(&right, OpenMode::AutoFiles), (&forced, OpenMode::Text)] {
        h.update(cx, |view, window, cx| {
            let request = view
                .recent
                .iter()
                .find(|request| request.paths[1] == *path && request.mode == mode)
                .unwrap()
                .clone();
            view.open_recent(request, window, cx);
        });
        h.render(cx);
    }
    h.update(cx, |view, _, cx| {
        let TabView::Hex(hex) = &view.tabs[0].view else {
            panic!("auto should re-detect the new bytes")
        };
        assert_eq!(hex.read(cx).comparison().unwrap().paths(), &[left, right]);
        let text = view.tabs[1].text().unwrap().read(cx);
        assert!(text.force_text);
        let doc = text.pane(Side::Right).doc.as_ref().unwrap();
        assert!(doc.lossy);
        assert_eq!(PathBuf::from(&doc.path), forced);
    });
}

#[gpui_test_core::test]
fn replacing_text_inputs_keeps_drafts_and_updates_clean_tab_metadata(cx: &mut TestAppContext) {
    use crate::Side;
    let dir = tempfile::tempdir().unwrap();
    let [left, right, replacement] =
        ["left.txt", "right.txt", "replacement.txt"].map(|name| dir.path().join(name));
    fs::write(&left, "left\n").unwrap();
    fs::write(&right, "right\n").unwrap();
    fs::write(&replacement, "replacement\n").unwrap();
    let h = Harness::new(cx);
    let original = h.open(
        cx,
        OpenRequest::new(vec![left.clone(), right.clone()], OpenMode::Text),
    );
    h.edit(cx, original, Side::Left, "draft ");
    let [left_id, right_id] = h.update(cx, |workbench, window, cx| {
        let text = workbench.tabs[0].text().unwrap();
        text.update(cx, |view, cx| {
            view.open_input(Side::Left, left.clone(), window, cx)
        });
        Side::ALL.map(|side| text.read(cx).pane(side).doc.as_ref().unwrap().doc_id)
    });
    h.render(cx);
    h.update(cx, |workbench, window, cx| {
        assert_eq!(workbench.tabs.len(), 1);
        let text = workbench.tabs[0].text().unwrap();
        assert_eq!(
            text.read(cx).pane(Side::Left).doc.as_ref().unwrap().doc_id,
            left_id
        );
        text.update(cx, |view, cx| {
            view.open_input(Side::Left, replacement.clone(), window, cx)
        });
    });
    h.render(cx);
    let clean_left = h.update(cx, |workbench, window, cx| {
        assert_eq!(workbench.tabs.len(), 2);
        let preserved = workbench.tabs[0].text().unwrap().read(cx);
        assert_eq!(
            preserved.pane(Side::Left).editor.read(cx).text(),
            "draft left\n"
        );
        assert_eq!(
            preserved.pane(Side::Right).doc.as_ref().unwrap().doc_id,
            right_id
        );
        let clean = &workbench.tabs[1];
        assert_eq!(workbench.active, Some(clean.id));
        let text = clean.text().unwrap();
        let clean_left = text.read(cx).pane(Side::Left).doc.as_ref().unwrap().doc_id;
        assert_ne!(clean_left, left_id);
        assert_eq!(
            text.read(cx).pane(Side::Left).editor.read(cx).text(),
            "replacement\n"
        );
        text.update(cx, |view, cx| {
            view.open_input(Side::Right, left.clone(), window, cx)
        });
        clean_left
    });
    h.render(cx);
    h.update(cx, |workbench, _, cx| {
        assert_eq!(workbench.tabs.len(), 2);
        let clean = &workbench.tabs[1];
        assert_eq!(clean.title, "replacement.txt ↔ left.txt");
        assert_eq!(
            clean
                .text()
                .unwrap()
                .read(cx)
                .pane(Side::Left)
                .doc
                .as_ref()
                .unwrap()
                .doc_id,
            clean_left
        );
        assert_eq!(
            workbench.recent[0].paths,
            [replacement.clone(), left.clone()]
        );
        let (_, paths) = clean.saved_comparison(cx).unwrap();
        assert_eq!(
            paths,
            [replacement.to_string_lossy(), left.to_string_lossy()]
        );
    });
    assert_eq!(fs::read_to_string(left).unwrap(), "left\n");
}

#[gpui_test_core::test]
fn changing_decoder_preserves_dirty_tabs_and_decodes_the_correct_merge_side(
    cx: &mut TestAppContext,
) {
    use crate::{DECODERS, Side};
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
    let legacy = b"\xd6\xd0\xce\xc4\r\n"; // 中文 in GB2312.
    fs::write(&paths[0], legacy).unwrap();
    fs::write(&paths[1], legacy).unwrap();
    fs::write(&paths[2], "远端\n").unwrap();
    let gb = DECODERS.iter().position(|name| *name == "GB2312").unwrap();
    let h = Harness::new(cx);
    let mut request = OpenRequest::new(paths.to_vec(), OpenMode::Merge);
    request.decoders[0] = gb;
    request.labels = ["Local", "Result", "Remote"].map(str::to_owned).into();
    let original = h.open(cx, request);
    h.edit(cx, original, Side::Right, "未保存 ");
    let (editor, original_document, trigger) = h.update(cx, |view, _, cx| {
        let original = view.tabs[0].text().unwrap().read(cx);
        let remote = original.pane(Side::Right);
        let bounds = original.test_pane_menus[Side::Result.index()][0].get();
        assert!(bounds.size.width > px(0.));
        (
            remote.editor.entity_id(),
            remote.doc.as_ref().unwrap().doc_id,
            bounds.center(),
        )
    });
    let mut visual = gpui_kit::VisualTestContext::from_window(h.window, cx);
    visual.simulate_click(trigger, gpui_kit::Modifiers::default());
    h.render(cx);
    visual.simulate_keystrokes(&("down ".repeat(gb + 1) + "enter"));
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(view.active, Some(view.tabs[1].id));
        let decoded = view.tabs[1].text().unwrap().read(cx);
        for side in [Side::Left, Side::Result] {
            let pane = decoded.pane(side);
            assert_eq!(pane.decoder, gb);
            assert_eq!(pane.editor.read(cx).text(), "中文\n");
        }
        assert_eq!(decoded.pane(Side::Right).editor.read(cx).text(), "远端\n");
        assert_eq!(
            decoded.labels[Side::Result.index()].as_deref(),
            Some("Result")
        );
        let preserved = view.tabs[0].text().unwrap().read(cx);
        assert!(preserved.has_unsaved(cx));
        assert_eq!(preserved.pane(Side::Result).decoder, 0);
        let remote = preserved.pane(Side::Right);
        assert_eq!(remote.editor.entity_id(), editor);
        assert_eq!(remote.doc.as_ref().unwrap().doc_id, original_document);
        assert_eq!(remote.editor.read(cx).text(), "未保存 远端\n");
    });
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |view, _| {
            view.active = Side::Right;
        });
        view.select(Some(original), window, cx);
    });
    h.render(cx);
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let preserved = view.tabs[0].text().unwrap().read(cx);
        assert_eq!(preserved.pane(Side::Right).editor.read(cx).text(), "远端\n");
    });
    assert_eq!(fs::read(&paths[1]).unwrap(), legacy);
    assert_eq!(fs::read_to_string(&paths[2]).unwrap(), "远端\n");
}

#[gpui_test_core::test]
fn failed_decoder_reopen_preserves_the_dirty_pair(cx: &mut TestAppContext) {
    use crate::Side;
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|name| tmp.path().join(name));
    fs::write(&paths[0], "left\n").unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.edit(cx, id, Side::Left, "draft ");
    fs::remove_file(&paths[1]).unwrap();
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |view, cx| {
            view.choose_decoder(Side::Left, 1, window, cx);
        });
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(view.active, Some(id));
        assert!(view.error.is_some());
        let old = view.tabs[0].text().unwrap().read(cx);
        assert!(old.has_unsaved(cx));
        assert_eq!(old.pane(Side::Left).editor.read(cx).text(), "draft left\n");
        assert_eq!(old.pane(Side::Left).decoder, 0);
    });
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "left\n");
    fs::write(&paths[1], "right\n").unwrap();
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |view, cx| {
            view.choose_decoder(Side::Left, 1, window, cx);
        });
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(view.active, Some(view.tabs[1].id));
        assert!(view.tabs[0].dirty(cx));
        assert!(view.error.is_none());
        let clean = view.tabs[1].text().unwrap().read(cx);
        assert_eq!(clean.pane(Side::Left).editor.read(cx).text(), "left\n");
        assert_eq!(clean.pane(Side::Left).decoder, 1);
        assert!(!clean.has_unsaved(cx));
    });
}

#[gpui_test_core::test]
fn switching_format_keeps_dirty_gb2312_text_caret_and_undo_in_the_same_tab(
    cx: &mut TestAppContext,
) {
    use crate::{DECODERS, Side};
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["legacy.txt", "right.txt"].map(|name| tmp.path().join(name));
    let legacy = b"\xd6\xd0\xce\xc4\r\n"; // 中文 in GB2312.
    fs::write(&paths[0], legacy).unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    let mut request = OpenRequest::new(paths.to_vec(), OpenMode::Text);
    request.labels = vec!["Legacy".into(), "Current".into()];
    let id = h.open(cx, request);
    let other = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    let decoder = DECODERS.iter().position(|name| *name == "GB2312").unwrap();
    let (editor, doc_id) = h.update(cx, |view, window, cx| {
        view.select(Some(id), window, cx);
        let text = view.tabs[0].text().unwrap().clone();
        text.update(cx, |text, cx| {
            text.choose_decoder(Side::Left, decoder, window, cx)
        });
        let pane = text.read(cx).pane(Side::Left);
        (pane.editor.entity_id(), pane.doc.as_ref().unwrap().doc_id)
    });
    h.render(cx);
    h.edit(cx, id, Side::Left, "改");
    h.update(cx, |view, window, cx| {
        view.switch_pair_format(id, PairFormat::Hex, window, cx);
        assert!(view.tabs[0].busy(cx));
        // An asynchronous result may only change its source tab.
        view.select(Some(other), window, cx);
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, Some(other));
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(view.tabs[0].id, id);
        assert!(view.tabs[0].dirty(cx));
        let TabView::Hex(hex) = &view.tabs[0].view else {
            panic!("hex in the original tab");
        };
        assert_eq!(
            hex.read(cx).comparison().unwrap().row(0).unwrap().bytes[0],
            legacy
        );
        let mut display = view.settings.data.text;
        display.whitespace = true;
        view.apply_preferences(&PreferencesChanged::Text(display), window, cx);
        assert!(!view.on_window_close(window, cx));
        let prompt = view.confirm_close.as_ref().unwrap();
        assert!(matches!(prompt.target, CloseTarget::Window));
        assert_eq!(prompt.drafts.len(), 1);
        assert_eq!(prompt.drafts[0].tab, id);
        view.dismiss_close_prompt(window, cx);
        view.select(Some(id), window, cx);
        view.request_close(id, window, cx);
        let prompt = view.confirm_close.as_ref().unwrap();
        assert!(matches!(prompt.target, CloseTarget::Tab(tab) if tab == id));
        assert_eq!(prompt.drafts.len(), 1);
        assert!(
            prompt.drafts[0].file.as_ref().unwrap().matches(
                view.tabs[0]
                    .text()
                    .unwrap()
                    .read(cx)
                    .pane(Side::Left)
                    .doc
                    .as_ref()
                    .unwrap()
            )
        );
        view.dismiss_close_prompt(window, cx);
    });
    assert_eq!(fs::read(&paths[0]).unwrap(), legacy);
    h.switch_format(cx, id, PairFormat::Text);
    h.update(cx, |view, _, cx| {
        let text = view.tabs[0].text().unwrap().read(cx);
        let pane = text.pane(Side::Left);
        assert_eq!(pane.editor.entity_id(), editor);
        assert_eq!(pane.doc.as_ref().unwrap().doc_id, doc_id);
        assert_eq!(pane.decoder, decoder);
        assert_eq!(text.labels[0].as_deref(), Some("Legacy"));
        assert!(text.display.whitespace);
        assert_eq!(pane.editor.read(cx).selected_range(), 3..3);
        assert_eq!(pane.editor.read(cx).text(), "改中文\n");
    });
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.update(cx, |view, _, cx| {
        let pane = view.tabs[0].text().unwrap().read(cx).pane(Side::Left);
        assert_eq!(pane.editor.read(cx).text(), "中文\n");
    });
    h.edit(cx, id, Side::Left, "saved ");
    // This entry shares the regular format-switch path, including the parked
    // text editor and its undo history.
    let more = h.update(cx, |view, _, cx| {
        view.tabs[0]
            .text()
            .unwrap()
            .read(cx)
            .test_layout
            .toolbar_end
            .get()
    });
    gpui_kit::VisualTestContext::from_window(h.window, cx)
        .simulate_click(more.center(), gpui_kit::Modifiers::default());
    h.render(cx);
    cx.simulate_keystrokes(h.window, "up up up enter"); // View hex.
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert!(matches!(view.tabs[0].view, TabView::Hex(_)));
        assert!(view.tabs[0].dirty(cx));
    });
    cx.simulate_keystrokes(
        h.window,
        if cfg!(target_os = "macos") {
            "cmd-s"
        } else {
            "ctrl-s"
        },
    );
    h.render(cx);
    assert_eq!(fs::read(&paths[0]).unwrap(), legacy);
    h.update(cx, |view, window, cx| {
        view.request_close(id, window, cx);
        let prompt = view.confirm_close.clone().unwrap();
        assert!(matches!(prompt.target, CloseTarget::Tab(tab) if tab == id));
        view.confirm_close_drafts(&prompt, true, window, cx);
    });
    h.render(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
            [other]
        )
    });
    assert_eq!(
        fs::read(&paths[0]).unwrap(),
        [b"saved ".as_slice(), legacy].concat()
    );
}

#[gpui_test_core::test]
fn a_missing_file_blocks_format_switch_without_discarding_edits(cx: &mut TestAppContext) {
    use crate::Side;
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|name| tmp.path().join(name));
    fs::write(&paths[0], "left\n").unwrap();
    fs::write(&paths[1], "right\n").unwrap();
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.edit(cx, id, Side::Left, "unsaved ");
    fs::remove_file(&paths[1]).unwrap();
    h.switch_format(cx, id, PairFormat::Hex);
    h.update(cx, |view, _, cx| {
        assert!(view.error.is_some());
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(view.tabs[0].id, id);
        assert!(!view.tabs[0].busy(cx));
        let TabView::Text(text) = &view.tabs[0].view else {
            panic!("keep the text tab");
        };
        assert_eq!(
            text.read(cx).pane(Side::Left).editor.read(cx).text(),
            "unsaved left\n"
        );
        assert!(text.read(cx).has_unsaved(cx));
    });
    assert_eq!(fs::read(&paths[0]).unwrap(), b"left\n");
    assert!(!paths[1].exists());
}

#[gpui_test_core::test]
fn decoding_a_dirty_mixed_access_pair_keeps_the_disk_side_writable(cx: &mut TestAppContext) {
    use crate::Side;
    let archive = tempfile::tempdir().unwrap();
    let disk = tempfile::tempdir().unwrap();
    let paths = [
        archive.path().join("archive.txt"),
        disk.path().join("work.txt"),
    ];
    for path in &paths {
        fs::write(path, "original").unwrap();
    }
    let h = Harness::new(cx);
    let mut request = OpenRequest::new(paths.to_vec(), OpenMode::Hex);
    request.access[0].lease = Some(std::sync::Arc::new(archive));
    let id = h.open(cx, request);
    h.switch_format(cx, id, PairFormat::Text);
    h.edit(cx, id, Side::Right, "draft ");
    h.update(cx, |view, window, cx| {
        view.tabs[0].text().unwrap().update(cx, |text, cx| {
            text.choose_decoder(Side::Left, 1, window, cx);
        });
    });
    h.render(cx);
    let decoded = h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let original = view.tabs[0].text().unwrap().read(cx);
        assert_eq!(
            original.pane(Side::Right).editor.read(cx).text(),
            "draft original"
        );
        let text = view.tabs[1].text().unwrap().read(cx);
        let left = text.pane(Side::Left).doc.as_ref().unwrap();
        let right = text.pane(Side::Right).doc.as_ref().unwrap();
        assert!(left.protected && left.readonly);
        assert!(!right.protected && !right.readonly);
        view.tabs[1].id
    });
    h.edit(cx, decoded, Side::Right, "saved ");
    h.update(cx, |view, _, cx| {
        let text = view.tabs[1].text().unwrap().read(cx);
        let right = text.pane(Side::Right).doc.as_ref().unwrap();
        text.state.save(right.doc_id, None, false).unwrap();
    });
    assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "saved original");
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "original");
    // Selecting the other pane's extracted file must keep its archive owner.
    h.update(cx, |view, window, cx| {
        view.tabs[1].text().unwrap().update(cx, |text, cx| {
            text.open_input(Side::Right, paths[0].clone(), window, cx);
        });
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let active = view
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == view.active)
            .unwrap();
        for side in Side::ALL {
            let doc = active
                .text()
                .unwrap()
                .read(cx)
                .pane(side)
                .doc
                .as_ref()
                .unwrap();
            assert!(doc.protected && doc.readonly);
        }
    });
}

#[gpui_test_core::test]
fn picking_an_extracted_entry_in_a_clean_text_pane_keeps_it_readonly(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let disk = tmp.path().join("工作区");
    fs::create_dir(&disk).unwrap();
    let paths = ["one.txt", "two.txt"].map(|p| disk.join(p));
    for path in &paths {
        fs::write(path, "原文\r\n").unwrap();
    }
    let archive = tmp.path().join("samples.tar");
    let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
    tar.append_path_with_name(&paths[0], "one.txt").unwrap();
    drop(tar.into_inner().unwrap());
    let h = Harness::new(cx);
    let store = h.update(cx, |view, _, _| view.folders.clone());
    let source = store
        .open(vec![archive, disk.clone()], Default::default())
        .unwrap();
    let row = source
        .children
        .iter()
        .find(|r| r.name == "one.txt")
        .unwrap();
    let entry = store.file_path(source.revision(), row.id, 0).unwrap();
    let temporary = h.open(
        cx,
        OpenRequest::new(
            vec![entry.parent().unwrap().to_owned(), disk],
            OpenMode::Folder,
        ),
    );
    h.update(cx, |view, _, cx| {
        assert!(!view.tabs[0].can_export(cx));
        assert!(view.tabs[0].saved_comparison(cx).is_none());
        assert!(view.recent.is_empty());
    });
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
    h.update(cx, |view, window, cx| {
        view.tabs[1].text().unwrap().update(cx, |text, cx| {
            text.open_input(crate::Side::Right, entry.clone(), window, cx)
        });
    });
    h.render(cx);
    drop(store.detach(source.session_id).unwrap());
    h.update(cx, |view, window, cx| {
        view.request_close(temporary, window, cx)
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let tab = &view.tabs[0];
        assert_eq!(tab.id, id);
        assert!(!tab.can_export(cx));
        let text = tab.text().unwrap().read(cx);
        let right = text.pane(crate::Side::Right).doc.as_ref().unwrap();
        assert!(right.protected && right.readonly);
        assert!(!text.pane(crate::Side::Left).doc.as_ref().unwrap().readonly);
        assert!(text.state.set_readonly(right.doc_id, false).is_err());
        assert_eq!(fs::read_to_string(&entry).unwrap(), "原文\r\n");
        assert!(view.recent.iter().all(|item| !item.paths.contains(&entry)));
    });
    h.edit(cx, id, crate::Side::Left, "草稿 ");
    let choose = |cx: &mut TestAppContext, dest: &std::path::Path| {
        h.update(cx, |view, window, cx| {
            view.tabs[0].text().unwrap().update(cx, |text, cx| {
                text.save(crate::Side::Left, true, true, window, cx)
            });
        });
        cx.simulate_new_path_selection(|_| Some(dest.to_owned()));
        h.render(cx);
    };
    let temporary_copy = entry.with_file_name("copy.txt");
    choose(cx, &temporary_copy);
    h.update(cx, |view, _, cx| {
        let text = view.tabs[0].text().unwrap().read(cx);
        assert!(matches!(
            text.save_issue_at(Side::Left).map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::TemporaryDestination { path, utf8: true }))
                if path.contains("copy.txt")
        ));
        assert!(text.has_unsaved(cx));
    });
    assert!(!temporary_copy.exists());
    let durable_copy = tmp.path().join("副本.txt");
    choose(cx, &durable_copy);
    assert_eq!(
        fs::read_to_string(&durable_copy)
            .unwrap()
            .trim_start_matches('\u{feff}'),
        "草稿 原文\r\n"
    );
    h.update(cx, |view, window, cx| view.request_close(id, window, cx));
    h.render(cx);
    assert!(!entry.exists() && paths.iter().all(|p| p.exists()));
}

#[gpui_test_core::test]
fn an_archive_child_can_switch_to_forced_text_after_its_folder_tab_closes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("left.tar");
    let right = tmp.path().join("right");
    fs::create_dir(&right).unwrap();
    let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
    let mut header = tar::Header::new_gnu();
    let bytes = b"A\0B";
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    header.set_cksum();
    tar.append_data(&mut header, "sample.bin", bytes.as_slice())
        .unwrap();
    drop(tar.into_inner().unwrap());
    fs::write(right.join("sample.bin"), b"A\0C!").unwrap();
    let h = Harness::new(cx);
    let folder = h.open(cx, OpenRequest::new(vec![archive, right], OpenMode::Folder));
    h.update(cx, |view, window, cx| {
        let TabView::Folder(tab) = &view.tabs[0].view else {
            panic!("folder tab");
        };
        tab.update(cx, |tab, cx| tab.open_differences(window, cx));
    });
    h.render(cx);
    let (id, extracted) = h.update(cx, |view, window, cx| {
        let tab = &view.tabs[1];
        let TabView::Hex(hex) = &tab.view else {
            panic!("auto detected hex");
        };
        assert!(!tab.can_export(cx));
        let comparison = hex.read(cx).comparison().unwrap();
        assert_eq!(comparison.row(0).unwrap().bytes[0], bytes);
        let child = (tab.id, comparison.paths()[0].clone());
        view.request_close(folder, window, cx);
        child
    });
    h.render(cx);
    assert!(extracted.is_file());
    h.switch_format(cx, id, PairFormat::Text);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(view.tabs[0].id, id);
        let TabView::Text(text) = &view.tabs[0].view else {
            panic!("forced text in place");
        };
        let text = text.read(cx);
        assert!(text.force_text);
        assert!(text.panes.iter().all(|pane| {
            let doc = pane.doc.as_ref().unwrap();
            doc.readonly && doc.protected && doc.lossy
        }));
        assert_eq!(view.recent.len(), 1); // Only the archive/folder roots are kept.
    });
    h.switch_format(cx, id, PairFormat::Hex);
    h.update(cx, |view, window, cx| view.request_close(id, window, cx));
    h.render(cx);
    assert!(!extracted.exists());
}

#[gpui_test_core::test]
fn replacing_one_image_reuses_the_other_and_updates_recent_and_saved_inputs(
    cx: &mut TestAppContext,
) {
    use image::{Rgba, RgbaImage};

    let temp = tempfile::tempdir().unwrap();
    let paths = ["原左图.png", "原右图.png", "新右图.png"].map(|name| temp.path().join(name));
    let invalid = temp.path().join("无法解码.png");
    for (path, red) in paths.iter().zip([20, 80, 160]) {
        RgbaImage::from_pixel(4, 4, Rgba([red, 10, 20, 255]))
            .save(path)
            .unwrap();
    }
    fs::write(&invalid, b"not an image").unwrap();
    let h = Harness::new(cx);
    let mut request = OpenRequest::new(paths[..2].to_vec(), OpenMode::Image);
    request.labels = vec!["基准".into(), "候选".into()];
    let id = h.open(cx, request);
    let image = h.update(cx, |view, _, _| match &view.tabs[0].view {
        TabView::Image(image) => image.clone(),
        _ => panic!("expected an image comparison"),
    });
    let choose = |cx: &mut TestAppContext, side, selected: Option<PathBuf>| {
        h.update(cx, |view, window, cx| {
            image.update(cx, |image, cx| image.pick(side, window, cx));
            assert!(view.tabs[0].busy(cx));
            assert!(!view.tabs[0].can_export(cx));
            assert!(view.tabs[0].saved_comparison(cx).is_none());
        });
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.files && !options.directories && !options.multiple);
            selected.map(|path| vec![path])
        });
        h.render(cx);
    };

    choose(cx, 0, Some(invalid));
    choose(cx, 1, None);
    h.update(cx, |view, _, cx| {
        let tab = &view.tabs[0];
        assert_eq!(tab.id, id);
        assert!(!tab.busy(cx));
        assert!(tab.label(cx).contains("原左图.png ↔ 原右图.png"));
        assert_eq!(view.recent.len(), 1);
    });

    // Remove the retained input from its original path. Reopening both
    // files would fail; switching only the right side must succeed.
    fs::rename(&paths[0], temp.path().join("left moved aside.png")).unwrap();
    h.update(cx, |view, window, cx| {
        image.update(cx, |image, cx| image.pick(1, window, cx));
        view.request_close(id, window, cx);
        assert_eq!(view.tabs.len(), 1);
        view.select(None, window, cx);
    });
    cx.simulate_path_prompt_response(|_| Some(vec![paths[2].clone()]));
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.active, None);
        assert_eq!(view.tabs.len(), 1);
        let tab = &view.tabs[0];
        assert_eq!(tab.id, id);
        assert!(!tab.busy(cx));
        assert!(tab.label(cx).contains("原左图.png ↔ 新右图.png"));
        let current = view.recent.first().unwrap();
        assert_eq!(current.paths, [paths[0].clone(), paths[2].clone()]);
        assert_eq!(current.labels, ["基准", "候选"]);
        view.select(Some(id), window, cx);
        view.save_comparison(window, cx);
    });
    let exported = temp.path().join("图片.meldcmp");
    cx.simulate_new_path_selection(|_| Some(exported.clone()));
    h.render(cx);
    let exported = ccmp_config::read_saved_comparison(&exported).unwrap();
    assert_eq!(exported.kind, "File");
    assert_eq!(
        exported
            .paths
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>(),
        [paths[0].clone(), paths[2].clone()]
    );
}

#[gpui_test_core::test]
fn replacing_disk_side_of_archive_image_keeps_the_extraction_alive(cx: &mut TestAppContext) {
    use ccmp_service::FolderScanOptions;
    use image::{Rgba, RgbaImage};

    let temp = tempfile::tempdir().unwrap();
    let seed = temp.path().join("seed.png");
    let archive = temp.path().join("picture.tar");
    let disk = temp.path().join("disk");
    let replacement = temp.path().join("替换图.png");
    fs::create_dir(&disk).unwrap();
    let raster = RgbaImage::from_pixel(3, 3, Rgba([90, 100, 120, 255]));
    raster.save(&seed).unwrap();
    raster.save(disk.join("scene.png")).unwrap();
    raster.save(&replacement).unwrap();
    let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
    tar.append_path_with_name(&seed, "scene.png").unwrap();
    tar.append_path_with_name(&seed, "sibling.png").unwrap();
    drop(tar.into_inner().unwrap());

    let h = Harness::new(cx);
    let store = h.update(cx, |view, _, _| view.folders.clone());
    let scan = store
        .open(vec![archive, disk], FolderScanOptions::default())
        .unwrap();
    let row = scan
        .children
        .iter()
        .find(|node| node.name == "scene.png")
        .unwrap();
    let paths = [0, 1].map(|side| store.file_path(scan.revision(), row.id, side).unwrap());
    let mut request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
    for (path, access) in paths.iter().zip(&mut request.access) {
        access.lease = store.lease_for_file(path).unwrap();
        access.protected = scan.readonly;
    }
    let id = h.open(cx, request);
    drop(store.detach(scan.session_id).unwrap());
    assert!(paths[0].is_file());
    h.update(cx, |view, window, cx| {
        let TabView::Image(image) = &view.tabs[0].view else {
            panic!("expected an archive image comparison");
        };
        image.update(cx, |image, cx| image.pick(1, window, cx));
    });
    cx.simulate_path_prompt_response(|_| Some(vec![replacement.clone()]));
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.tabs[0].label(cx).contains("替换图.png"));
        assert!(!view.tabs[0].can_export(cx));
        assert!(view.recent.is_empty());
        assert!(paths[0].is_file());
        let TabView::Image(image) = &view.tabs[0].view else {
            unreachable!()
        };
        image.update(cx, |image, cx| image.pick(0, window, cx));
    });
    let sibling = paths[0].with_file_name("sibling.png");
    cx.simulate_path_prompt_response(|_| Some(vec![sibling.clone()]));
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(!view.tabs[0].can_export(cx));
        assert!(view.recent.is_empty() && sibling.is_file());
        let TabView::Image(image) = &view.tabs[0].view else {
            unreachable!()
        };
        image.update(cx, |image, cx| image.pick(0, window, cx));
    });
    cx.simulate_path_prompt_response(|_| Some(vec![seed.clone()]));
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.tabs[0].can_export(cx));
        assert_eq!(view.recent[0].paths, [seed.clone(), replacement.clone()]);
        view.save_comparison(window, cx);
    });
    let saved = temp.path().join("替换后的图片.meldcmp");
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    h.render(cx);
    let comparison = ccmp_config::read_saved_comparison(&saved).unwrap();
    assert_eq!(
        comparison.file_view,
        Some(ccmp_config::SavedFileView::Image)
    );
    assert_eq!(
        comparison
            .paths
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>(),
        [seed, replacement.clone()]
    );
    assert!(!sibling.exists() && !paths[0].exists());
    h.update(cx, |view, window, cx| view.request_close(id, window, cx));
    assert!(paths[1].is_file() && replacement.is_file());
}

#[gpui_test_core::test]
fn archive_named_files_in_a_folder_or_saved_file_pair_compare_as_bytes(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let archive = temp.path().join("outer.tar");
    let disk = temp.path().join("disk");
    let right = disk.join("inner.zip");
    let left_bytes = b"PK\x03\x04\0left";
    let right_bytes = b"PK\x03\x04\0right";
    fs::create_dir(&disk).unwrap();
    fs::write(&right, right_bytes).unwrap();
    let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(left_bytes.len() as u64);
    header.set_cksum();
    tar.append_data(&mut header, "inner.zip", left_bytes.as_slice())
        .unwrap();
    drop(tar.into_inner().unwrap());

    let h = Harness::new(cx);
    let parent = h.open(cx, OpenRequest::new(vec![archive, disk], OpenMode::Folder));
    h.update(cx, |view, window, cx| {
        let TabView::Folder(folder) = &view.tabs[0].view else {
            panic!("expected folder")
        };
        folder.update(cx, |folder, cx| folder.open_differences(window, cx));
    });
    h.render(cx);
    let (child, extracted) = h.update(cx, |view, window, cx| {
        let child = &view.tabs[1];
        assert!(!child.can_export(cx));
        let TabView::Hex(hex) = &child.view else {
            panic!("nested archive must open as hex")
        };
        let cmp = hex.read(cx).comparison().unwrap();
        assert_eq!(
            cmp.row(0).unwrap().bytes,
            [left_bytes.as_slice(), right_bytes.as_slice()]
        );
        let opened = (child.id, cmp.paths()[0].clone());
        assert_eq!(view.recent.len(), 1);
        view.request_close(parent, window, cx);
        opened
    });
    h.render(cx);
    assert!(extracted.is_file());
    h.update(cx, |view, window, cx| {
        view.open_pair_format_in_new_tab(child, PairFormat::Text, window, cx);
    });
    h.render(cx);
    let text_id = h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 2);
        let tab = &view.tabs[1];
        assert_eq!(view.active, Some(tab.id));
        let text = tab.text().unwrap().read(cx);
        let doc = text.pane(Side::Left).doc.as_ref().unwrap();
        assert!(doc.protected && doc.readonly);
        assert!(!tab.can_export(cx));
        assert_eq!(view.recent.len(), 1);
        let id = tab.id;
        view.request_close(child, window, cx);
        id
    });
    h.render(cx);
    assert!(extracted.is_file());
    h.update(cx, |view, window, cx| {
        view.request_close(text_id, window, cx)
    });
    h.render(cx);
    assert!(!extracted.exists());

    let left = temp.path().join("a.zip");
    fs::write(&left, left_bytes).unwrap();
    let saved = temp.path().join("legacy.meldcmp");
    let paths = [left, right];
    ccmp_config::write_saved_comparison(
        &saved,
        "File",
        &paths
            .each_ref()
            .map(|path| path.to_string_lossy().into_owned()),
    )
    .unwrap();
    h.open(cx, OpenRequest::new(vec![saved], OpenMode::Saved));
    h.update(cx, |view, _, cx| {
        let TabView::Hex(hex) = &view.tabs[0].view else {
            panic!("legacy File must open as hex")
        };
        assert_eq!(hex.read(cx).comparison().unwrap().paths(), &paths);
    });
}

#[gpui_test_core::test]
fn legacy_session_types_follow_desktop_path_routing(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let files =
        ["左 ;.txt", "结果🧪.txt", "远端.txt", "unused.txt"].map(|name| tmp.path().join(name));
    for file in &files[..3] {
        fs::write(file, file.file_name().unwrap().to_string_lossy().as_bytes()).unwrap();
    }
    let paths = files.each_ref().map(|p| p.to_string_lossy().into_owned());
    let saved = tmp.path().join("legacy.meldcmp");
    let h = Harness::new(cx);
    for (kind, length, mode, used) in [
        ("Custom", 1, OpenMode::Repository, 1),
        ("Custom", 2, OpenMode::AutoFiles, 2),
        ("Custom", 4, OpenMode::Merge, 3),
        ("File", 4, OpenMode::Merge, 3),
        ("Folder", 4, OpenMode::Folder, 3),
        ("Version control", 3, OpenMode::Repository, 1),
    ] {
        ccmp_config::write_saved_comparison(&saved, kind, &paths[..length]).unwrap();
        let request = OpenRequest::new(vec![saved.clone()], OpenMode::Auto);
        let expanded = super::expand_request(request.clone()).unwrap();
        assert_eq!(expanded.mode, mode);
        assert_eq!(expanded.paths, files[..used]);
        if kind == "Custom" && length > 1 {
            let id = h.open(cx, request);
            h.update(cx, |workbench, _, cx| {
                assert!(workbench.error.is_none());
                let tab = workbench.tabs.iter().find(|tab| tab.id == id).unwrap();
                let (kind, inputs) = tab.saved_comparison(cx).unwrap();
                assert_eq!(kind, if length == 2 { "File" } else { "Merge" });
                assert_eq!(
                    inputs.iter().map(PathBuf::from).collect::<Vec<_>>(),
                    files[..used]
                );
            });
        }
    }
}

#[gpui_test_core::test]
fn launch_classifies_archive_groups_before_detecting_regular_files(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let zip = temp.path().join("archive.zip");
    let twin = temp.path().join("archive.bin");
    let peer = temp.path().join("peer.zip");
    let directory = temp.path().join("directory");
    let local = temp.path().join("plain-text.zip");
    let result = temp.path().join("result.txt");
    let remote = temp.path().join("remote.txt");
    let zip_bytes = include_bytes!("../../../tests/fixtures/folder-archive/left.zip");
    fs::write(&zip, zip_bytes).unwrap();
    fs::write(&twin, zip_bytes).unwrap();
    fs::write(
        &peer,
        include_bytes!("../../../tests/fixtures/folder-archive/right.zip"),
    )
    .unwrap();
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("modified.txt"), "ordinary directory").unwrap();
    fs::write(&local, "local text\n").unwrap();
    fs::write(&result, "result text\n").unwrap();
    fs::write(&remote, "remote text\n").unwrap();

    let mut launch = ccmp_config::build_launch_spec(
        [
            "archive.zip",
            "archive.bin",
            "--diff",
            "archive.zip",
            "peer.zip",
            "--diff",
            "directory",
            "archive.zip",
            "--diff",
            "plain-text.zip",
            "result.txt",
            "remote.txt",
            "--diff",
            "--auto-merge",
            "archive.zip",
            "peer.zip",
        ]
        .map(str::to_owned),
    );
    launch.resolve_relative_to(temp.path());
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| view.apply_launch(launch, window, cx));
    h.render(cx);

    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 5, "{:?}", view.error);
        for (index, expected_paths) in [(0, [&zip, &twin]), (4, [&zip, &peer])] {
            let TabView::Hex(hex) = &view.tabs[index].view else {
                panic!("expected hex comparison for group {index}");
            };
            let comparison = hex.read(cx).comparison().unwrap();
            assert_eq!(comparison.paths().each_ref(), expected_paths);
            assert_eq!(comparison.changed_bytes() == 0, index == 0);
        }
        for (index, expected_paths) in [(1, [&zip, &peer]), (2, [&directory, &zip])] {
            let TabView::Folder(folder) = &view.tabs[index].view else {
                panic!("expected folder comparison for group {index}");
            };
            let roots = folder.read(cx).roots();
            assert_eq!(
                roots.iter().map(PathBuf::from).collect::<Vec<_>>(),
                expected_paths.map(|path| path.clone())
            );
        }
        let merge = view.tabs[3].text().unwrap().read(cx);
        for (side, expected) in
            Side::MERGE
                .into_iter()
                .zip(["local text\n", "result text\n", "remote text\n"])
        {
            assert_eq!(merge.pane(side).editor.read(cx).text(), expected);
        }
    });
}

#[gpui_test_core::test]
fn grouped_launch_opens_folder_differences_before_the_next_group(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    for side in ["left", "right"] {
        let root = tmp.path().join(side);
        fs::create_dir(&root).unwrap();
        for file in ["first.txt", "second.txt"] {
            fs::write(root.join(file), format!("{side} {file}")).unwrap();
        }
        fs::write(root.join("equal.txt"), "unchanged").unwrap();
    }
    let mut launch = ccmp_config::build_launch_spec(
        [
            "-a",
            "left",
            "right",
            "--diff",
            "left/equal.txt",
            "right/equal.txt",
        ]
        .map(str::to_owned),
    );
    launch.resolve_relative_to(tmp.path());
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| view.apply_launch(launch, window, cx));
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 4, "{:?}", view.error);
        assert!(matches!(view.tabs[0].view, TabView::Folder(_)));
        for (tab, expected) in view.tabs[1..]
            .iter()
            .zip(["first.txt", "second.txt", "equal.txt"])
        {
            assert_eq!(
                tab.text()
                    .unwrap()
                    .read(cx)
                    .pane(Side::Left)
                    .doc
                    .as_ref()
                    .unwrap()
                    .name,
                expected
            );
        }
        assert_eq!(view.active, Some(view.tabs[3].id));
    });
}

#[gpui_test_core::test]
fn meldcmp_and_grouped_launch_requests_use_the_same_workbench(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("左 ; 侧.txt");
    let right = tmp.path().join("右.txt");
    let saved = tmp.path().join("comparison.meldcmp");
    fs::write(&left, "left\n").unwrap();
    fs::write(&right, "right\n").unwrap();
    let paths = [&left, &right].map(|path| path.to_string_lossy().into_owned());
    ccmp_config::write_saved_comparison(&saved, "File", &paths).unwrap();
    let launch = ccmp_config::build_launch_spec([
        "--comparison-file".to_owned(),
        saved.to_string_lossy().into_owned(),
        "--diff".to_owned(),
        "-L".to_owned(),
        "本地".to_owned(),
        paths[0].clone(),
        "-L".to_owned(),
        "远端".to_owned(),
        paths[1].clone(),
    ]);
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| view.apply_launch(launch, window, cx));
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 2);
        let (kind, actual) = view.tabs[0].saved_comparison(cx).unwrap();
        assert_eq!(kind, "File");
        assert_eq!(
            actual.iter().map(PathBuf::from).collect::<Vec<_>>(),
            [&left, &right].map(|path| path.to_owned())
        );
        let TabView::Text(labeled) = &view.tabs[1].view else {
            panic!("expected text tab")
        };
        assert_eq!(
            labeled.read(cx).labels,
            [Some("本地".into()), Some("远端".into()), None]
        );
    });
}

#[gpui_test_core::test]
fn large_merge_copy_checks_the_current_result_before_applying(cx: &mut TestAppContext) {
    use std::time::Duration;

    use ccmp_service::MergeSide;
    use gpui_kit::{EntityInputHandler, component::input::Undo};

    let directory = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "base.txt", "remote.txt"].map(|name| directory.path().join(name));
    let [local, base, remote] = ["本地🧪\n", "基础\n", "远端🧪\n"]
        .map(|line| format!("anchor\n{}end", line.repeat(12_000)));
    for (path, text) in paths.iter().zip([&local, &base, &remote]) {
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto));
    let view = h.update(cx, |workbench, _, _| {
        let tab = workbench.tabs.iter().find(|tab| tab.id == id).unwrap();
        let TabView::Text(view) = &tab.view else {
            panic!("expected merge tab");
        };
        view.clone()
    });
    let edit = |cx: &mut TestAppContext, revise_result| {
        h.update(cx, |_, window, cx| {
            view.update(cx, |view, cx| {
                let stamp = view.merge.as_ref().unwrap().diff.as_ref().unwrap().0;
                view.merge_copy(stamp, 0, MergeSide::Remote, window, cx);
                assert!(view.change_job.is_some());
                if revise_result {
                    view.pane(Side::Result).editor.update(cx, |editor, cx| {
                        editor.replace_text_in_range(Some(0..0), "draft ", window, cx);
                    });
                }
            });
        });
        h.render(cx);
    };
    let check = |cx: &mut TestAppContext, expected: &str| {
        h.update(cx, |_, _, cx| {
            let view = view.read(cx);
            let pane = view.pane(Side::Result);
            assert_eq!(pane.editor.read(cx).text(), expected);
            assert!(!pane.desynced);
        });
    };
    let undo = |cx: &mut TestAppContext| {
        h.update(cx, |_, window, cx| {
            view.update(cx, |view, cx| view.edit_action(&Undo, window, cx));
        });
        cx.run_until_parked();
    };

    edit(cx, true);
    check(cx, &format!("draft {base}"));
    undo(cx);
    check(cx, &base);
    cx.executor().advance_clock(Duration::from_millis(80));
    cx.run_until_parked();
    edit(cx, false);
    check(cx, &remote);
    undo(cx);
    check(cx, &base);
}

#[gpui_test_core::test]
fn toolbar_copy_targets_the_selected_caret_or_first_change(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, VisualTestContext, component::input::RopeExt};
    use std::time::Duration;

    let h = Harness::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
    let base = "标题\n旧一\n锚甲\n锚乙\n旧二🧪\n末尾";
    let local = base.replace("旧", "本地");
    let remote = base.replace("旧", "远端");
    let sources = [local.as_str(), base, remote.as_str()];
    for (path, text) in paths.iter().zip(sources) {
        fs::write(path, text).unwrap();
    }
    for (mode, count, to) in [
        (OpenMode::Text, 2, Side::Right),
        (OpenMode::Merge, 3, Side::Result),
    ] {
        let id = h.open(cx, OpenRequest::new(paths[..count].to_vec(), mode));
        let workspace = h.update(cx, |workbench, _, _| {
            let tab = workbench.tabs.iter().find(|tab| tab.id == id).unwrap();
            let TabView::Text(workspace) = &tab.view else {
                panic!("expected a text comparison");
            };
            workspace.clone()
        });
        let click = |cx: &mut TestAppContext, from: Side| {
            h.render(cx);
            let bounds = h.update(cx, |_, _, cx| {
                workspace.read(cx).test_layout.copy_change[from.index()].get()
            });
            assert!(bounds.size.width > px(0.));
            VisualTestContext::from_window(h.window, cx)
                .simulate_click(bounds.center(), Modifiers::default());
            h.render(cx);
        };
        let check = |cx: &mut TestAppContext, expected: &str| {
            h.update(cx, |_, _, cx| {
                let view = workspace.read(cx);
                assert_eq!(view.pane(to).editor.read(cx).text(), expected);
                assert_eq!(view.pane(Side::Left).editor.read(cx).text(), local.as_str());
                if to == Side::Result {
                    assert_eq!(
                        view.pane(Side::Right).editor.read(cx).text(),
                        remote.as_str()
                    );
                }
            });
        };
        let undo = |cx: &mut TestAppContext| {
            cx.simulate_keystrokes(
                h.window,
                if cfg!(target_os = "macos") {
                    "cmd-z"
                } else {
                    "ctrl-z"
                },
            );
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(80));
            h.render(cx);
            check(cx, base);
        };
        h.update(cx, |_, window, cx| {
            workspace.update(cx, |view, cx| {
                assert_eq!(view.change_count(), 2);
                assert!(view.selected.is_none());
                view.activate_pane(to, cx);
                view.pane(to).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(0..0, cx);
                });
                view.toggle_lock(to, window, cx);
            });
        });
        click(cx, Side::Left);
        check(cx, base);
        h.update(cx, |_, window, cx| {
            workspace.update(cx, |view, cx| view.toggle_lock(to, window, cx))
        });
        click(cx, Side::Left);
        check(cx, &base.replacen("旧一", "本地一", 1));
        undo(cx);

        let place = |cx: &mut TestAppContext, selected: Option<usize>, row| {
            h.update(cx, |_, window, cx| {
                workspace.update(cx, |view, cx| {
                    assert_eq!(view.change_count(), 2);
                    assert!(view.selected.is_none());
                    view.activate_pane(to, cx);
                    if let Some(index) = selected {
                        view.jump_to_change(index, window, cx);
                    }
                    view.pane(to).editor.update(cx, |editor, cx| {
                        let offset = editor.text().line_start_offset(row);
                        editor.set_selected_range(offset..offset, cx);
                    });
                });
            });
        };
        place(cx, None, 4);
        click(cx, Side::Left);
        check(cx, &base.replacen("旧二", "本地二", 1));
        undo(cx);

        // With the second change selected, moving the caret into the first
        // still leaves the second as the explicit toolbar target.
        place(cx, Some(1), 1);
        let (from, expected) = if to == Side::Result {
            (Side::Right, "远端二")
        } else {
            (Side::Left, "本地二")
        };
        click(cx, from);
        check(cx, &base.replacen("旧二", expected, 1));
        undo(cx);
    }
    for (path, text) in paths.iter().zip(sources) {
        assert_eq!(fs::read(path).unwrap(), text.as_bytes());
    }
}

#[gpui_test_core::test]
fn difference_navigation_keeps_selections_and_rebases_after_caret_movement(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Focusable, component::input::RopeExt};

    let temp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| temp.path().join(name));
    let header = "标题🧪\n";
    let base = format!(
        "{header}{}",
        (1..120)
            .map(|row| format!("base {row}\n"))
            .collect::<String>()
    );
    let local = base
        .replace("base 30\n", "本地 30\n")
        .replace("base 75\n", "本地 75\n");
    let remote = base
        .replace("base 30\n", "远端 30\n")
        .replace("base 75\n", "远端 75\n");
    for (path, text) in paths.iter().zip([&local, &base, &remote]) {
        fs::write(path, text).unwrap();
    }

    for mode in [OpenMode::Text, OpenMode::Merge] {
        let merging = mode == OpenMode::Merge;
        let active = if merging { Side::Result } else { Side::Left };
        let mut settings = SettingsState::load(None);
        settings.data.text.align_changes = false;
        let h = Harness::with_settings(cx, settings);
        let inputs = if merging { &paths[..] } else { &paths[..2] };
        h.open(cx, OpenRequest::new(inputs.to_vec(), mode));

        let selection = 0.."标题🧪".len();
        let workspace = h.update(cx, |bench, window, cx| {
            let workspace = bench.tabs[0].text().unwrap().clone();
            workspace.update(cx, |view, cx| {
                assert_eq!(view.change_count(), 2);
                view.activate_pane(active, cx);
                for &side in view.sides() {
                    view.pane(side).editor.update(cx, |editor, cx| {
                        editor.set_selected_range_with_direction(selection.clone(), true, cx);
                        if side == active {
                            editor.focus(window, cx);
                        }
                    });
                }
            });
            workspace
        });
        h.render(cx);

        for (forward, expected) in [(true, 0), (true, 1), (false, 0), (false, 1)] {
            h.update(cx, |_, window, cx| {
                workspace.update(cx, |view, cx| view.navigate(forward, window, cx));
            });
            h.render(cx);
            h.update(cx, |_, window, cx| {
                let view = workspace.read(cx);
                assert_eq!(view.selected, Some(expected));
                assert_eq!(view.change_for_action(cx), Some(expected));
                for &side in view.sides() {
                    let editor = view.pane(side).editor.read(cx);
                    assert_eq!(editor.selected_range(), selection);
                    assert!(editor.is_selection_reversed());
                    assert!(editor.scroll_offset().y < px(0.));
                }
                assert!(
                    view.pane(active)
                        .editor
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                );
                assert!(!view.has_unsaved(cx));
            });
        }

        h.update(cx, |_, window, cx| {
            workspace.update(cx, |view, cx| {
                if merging {
                    view.next_conflict(window, cx);
                    assert_eq!(view.selected, Some(0));
                    view.next_conflict(window, cx);
                    assert_eq!(view.selected, Some(1));
                    assert_eq!(
                        view.pane(active).editor.read(cx).selected_range(),
                        selection
                    );
                }
                view.pane(active).editor.update(cx, |editor, cx| {
                    let caret = editor.text().line_start_offset(60);
                    editor.set_selected_range(caret..caret, cx);
                });
                view.navigate(true, window, cx);
                assert_eq!(view.selected, Some(1));
                assert_eq!(view.cursor_line(cx).0, 60);
            });
        });
    }
}

#[gpui_test_core::test]
fn conflict_navigation_skips_one_sided_changes_and_wraps(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| temp.path().join(name));
    for (path, changes) in paths.iter().zip([
        ["local", "local", "base", "local", "local"],
        ["base"; 5],
        ["base", "remote", "remote", "remote", "base"],
    ]) {
        let text: String = changes.iter().enumerate()
            .map(|(i, value)| format!("anchor {i}\n{value} {i}\n"))
            .collect();
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Merge));
    h.update(cx, |bench, window, cx| {
        bench.tabs[0].text().unwrap().update(cx, |view, cx| {
            assert_eq!(view.change_count(), 5);
            assert_eq!(view.merge.as_ref().unwrap().conflict_indices, [1, 3]);
            for index in [1, 3, 1] {
                view.next_conflict(window, cx);
                assert_eq!(view.selected, Some(index));
            }
        });
    });
}

#[gpui_test_core::test]
fn three_way_conflict_copy_checks_versions_and_locks_and_keeps_undo(cx: &mut TestAppContext) {
    use crate::{Side, Workspace};
    use ccmp_service::MergeSide;
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
    let [local, base, remote] = [
        "标题\r\n本地🧪\r\n尾",
        "标题\r\n基础🧪\r\n尾",
        "标题\r\n远端🧪\r\n尾",
    ];
    for (path, text) in paths.iter().zip([local, base, remote]) {
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto));
    let view: Entity<Workspace> = h.update(cx, |workbench, _, cx| {
        let tab = workbench.tabs.iter().find(|tab| tab.id == id).unwrap();
        let TabView::Text(view) = &tab.view else {
            panic!("expected merge tab");
        };
        let (kind, saved) = tab.saved_comparison(cx).unwrap();
        assert_eq!(kind, "Merge");
        assert_eq!(
            saved.into_iter().map(PathBuf::from).collect::<Vec<_>>(),
            paths
        );
        view.clone()
    });
    h.update(cx, |workbench, window, cx| {
        let stamp = view.read(cx).merge_revision().unwrap();
        workbench.activate(None, window, cx);
        view.update(cx, |view, cx| {
            assert!(!view.visible);
            view.merge_copy(stamp, 0, MergeSide::Remote, window, cx);
            assert!(!view.has_unsaved(cx));
        });
        workbench.activate(Some(id), window, cx);
    });
    let old = h.update(cx, |_, window, cx| {
        view.update(cx, |view, cx| {
            assert_eq!(view.active, Side::Result);
            let merge = view.merge.as_ref().unwrap();
            assert_eq!(merge.conflict_indices, [0]);
            let stamp = merge.diff.as_ref().unwrap().0;
            view.next_conflict(window, cx);
            assert_eq!(view.selected, Some(0));
            view.toggle_lock(Side::Result, window, cx);
            view.merge_copy(stamp, 0, MergeSide::Local, window, cx);
            assert!(!view.has_unsaved(cx));
            view.toggle_lock(Side::Result, window, cx);
            view.pane(Side::Result).editor.update(cx, |e, cx| {
                e.set_selected_range_with_direction(0.."标题".len(), true, cx);
            });
            view.merge_copy(stamp, 0, MergeSide::Local, window, cx);
            stamp
        })
    });
    h.render(cx);
    h.update(cx, |_, window, cx| {
        view.update(cx, |view, cx| {
            assert_eq!(
                view.pane(Side::Result).editor.read(cx).text(),
                local.replace("\r\n", "\n").as_str()
            );
            assert!(view.has_unsaved(cx));
            assert!(view.merge.as_ref().unwrap().conflict_indices.is_empty());
            view.next_conflict(window, cx);
            assert_eq!(view.selected, None);
            view.merge_copy(old, 0, MergeSide::Remote, window, cx);
            assert_eq!(
                view.pane(Side::Result).editor.read(cx).text(),
                local.replace("\r\n", "\n").as_str()
            );
            view.edit_action(&gpui_kit::component::input::Undo, window, cx);
        })
    });
    h.render(cx);
    h.update(cx, |_, window, cx| {
        view.update(cx, |view, cx| {
            assert_eq!(
                view.pane(Side::Result).editor.read(cx).text(),
                base.replace("\r\n", "\n").as_str()
            );
            let editor = view.pane(Side::Result).editor.read(cx);
            assert_eq!(editor.selected_range(), 0.."标题".len());
            assert!(editor.is_selection_reversed());
            view.edit_action(&gpui_kit::component::input::Redo, window, cx);
        })
    });
    h.render(cx);
    h.update(cx, |_, window, cx| {
        view.update(cx, |view, cx| {
            let editor = view.pane(Side::Result).editor.read(cx);
            assert_eq!(editor.selected_range(), 0.."标题".len());
            assert!(editor.is_selection_reversed());
            assert!(view.save_all(window, cx));
        })
    });
    h.render(cx);
    assert_eq!(fs::read_to_string(&paths[1]).unwrap(), local);
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), local);
    assert_eq!(fs::read_to_string(&paths[2]).unwrap(), remote);
}

#[gpui_test_core::test]
fn three_way_strict_copy_saves_source_separators_and_undoes_them(cx: &mut TestAppContext) {
    use ccmp_service::MergeSide;
    use gpui_kit::component::input::Undo;

    let directory = tempfile::tempdir().unwrap();
    let paths = ["本地.txt", "结果.txt", "远端.txt"].map(|name| directory.path().join(name));
    let local = "头\r\n新🧪\n新增\r锚\r\n尾";
    let original = "\u{feff}头\r\n旧🙂\r\n锚\r\n尾";
    let remote = "头\r\n远端\r\n锚\r\n尾";
    for (path, content) in paths.iter().zip([local, original, remote]) {
        fs::write(path, content).unwrap();
    }
    let h = Harness::new(cx);
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Auto));
    let workspace = h.update(cx, |workbench, window, cx| {
        let tab = workbench.tabs.iter().find(|tab| tab.id == id).unwrap();
        let TabView::Text(view) = &tab.view else {
            panic!("expected merge tab");
        };
        view.update(cx, |view, cx| {
            view.strict_eol = true;
            view.refresh_diff(true, window, cx);
        });
        view.clone()
    });
    h.render(cx);
    h.update(cx, |_, window, cx| {
        workspace.update(cx, |view, cx| {
            let (stamp, diff) = view.merge.as_ref().unwrap().diff.as_ref().unwrap();
            let conflict = diff
                .chunks
                .iter()
                .position(|chunk| chunk.kind == "conflict")
                .unwrap();
            view.merge_copy(*stamp, conflict, MergeSide::Local, window, cx);
        });
    });
    h.render(cx);
    let save = |cx: &mut TestAppContext| {
        h.update(cx, |_, window, cx| {
            workspace.update(cx, |view, cx| assert!(view.save_all(window, cx)));
        });
        h.render(cx);
    };
    save(cx);
    assert_eq!(
        fs::read(&paths[1]).unwrap(),
        format!("\u{feff}{local}").as_bytes()
    );
    h.update(cx, |_, window, cx| {
        workspace.update(cx, |view, cx| view.edit_action(&Undo, window, cx));
    });
    h.render(cx);
    save(cx);
    assert_eq!(fs::read(&paths[1]).unwrap(), original.as_bytes());
    assert_eq!(fs::read(&paths[0]).unwrap(), local.as_bytes());
    assert_eq!(fs::read(&paths[2]).unwrap(), remote.as_bytes());
}

#[gpui_test_core::test]
fn launch_auto_merge_writes_only_the_requested_output_and_can_undo(cx: &mut TestAppContext) {
    use crate::Side;
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["always", "--diff", "@blank", "合并.txt"].map(|name| tmp.path().join(name));
    for (path, text) in paths.iter().zip([
        "first\n甲🧪\nlast",
        "first\noriginal\nlast",
        "first\n乙🧫\nlast",
    ]) {
        fs::write(path, text).unwrap();
    }
    let mut launch = ccmp_config::build_launch_spec(
        [
            "--auto-merge",
            "--output=合并.txt",
            "--",
            "always",
            "--diff",
            "@blank",
        ]
        .map(str::to_owned),
    );
    launch.resolve_relative_to(tmp.path());
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| view.apply_launch(launch, window, cx));
    h.render(cx);
    let output = fs::read_to_string(&paths[3]).unwrap();
    assert_eq!(
        output,
        "first\n<<<<<<< LOCAL\n甲🧪\n=======\n乙🧫\n>>>>>>> REMOTE\nlast"
    );
    assert_eq!(
        fs::read_to_string(&paths[1]).unwrap(),
        "first\noriginal\nlast"
    );
    let work = h.update(cx, |workbench, window, cx| {
        assert!(!workbench.recent[0].auto_merge && workbench.recent[0].output.is_none());
        let TabView::Text(view) = &workbench.tabs[0].view else {
            panic!("expected merge tab");
        };
        view.update(cx, |view, cx| {
            assert!(!view.has_unsaved(cx));
            let merge = view.merge.as_ref().unwrap();
            assert!(merge.show_log);
            let log = &merge.log;
            assert_eq!(log.len(), 2);
            assert!(log.iter().all(|(error, line)| !error
                && line.starts_with('[')
                && line.as_bytes()[9] == b']'));
            assert!(log[1].1.contains("合并.txt"));
            let expected = log
                .iter()
                .map(|(_, line)| line.as_ref())
                .collect::<Vec<_>>()
                .join("\n");
            view.copy_merge_log(cx);
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some(expected)
            );
            view.clear_merge_log(cx);
            assert!(view.merge.as_ref().unwrap().log.is_empty());
            view.edit_action(&gpui_kit::component::input::Undo, window, cx);
        });
        view.clone()
    });
    h.render(cx);
    h.update(cx, |_, _, cx| {
        assert!(work.read(cx).has_unsaved(cx));
        assert_eq!(
            work.read(cx).pane(Side::Result).editor.read(cx).text(),
            "first\noriginal\nlast"
        );
    });
    assert_eq!(fs::read_to_string(&paths[3]).unwrap(), output);
    fs::write(&paths[3], "external change").unwrap();
    h.update(cx, |_, window, cx| {
        work.update(cx, |view, cx| {
            view.write(Side::Result, None, false, window, cx)
        });
    });
    h.render(cx);
    h.update(cx, |_, _, cx| {
        let view = work.read(cx);
        assert!(matches!(
            view.save_issue_at(Side::Result).map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::ExternalChange { .. }))
        ));
        assert!(view.has_unsaved(cx));
        let merge = view.merge.as_ref().unwrap();
        assert!(merge.show_log);
        let log = &merge.log;
        assert_eq!(log.len(), 1);
        assert!(log[0].0 && log[0].1.contains("合并.txt"));
    });
    assert_eq!(fs::read_to_string(&paths[3]).unwrap(), "external change");
    let copy = tmp.path().join("恢复结果.txt");
    h.update(cx, |_, window, cx| {
        work.update(cx, |view, cx| {
            view.write(Side::Result, Some(copy.clone()), true, window, cx)
        });
    });
    h.render(cx);
    h.update(cx, |_, _, cx| {
        let view = work.read(cx);
        assert!(!view.has_unsaved(cx));
        let log = &view.merge.as_ref().unwrap().log;
        assert_eq!(log.len(), 2);
        assert!(!log[1].0 && log[1].1.contains("恢复结果.txt"));
    });
    assert_eq!(fs::read_to_string(copy).unwrap(), "first\noriginal\nlast");
}

#[gpui_test_core::test]
fn grouped_launches_compare_the_written_merge_output_and_continue_after_save_failure(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let [local, result, remote, output, bad_output] = [
        "local.txt",
        "current.txt",
        "remote.txt",
        "结果.txt",
        "not-a-file",
    ]
    .map(|name| dir.path().join(name));
    let merged = "first\n本地🧪\nlast";
    let base = "first\noriginal\nlast";
    fs::write(&local, merged).unwrap();
    fs::write(&result, base).unwrap();
    fs::write(&remote, base).unwrap();
    fs::create_dir(&bad_output).unwrap();
    for (destination, following) in [(&output, &output), (&bad_output, &local)] {
        let launch = ccmp_config::build_launch_spec(
            [
                "--auto-merge",
                "-o",
                destination.to_str().unwrap(),
                local.to_str().unwrap(),
                result.to_str().unwrap(),
                remote.to_str().unwrap(),
                "--diff",
                following.to_str().unwrap(),
                remote.to_str().unwrap(),
            ]
            .map(str::to_owned),
        );
        let h = Harness::new(cx);
        h.update(cx, |view, window, cx| view.apply_launch(launch, window, cx));
        h.render(cx);
        let successful = destination == &output;
        h.update(cx, |view, window, cx| {
            assert!(view.opening.is_none() && view.queue.is_empty());
            assert_eq!(
                view.tabs.len(),
                2,
                "comparison after {destination:?}: {:?}",
                view.error
            );
            assert_eq!(view.active, Some(view.tabs[1].id));
            let committed = view.tabs[0].text().unwrap().read(cx);
            assert_eq!(committed.has_unsaved(cx), !successful);
            assert_eq!(committed.pane(Side::Result).editor.read(cx).text(), merged);
            let log = &committed.merge.as_ref().unwrap().log;
            assert!(log.iter().any(|(error, _)| *error != successful));
            let later = view.tabs[1].text().unwrap().read(cx);
            let left = later.pane(Side::Left);
            assert_eq!(PathBuf::from(&left.doc.as_ref().unwrap().path), *following);
            assert_eq!(left.editor.read(cx).text(), merged);
            window.remove_window();
        });
        assert_eq!(fs::read_to_string(&result).unwrap(), base);
        assert!(bad_output.is_dir());
    }
    assert_eq!(fs::read_to_string(output).unwrap(), merged);
}

#[gpui_test_core::test]
fn merge_log_docks_below_the_editors_and_reopens_only_in_its_own_tab(cx: &mut TestAppContext) {
    use ccmp_service::MergeOperation;
    use gpui_kit::{Modifiers, VisualTestContext};

    let tmp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
    for (path, text) in paths.iter().zip(["头\n本地\n", "头\n基础\n", "头\n基础\n"]) {
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    h.resize(cx, px(960.), px(600.));
    let id = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Merge));
    let work = h.update(cx, |bench, window, cx| {
        let work = bench.tabs[0].text().unwrap().clone();
        work.update(cx, |view, cx| {
            assert!(!view.merge.as_ref().unwrap().show_log);
            view.start_merge(MergeOperation::Auto, None, window, cx);
        });
        work
    });
    h.render(cx);
    let close = h.update(cx, |_, window, cx| {
        let view = work.read(cx);
        assert!(view.merge.as_ref().unwrap().show_log);
        let button = view.test_layout.merge_log_close.get();
        let header = view.test_layout.pane_header[Side::Result.index()].get();
        assert!(button.top() > header.bottom() && button.bottom() < window.viewport_size().height);
        assert!(button.size.width >= px(24.));
        button.center()
    });
    let mut visual = VisualTestContext::from_window(h.window, cx);
    visual.simulate_click(close, Modifiers::default());
    h.render(cx);
    h.update(cx, |_, _, cx| {
        let merge = work.read(cx).merge.as_ref().unwrap();
        assert!(!merge.show_log && merge.log.len() == 1);
    });

    let other = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Merge));
    h.update(cx, |bench, _, cx| {
        work.update(cx, |view, cx| {
            let mut meta = view.pane(Side::Result).doc.clone().unwrap();
            for i in 0..205 {
                meta.path = format!("结果-{i:03}.txt");
                view.log_result_saved(Side::Result, &meta);
            }
            cx.notify();
        });
        assert_eq!(bench.active, Some(other));
        let active = bench.tabs[1]
            .text()
            .unwrap()
            .read(cx)
            .merge
            .as_ref()
            .unwrap();
        assert!(!active.show_log && active.log.is_empty());
    });
    h.update(cx, |bench, window, cx| bench.select(Some(id), window, cx));
    h.render(cx);
    h.update(cx, |_, _, cx| {
        let merge = work.read(cx).merge.as_ref().unwrap();
        assert!(merge.show_log);
        assert_eq!(merge.log.len(), 200);
        assert!(merge.log.front().unwrap().1.contains("结果-005.txt"));
        assert!(merge.log.back().unwrap().1.contains("结果-204.txt"));
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "头\n基础\n");
    });
}

#[gpui_test_core::test]
fn bulk_merge_saves_mixed_endings_and_restores_them_on_undo_and_redo(cx: &mut TestAppContext) {
    use ccmp_service::MergeOperation;
    use gpui_kit::component::input::{Redo, Undo};

    let tmp = tempfile::tempdir().unwrap();
    let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
    let base = "\u{feff}标题\r\n基础\n保留\r锚点\r\n结尾\n最后";
    let merged = "\u{feff}标题\r\n甲🧪\n保留\r新增\r\n锚点\r\n乙🧫\n最后";
    for (path, text) in paths.iter().zip([
        "标题\n甲🧪\n保留\n新增\n锚点\n结尾\n最后",
        base,
        "标题\n基础\n保留\n锚点\n乙🧫\n最后",
    ]) {
        fs::write(path, text).unwrap();
    }
    let h = Harness::new(cx);
    h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Merge));
    let merge = h.update(cx, |workbench, window, cx| {
        let merge = workbench.tabs[0].text().unwrap().clone();
        merge.update(cx, |view, cx| {
            view.pane(Side::Result).editor.update(cx, |e, cx| {
                e.set_selected_range_with_direction(3..6, true, cx);
            });
            view.start_merge(MergeOperation::Auto, None, window, cx)
        });
        merge
    });
    h.render(cx);
    for (action, expected) in [
        (None, merged),
        (Some(&Undo as &dyn gpui_kit::Action), base),
        (Some(&Redo as &dyn gpui_kit::Action), merged),
    ] {
        if let Some(action) = action {
            h.update(cx, |_, window, cx| {
                merge.update(cx, |view, cx| view.edit_action(action, window, cx))
            });
            h.render(cx);
        }
        h.update(cx, |_, window, cx| {
            merge.update(cx, |view, cx| {
                let pane = view.pane(Side::Result);
                assert!(!pane.desynced);
                assert!(pane.doc.as_ref().unwrap().mixed_eol);
                let editor = pane.editor.read(cx);
                if expected == base {
                    assert_eq!(editor.selected_range(), 3..6);
                    assert!(editor.is_selection_reversed());
                } else {
                    assert_eq!(editor.selected_range(), 0..editor.text().len());
                    assert!(!editor.is_selection_reversed());
                }
                assert!(view.save_all(window, cx));
            });
        });
        h.render(cx);
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), expected);
    }
}

#[gpui_test_core::test]
fn strict_bulk_merge_replays_text_and_ending_only_changes(cx: &mut TestAppContext) {
    use ccmp_service::MergeOperation;
    use gpui_kit::component::input::{Redo, Undo};

    let base = "\u{feff}头\n锚\n甲🧪\n最后";
    for (local, remote, merged, text_changed) in [
        (
            "头\r\n锚\n甲🧪\n最后",
            "头\n锚\n甲🧪\r最后",
            "\u{feff}头\r\n锚\n甲🧪\r最后",
            false,
        ),
        (
            "头新\r\n锚\n甲🧪\n最后",
            "头\n锚\n甲🧪\n最后\r",
            "\u{feff}头新\r\n锚\n甲🧪\n最后\r",
            true,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["local.txt", "result.txt", "remote.txt"].map(|name| tmp.path().join(name));
        for (path, text) in paths.iter().zip([local, base, remote]) {
            fs::write(path, text).unwrap();
        }
        let h = Harness::new(cx);
        h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Merge));
        let (merge, before) = h.update(cx, |workbench, window, cx| {
            let merge = workbench.tabs[0].text().unwrap().clone();
            let version = merge.update(cx, |view, cx| {
                view.strict_eol = true;
                let pane = view.pane(Side::Result);
                let version = pane.doc.as_ref().unwrap().version;
                pane.editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(0..3, true, cx);
                });
                view.start_merge(MergeOperation::Auto, None, window, cx);
                version
            });
            (merge, version)
        });
        h.render(cx);
        for (i, (action, expected)) in [
            (None, merged),
            (Some(&Undo as &dyn gpui_kit::Action), base),
            (Some(&Redo as &dyn gpui_kit::Action), merged),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(action) = action {
                h.update(cx, |_, window, cx| {
                    merge.update(cx, |view, cx| view.edit_action(action, window, cx))
                });
                h.render(cx);
            }
            h.update(cx, |_, window, cx| {
                merge.update(cx, |view, cx| {
                    let pane = view.pane(Side::Result);
                    assert!(!pane.desynced);
                    let meta = pane.doc.as_ref().unwrap();
                    assert_eq!(meta.version, before + i as u64 + 1);
                    assert_eq!(meta.mixed_eol, expected == merged);
                    if !text_changed || expected == base {
                        let editor = pane.editor.read(cx);
                        assert_eq!(editor.selected_range(), 0..3);
                        assert!(editor.is_selection_reversed());
                    }
                    assert!(view.save_all(window, cx));
                });
            });
            h.render(cx);
            assert_eq!(fs::read(&paths[1]).unwrap(), expected.as_bytes());
        }
        assert_eq!(fs::read(&paths[0]).unwrap(), local.as_bytes());
        assert_eq!(fs::read(&paths[2]).unwrap(), remote.as_bytes());
    }
}

#[gpui_test_core::test]
fn real_git_pair_labels_distinguish_empty_missing_and_present_files(cx: &mut TestAppContext) {
    use ccmp_service::repository::{self, EntryState};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        let mut command = std::process::Command::new("git");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(0x0800_0000);
        }
        let output = command
            .current_dir(root)
            .args([
                "-c",
                "user.name=CCMP Test",
                "-c",
                "user.email=ccmp-test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
                "-c",
                "core.hooksPath=.git/disabled-hooks",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let new = "新文件 🧪.txt";
    let gone = "已删除.txt";
    let returned = "刚恢复的空文件.txt";
    git(&["init", "-q", "-b", "main"]);
    for name in [gone, returned] {
        fs::write(root.join(name), "in the commit\n").unwrap();
    }
    git(&["add", "--", gone, returned]);
    git(&["commit", "-qm", "base"]);
    for name in [gone, returned] {
        fs::remove_file(root.join(name)).unwrap();
    }
    fs::write(root.join(new), "new on disk\n").unwrap();

    let status = repository::status_at(root).unwrap();
    let index = |name, state| {
        status
            .entries
            .iter()
            .position(|entry| entry.path == name && entry.state == state)
            .unwrap()
    };
    let h = Harness::new(cx);
    let repository_id = h.open(
        cx,
        OpenRequest::new(vec![root.to_owned()], OpenMode::Repository),
    );
    let repo = h.update(cx, |view, _, _| {
        let TabView::Repository(repo) = &view.tabs[0].view else {
            panic!("expected repository tab");
        };
        repo.clone()
    });
    // Recreate a file after the status scan. A present zero-byte file still
    // has a writable working-tree pane and must be labeled as present.
    fs::write(root.join(returned), "").unwrap();

    let cases = [
        (
            index(new, EntryState::Unversioned),
            [format!("{new} (empty)"), new.into()],
            ["", "new on disk\n"],
            false,
        ),
        (
            index(gone, EntryState::Missing),
            [format!("{gone} (HEAD)"), format!("{gone} (missing)")],
            ["in the commit\n", ""],
            true,
        ),
        (
            index(returned, EntryState::Missing),
            [format!("{returned} (HEAD)"), returned.into()],
            ["in the commit\n", ""],
            false,
        ),
    ];
    for (index, labels, texts, missing) in cases {
        h.update(cx, |view, window, cx| {
            view.set_language(NativeLanguage::English, window, cx);
            view.select(Some(repository_id), window, cx);
            repo.update(cx, |view, cx| view.compare(0, index, cx));
        });
        h.render(cx);
        h.update(cx, |view, _, cx| {
            assert!(view.error.is_none());
            let comparison = view.tabs.last().unwrap().text().unwrap().read(cx);
            for (i, side) in Side::ALL.into_iter().enumerate() {
                let pane = comparison.pane(side);
                assert_eq!(
                    comparison.labels[side.index()].as_deref(),
                    Some(labels[i].as_str())
                );
                assert_eq!(pane.editor.read(cx).text(), texts[i]);
                assert_eq!(pane.readonly(), side == Side::Left || missing);
            }
        });
    }
    h.update(cx, |view, window, cx| {
        view.set_language(NativeLanguage::Chinese, window, cx);
        view.select(Some(repository_id), window, cx);
        repo.update(cx, |view, cx| {
            view.compare(0, index(gone, EntryState::Missing), cx)
        });
    });
    h.render(cx);
    h.update(cx, |view, _, cx| {
        let comparison = view.tabs.last().unwrap().text().unwrap().read(cx);
        assert_eq!(
            comparison.labels[Side::Right.index()].as_deref(),
            Some("已删除.txt（缺失）")
        );
        assert!(comparison.pane(Side::Right).readonly());
    });
    assert!(!root.join(gone).exists());
    assert_eq!(fs::read(root.join(new)).unwrap(), b"new on disk\n");
    assert_eq!(fs::metadata(root.join(returned)).unwrap().len(), 0);
}

#[gpui_test_core::test]
#[ignore = "requires real Mercurial executable"]
fn mercurial_moved_file_opens_parent_text_and_editable_working_copy(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let hg = |args: &[&str]| {
        let output = std::process::Command::new("hg")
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
    fs::write(root.join("before.txt"), "原文\n").unwrap();
    hg(&["add", "before.txt"]);
    hg(&["commit", "-u", "QA", "-m", "base"]);
    hg(&["rename", "before.txt", "after.txt"]);
    fs::write(root.join("after.txt"), "新内容\n").unwrap();
    let rows = ccmp_service::repository::status_at(root).unwrap().entries;
    let index = rows.iter().position(|row| row.path == "after.txt").unwrap();
    let h = Harness::new(cx);
    h.open(
        cx,
        OpenRequest::new(vec![root.to_owned()], OpenMode::Repository),
    );
    h.update(cx, |workbench, _, cx| {
        let TabView::Repository(repo) = &workbench.tabs[0].view else {
            panic!("expected repository tab");
        };
        repo.update(cx, |view, cx| view.compare(0, index, cx));
    });
    h.render(cx);
    h.update(cx, |workbench, _, cx| {
        assert_eq!(workbench.tabs.len(), 2);
        let comparison = workbench.tabs[1].text().unwrap().read(cx);
        for (side, text, name) in [
            (Side::Left, "原文\n", "before.txt"),
            (Side::Right, "新内容\n", "after.txt"),
        ] {
            let pane = comparison.pane(side);
            assert_eq!(pane.editor.read(cx).text(), text);
            assert_eq!(pane.readonly(), side == Side::Left);
            assert!(
                comparison.labels[side.index()]
                    .as_deref()
                    .unwrap()
                    .starts_with(name)
            );
        }
    });
}

#[gpui_test_core::test]
fn real_git_rename_compares_the_old_path_and_unstages_only_the_move(cx: &mut TestAppContext) {
    use ccmp_service::repository::{self, VcAction};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        let mut command = std::process::Command::new("git");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(0x0800_0000);
        }
        let output = command.current_dir(root).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    git(&["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "CCMP Test"),
        ("user.email", "ccmp-test@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.hooksPath", ".git/disabled-hooks"),
        ("status.renames", "true"),
    ] {
        git(&["config", "--local", key, value]);
    }
    let old = "旧 [文本].txt";
    let new = "--新 [文本].txt";
    fs::write(root.join(old), "original\n").unwrap();
    git(&["add", "--", old]);
    git(&["commit", "-qm", "base"]);
    git(&["mv", "--", old, new]);
    fs::write(root.join(new), "working draft\n").unwrap();
    fs::write(root.join("unrelated.txt"), "other change\n").unwrap();
    git(&["add", "--", "unrelated.txt"]);
    let snapshot = repository::status_at(root).unwrap();
    let other = snapshot
        .entries
        .iter()
        .position(|entry| entry.path == "unrelated.txt")
        .unwrap();
    let index = snapshot
        .entries
        .iter()
        .position(|entry| {
            entry.path == new && entry.old_path.as_deref() == Some(old) && entry.staged
        })
        .unwrap();

    let h = Harness::new(cx);
    let id = h.open(
        cx,
        OpenRequest::new(vec![root.to_owned()], OpenMode::Repository),
    );
    let repo = h.update(cx, |workbench, window, cx| {
        let TabView::Repository(view) = &workbench.tabs[0].view else {
            panic!("expected repository tab");
        };
        let repo = view.clone();
        view.update(cx, |view, cx| view.compare(0, index, cx));
        workbench.select(None, window, cx);
        repo
    });
    h.render(cx);
    h.update(cx, |workbench, window, cx| {
        assert!(workbench.active.is_none() && workbench.error.is_none());
        assert_eq!(workbench.tabs.len(), 1);
        workbench.select(Some(id), window, cx);
        // Two clicks in the same event turn. Only the newest comparison may
        // open a tab or enter recent history after Git has read the blobs.
        repo.update(cx, |view, cx| view.compare(0, other, cx));
        repo.update(cx, |view, cx| view.compare(0, index, cx));
    });
    h.render(cx);
    h.update(cx, |workbench, window, cx| {
        assert_eq!(workbench.tabs.len(), 2);
        let comparison = workbench.tabs[1].text().unwrap().read(cx);
        assert!(
            comparison.labels[Side::Left.index()]
                .as_deref()
                .unwrap()
                .starts_with(old)
        );
        assert_eq!(comparison.labels[Side::Right.index()].as_deref(), Some(new));
        assert!(comparison.pane(Side::Left).readonly());
        assert_eq!(
            comparison.pane(Side::Left).editor.read(cx).text(),
            "original\n"
        );
        assert_eq!(
            comparison.pane(Side::Right).editor.read(cx).text(),
            "working draft\n"
        );
        workbench.select(Some(id), window, cx);
        repo.update(cx, |view, cx| {
            view.file_action(0, index, VcAction::Unstage, window, cx)
        });
    });
    h.render(cx);
    assert_eq!(
        git(&["diff", "--cached", "--name-only", "-z"]),
        b"unrelated.txt\0"
    );
    assert_eq!(fs::read(root.join(new)).unwrap(), b"working draft\n");
    assert!(!root.join(old).exists());
}

#[gpui_test_core::test]
#[ignore = "requires real svn and svnadmin executables"]
fn subversion_conflict_and_replacement_open_base_pairs_from_the_repository_tab(
    cx: &mut TestAppContext,
) {
    use ccmp_service::repository::{self, EntryState, VcAction, VcCommand};

    let sandbox = tempfile::tempdir().unwrap();
    let root = sandbox.path();
    let origin = root.join("origin");
    let run = |program: &str, directory: &std::path::Path, args: &[&str]| {
        let mut command = std::process::Command::new(program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(0x0800_0000);
        }
        let result = command.current_dir(directory).args(args).output().unwrap();
        assert!(
            result.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    let svn = |directory: &std::path::Path, args: &[&str]| {
        let mut command = vec!["--non-interactive", "--no-auth-cache"];
        command.extend_from_slice(args);
        run("svn", directory, &command);
    };
    run("svnadmin", root, &["create", origin.to_str().unwrap()]);
    let uri = url::Url::from_directory_path(&origin).unwrap();
    svn(root, &["checkout", uri.as_str(), "working"]);
    let working = root.join("working");
    let name = "prop & @.txt";
    let literal = "./prop & @.txt@";
    let replaced = "copy & @.txt";
    let replaced_target = "./copy & @.txt@";
    fs::write(working.join(name), "tracked text\n").unwrap();
    fs::write(working.join(replaced), "old destination\n").unwrap();
    fs::write(working.join("source.txt"), "text from the source\n").unwrap();
    svn(&working, &["add", literal, replaced_target, "source.txt"]);
    svn(&working, &["propset", "ccmp:color", "base", literal]);
    repository::commit(&working, "fixture").unwrap();
    svn(root, &["checkout", uri.as_str(), "incoming"]);
    let incoming = root.join("incoming");
    svn(&working, &["propset", "ccmp:color", "local", literal]);
    svn(&incoming, &["propset", "ccmp:color", "remote", literal]);
    repository::commit(&incoming, "incoming property").unwrap();
    assert!(
        repository::command(&working, VcCommand::Update)
            .unwrap()
            .success
    );
    svn(&working, &["delete", "--", replaced_target]);
    svn(&working, &["copy", "--", "source.txt", replaced_target]);
    fs::rename(&origin, root.join("origin-offline")).unwrap();

    let status = repository::status_at(&working).unwrap();
    let index = status
        .entries
        .iter()
        .position(|entry| entry.path == name && entry.state == EntryState::Conflict)
        .unwrap();
    let h = Harness::new(cx);
    let id = h.open(
        cx,
        OpenRequest::new(vec![working.clone()], OpenMode::Repository),
    );
    let repo = h.update(cx, |view, _, cx| {
        let TabView::Repository(repo) = &view.tabs[0].view else {
            panic!("expected a Subversion tab");
        };
        repo.update(cx, |view, cx| view.compare(0, index, cx));
        repo.clone()
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 2);
        let comparison = view.tabs[1].text().unwrap().read(cx);
        assert_eq!(
            comparison.labels[Side::Left.index()].as_deref(),
            Some("prop & @.txt (BASE)")
        );
        assert!(comparison.pane(Side::Left).readonly());
        assert!(!comparison.pane(Side::Right).readonly());
        for side in [Side::Left, Side::Right] {
            assert_eq!(
                comparison.pane(side).editor.read(cx).text(),
                "tracked text\n"
            );
        }
        view.select(Some(id), window, cx);
        repo.update(cx, |view, cx| {
            for action in [VcAction::Discard, VcAction::Remove] {
                view.file_action(0, index, action, window, cx);
                assert!(!view.busy(), "a conflicted row accepted {action:?}");
            }
            view.file_action(0, index, VcAction::Resolve, window, cx)
        });
    });
    h.render(cx);
    let refreshed = repository::status_at(&working).unwrap();
    assert!(
        refreshed
            .entries
            .iter()
            .any(|entry| entry.path == name && entry.state == EntryState::Modified)
    );
    assert_eq!(fs::read(working.join(name)).unwrap(), b"tracked text\n");

    let index = refreshed
        .entries
        .iter()
        .position(|entry| entry.path == replaced && entry.state == EntryState::Modified)
        .unwrap();
    h.update(cx, |_, _, cx| {
        repo.update(cx, |view, cx| view.compare(0, index, cx));
    });
    h.render(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.tabs.len(), 2, "the earlier snapshot is stale");
        assert!(!repo.read(cx).busy());
        repo.read(cx).list_focus_handle().focus(window, cx);
    });
    cx.simulate_keystrokes(h.window, "home enter");
    h.render(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.tabs.len(), 3);
        let comparison = view.tabs[2].text().unwrap().read(cx);
        assert_eq!(
            comparison.labels[Side::Left.index()].as_deref(),
            Some("copy & @.txt (BASE)")
        );
        assert!(comparison.pane(Side::Left).readonly());
        assert_eq!(
            comparison.pane(Side::Left).editor.read(cx).text(),
            "old destination\n"
        );
        assert_eq!(
            comparison.pane(Side::Right).editor.read(cx).text(),
            "text from the source\n"
        );
    });
}

#[gpui_test_core::test]
fn real_git_conflict_opens_readonly_index_sides_and_stages_the_saved_result(
    cx: &mut TestAppContext,
) {
    use crate::Side;
    use ccmp_service::{
        MergeSide,
        repository::{self, EntryState, VcAction},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "-c",
                "user.name=CCMP Test",
                "-c",
                "user.email=ccmp-test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
            ])
            .arg(format!(
                "core.hooksPath={}",
                root.join(".git/disabled-hooks").display()
            ))
            .args(args)
            .output()
            .unwrap()
    };
    let checked = |args: &[&str]| {
        let out = git(args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    checked(&["init", "-q", "-b", "main"]);
    let path = root.join("--work.txt");
    fs::write(&path, "before\n").unwrap();
    checked(&["add", "--", "--work.txt"]);
    checked(&["commit", "-qm", "base"]);
    checked(&["branch", "remote"]);
    fs::write(&path, "ours\n").unwrap();
    checked(&["commit", "-qam", "ours"]);
    checked(&["checkout", "-q", "remote"]);
    fs::write(&path, "theirs\n").unwrap();
    checked(&["commit", "-qam", "theirs"]);
    checked(&["checkout", "-q", "main"]);
    assert!(!git(&["merge", "remote"]).status.success());
    let status = repository::status(root).unwrap();
    let index = status
        .entries
        .iter()
        .position(|e| e.path == "--work.txt" && e.state == EntryState::Conflict)
        .unwrap();
    assert!(!status.entries[index].staged);

    let h = Harness::new(cx);
    let id = h.open(
        cx,
        OpenRequest::new(vec![root.to_owned()], OpenMode::Repository),
    );
    let repo = h.update(cx, |workbench, window, cx| {
        let tab = workbench.tabs.iter().find(|tab| tab.id == id).unwrap();
        assert_eq!(tab.saved_comparison(cx).unwrap().0, "Version control");
        let TabView::Repository(view) = &tab.view else {
            panic!("expected repository tab");
        };
        assert!(view.read(cx).list_focus_handle().is_focused(window));
        view.clone()
    });
    cx.simulate_keystrokes(h.window, "home enter");
    h.render(cx);
    let text = h.update(cx, |workbench, window, cx| {
        assert_eq!(workbench.tabs.len(), 2);
        assert!(!workbench.tabs[1].can_export(cx));
        let TabView::Text(view) = &workbench.tabs[1].view else {
            panic!("expected conflict text tab");
        };
        view.update(cx, |view, cx| {
            assert!(view.pane(Side::Left).readonly() && view.pane(Side::Right).readonly());
            assert_eq!(view.pane(Side::Left).editor.read(cx).text(), "ours\n");
            assert_eq!(view.pane(Side::Right).editor.read(cx).text(), "theirs\n");
            let (stamp, diff) = view.merge.as_ref().unwrap().diff.as_ref().unwrap();
            assert_eq!(diff.chunks[0].kind, "conflict");
            view.merge_copy(*stamp, 0, MergeSide::Remote, window, cx);
        });
        view.clone()
    });
    h.render(cx);
    h.update(cx, |_, window, cx| {
        text.update(cx, |view, cx| {
            assert!(view.save_all(window, cx));
        })
    });
    h.render(cx);
    assert_eq!(
        fs::read_to_string(&path).unwrap().replace("\r\n", "\n"),
        "theirs\n"
    );
    h.update(cx, |workbench, window, cx| {
        workbench.select(Some(id), window, cx);
        repo.update(cx, |view, cx| {
            view.file_action(0, index, VcAction::Add, window, cx)
        });
    });
    h.render(cx);
    let status = repository::status(root).unwrap();
    assert!(status.entries.iter().any(|entry| entry.path == "--work.txt"
        && entry.staged
        && entry.state != EntryState::Conflict));
}

use std::{fs, path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, ClipboardItem, Context, ElementInputHandler, Entity,
    InputHandler, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, TestAppContext, Window,
    WindowBounds, WindowOptions, point, px, size,
};

use crate::{Notice, Replace, SaveError, SaveProblem, Side, Workspace};

#[gpui_test_core::test]
fn platform_tag_input_is_undoable_in_both_presentations(cx: &mut TestAppContext) {
    let source = "\u{feff}标题🧪\r\n<ui:Pane label=\"原值\"\r尾行";
    let opening = "标题🧪\n<ui:Pane label=\"原值\"";
    let edited = "标题🧪\n<ui:Pane label=\"原值\"></ui:Pane>\n尾行";
    for aligned in [false, true] {
        let h = Harness::open_named(cx, ["left.xml", "right.xml"], [source.as_bytes(), b""]);
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.align_changes = aligned;
            view.apply_display(display, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(opening.len()..opening.len(), cx);
            });
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.projected_rows(cx).is_some(), aligned)
        });
        h.visual(cx).simulate_input(">");
        h.assert_text(cx, Side::Left, edited);
        let caret = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.read(cx).selected_range()
            })
        };
        let inside = opening.len() + 1;
        assert_eq!(caret(cx), inside..inside);
        h.press(cx, EDIT_KEYS[0]);
        h.assert_text(cx, Side::Left, &format!("{opening}\n尾行"));
        assert_eq!(caret(cx), opening.len()..opening.len());
        h.press(cx, EDIT_KEYS[1]);
        h.assert_text(cx, Side::Left, edited);
        assert_eq!(caret(cx), inside..inside);
        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        assert_eq!(
            fs::read(&h.paths[0]).unwrap(),
            "\u{feff}标题🧪\r\n<ui:Pane label=\"原值\"></ui:Pane>\r尾行".as_bytes()
        );
    }
}

#[gpui_test_core::test]
fn platform_tag_input_ignores_locked_panes_paste_and_selection(cx: &mut TestAppContext) {
    let h = Harness::open_named(cx, ["left.html", "right.jinja"], [b"<main", b"{}"]);
    h.update(cx, |view, window, cx| {
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selected_range(5..5, cx);
        });
        view.toggle_lock(Side::Left, window, cx);
    });
    h.frame(cx);
    h.visual(cx).simulate_input(">");
    h.assert_text(cx, Side::Left, "<main");

    h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(">".into())));
    h.press(cx, EDIT_KEYS[2]);
    h.assert_text(cx, Side::Left, "<main>");

    h.update(cx, |view, _, cx| {
        view.pane(Side::Left)
            .editor
            .update(cx, |editor, cx| editor.set_selected_range(5..6, cx));
    });
    h.frame(cx);
    h.visual(cx).simulate_input(">");
    h.assert_text(cx, Side::Left, "<main>");

    h.update(cx, |view, window, cx| {
        view.pane(Side::Right).editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selected_range(1..1, cx);
        });
    });
    h.frame(cx);
    h.visual(cx).simulate_input("%");
    h.assert_text(cx, Side::Right, "{%%}");
    h.update(cx, |view, _, cx| {
        assert_eq!(
            view.pane(Side::Right).editor.read(cx).selected_range(),
            2..2
        );
    });
}

#[gpui_test_core::test]
fn punctuation_edits_only_change_the_characters_requested(cx: &mut TestAppContext) {
    let prefix = "中文🧪\ncall";
    let source = "\u{feff}中文🧪\r\ncall()\r尾";
    let h = Harness::open_named(cx, ["left.js", "right.js"], [source.as_bytes(), b""]);
    let focus = |cx: &mut TestAppContext, side, at| {
        h.update(cx, |view, window, cx| {
            view.pane(side).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(at..at, cx);
            });
        });
        h.frame(cx);
    };
    focus(cx, Side::Left, prefix.len() + 1);
    h.press(cx, "backspace");
    h.assert_text(cx, Side::Left, &format!("{prefix})\n尾"));
    h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
    h.frame(cx);
    assert_eq!(
        fs::read(&h.paths[0]).unwrap(),
        "\u{feff}中文🧪\r\ncall)\r尾".as_bytes()
    );
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, &format!("{prefix}()\n尾"));
    h.press(cx, EDIT_KEYS[1]);
    h.assert_text(cx, Side::Left, &format!("{prefix})\n尾"));

    focus(cx, Side::Right, 0);
    let mut expected = String::new();
    for ch in ["(", "[", "{", "\"", "'"] {
        h.input(cx, Side::Right, |input, window, cx| {
            input.replace_text_in_range(None, ch, window, cx);
        });
        expected.push_str(ch);
        h.assert_text(cx, Side::Right, &expected);
    }
}

#[gpui_test_core::test]
fn ordinary_backspace_undo_restores_mixed_endings_after_saving(cx: &mut TestAppContext) {
    let source = "\u{feff}头\r\n甲\r乙🧪\n末尾\r\n";
    let joined = "\u{feff}头\r\n乙🧪\n末尾\r\n";
    let h = Harness::open(cx, source.as_bytes(), b"");
    let at = "头\n甲\n".len();
    h.update(cx, |view, window, cx| {
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selected_range(at..at, cx);
        });
    });
    h.press(cx, "backspace backspace");
    h.assert_text(cx, Side::Left, "头\n乙🧪\n末尾\n");
    let save = |cx: &mut TestAppContext| {
        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        fs::read(&h.paths[0]).unwrap()
    };
    assert_eq!(save(cx), joined.as_bytes());
    h.press(
        cx,
        if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        },
    );
    h.assert_text(cx, Side::Left, "头\n甲\n乙🧪\n末尾\n");
    assert_eq!(save(cx), source.as_bytes());
    h.press(
        cx,
        if cfg!(target_os = "macos") {
            "cmd-shift-z"
        } else {
            "ctrl-y"
        },
    );
    assert_eq!(save(cx), joined.as_bytes());
}

#[gpui_test_core::test]
fn ordinary_delete_and_clipboard_replace_keep_mixed_endings_on_replay(cx: &mut TestAppContext) {
    let source = "\u{feff}头\r\n甲\r乙🧪\n末尾\r\n";
    let h = Harness::open(cx, source.as_bytes(), b"");
    let save = |cx: &mut TestAppContext| {
        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        fs::read(&h.paths[0]).unwrap()
    };
    let at = "头\n甲".len();
    h.update(cx, |view, window, cx| {
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selected_range(at..at, cx);
        });
    });
    h.press(cx, "delete delete");
    h.assert_text(cx, Side::Left, "头\n甲🧪\n末尾\n");
    assert_eq!(save(cx), "\u{feff}头\r\n甲🧪\n末尾\r\n".as_bytes());
    h.press(cx, EDIT_KEYS[0]);
    assert_eq!(save(cx), source.as_bytes());

    h.update(cx, |view, window, cx| {
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selected_range("头\n".len().."头\n甲\n乙🧪\n".len(), cx);
        });
        cx.write_to_clipboard(ClipboardItem::new_string("替换\r\n".into()));
    });
    h.press(cx, EDIT_KEYS[2]);
    h.assert_text(cx, Side::Left, "头\n替换\n末尾\n");
    let replaced = "\u{feff}头\r\n替换\r末尾\r\n";
    assert_eq!(save(cx), replaced.as_bytes());
    h.press(cx, EDIT_KEYS[0]);
    assert_eq!(save(cx), source.as_bytes());
    h.press(cx, EDIT_KEYS[1]);
    assert_eq!(save(cx), replaced.as_bytes());
}

#[gpui_test_core::test]
fn explicit_compare_uses_the_edited_version_without_waiting_or_reopening(cx: &mut TestAppContext) {
    let left = "开头\n甲🧪\n末尾\n";
    let right = "开头\n乙🧪\n末尾\n";
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    let old = h.update(cx, |view, window, cx| {
        let revision = view.revision().unwrap();
        assert_eq!(view.change_count(), 1);
        view.pane(Side::Right).editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selected_range(0..right.len(), cx);
            editor.replace(left, window, cx);
        });
        revision
    });
    h.frame(cx);
    let caret = h.update(cx, |view, _, cx| {
        let now = cx.background_executor().now();
        assert!(view.diff.is_none());
        assert!(
            view.pending
                .ready_in(now)
                .is_some_and(|delay| !delay.is_zero())
        );
        assert_ne!(view.revision().unwrap().docs.versions, old.docs.versions);
        view.pane(Side::Right).editor.read(cx).selected_range()
    });

    // A comparison is between the current editors, even if disk changed.
    fs::write(&h.paths[1], b"external\r\n").unwrap();
    h.press(cx, "f5");
    h.frame(cx);
    h.update(cx, |view, _, cx| {
        let (stamp, result) = view.diff.as_ref().unwrap();
        assert_eq!(Some(*stamp), view.revision());
        assert_eq!(stamp.docs.ids, old.docs.ids);
        assert!(result.chunks.is_empty());
        assert!(view.has_unsaved(cx));
        assert_eq!(
            view.pane(Side::Right).editor.read(cx).selected_range(),
            caret
        );
    });
    h.assert_text(cx, Side::Right, left);
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Right, right);
    assert_eq!(fs::read(&h.paths[1]).unwrap(), b"external\r\n");
}

#[gpui_test_core::test]
fn status_uses_the_selection_head_and_utf16_columns_in_each_pane(cx: &mut TestAppContext) {
    use gpui_kit::component::input::RopeExt;
    let h = Harness::open(cx, "头😀Z\nleft".as_bytes(), "α\n右🐈\n".as_bytes());
    h.update(cx, |view, _, cx| {
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.set_selected_range(0.."头😀".len(), cx);
        });
        view.pane(Side::Right).editor.update(cx, |editor, cx| {
            editor.set_selected_range("α\n右🐈".len().."α\n右🐈".len(), cx);
        });
    });
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.pane(Side::Left).caret, (1, 4));
        assert_eq!(view.pane(Side::Right).caret, (2, 4));
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(0.."头😀".len(), true, cx);
        });
        view.swap_panes(window, cx);
    });
    h.frame(cx);
    h.update(cx, |view, _, cx| {
        assert_eq!(view.pane(Side::Left).caret, (2, 4));
        assert_eq!(view.pane(Side::Right).caret, (1, 1));
        let editor = view.pane(Side::Right).editor.read(cx);
        assert_eq!(editor.text().line_start_offset(1), "头😀Z\n".len());
    });
}

#[gpui_test_core::test]
fn long_change_keeps_its_arrow_when_the_start_is_scrolled_out(cx: &mut TestAppContext) {
    let left = format!("head\n{}tail\n", "left\n".repeat(150));
    let right = format!("head\n{}tail\n", "right\n".repeat(150));
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    h.update(cx, |view, _, cx| {
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.set_scroll_offset(point(px(0.), px(-900.)), cx);
        });
    });
    for _ in 0..4 {
        h.frame(cx);
    }
    let measured = h.update(cx, |view, window, cx| {
        let editors = Side::ALL.map(|side| view.pane(side).editor.read(cx));
        assert!(editors[0].visible_row_range().unwrap().start > 1);
        let diff = &view.diff.as_ref().unwrap().1;
        let gutter = crate::geometry::visible_bands(editors, window, &diff.chunks);
        let band = gutter.bands.iter().find(|band| band.index == 0).unwrap();
        assert!(band.arrow[0].is_some());
        let layout = gutter.layout.unwrap();
        assert!(layout.is_current(editors, window));
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.set_scroll_offset(point(px(0.), px(-980.)), cx);
        });
        layout
    });
    // GPUI applies the requested scroll offset during layout.
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        assert!(!measured.is_current(
            Side::ALL.map(|side| view.pane(side).editor.read(cx)),
            window
        ));
    });
}

#[gpui_test_core::test]
fn resized_layout_rejects_old_arrows_even_when_scroll_did_not_change(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"same\nleft\nlast\n", b"same\nright\nlast\n");
    let original = h.update(cx, |view, window, cx| {
        let editors = Side::ALL.map(|side| view.pane(side).editor.read(cx));
        let gutter =
            crate::geometry::visible_bands(editors, window, &view.diff.as_ref().unwrap().1.chunks);
        (
            gutter.layout.unwrap(),
            editors.map(|editor| editor.scroll_offset().y),
        )
    });
    h.resize(cx, 1200., 600.);
    h.update(cx, |view, window, cx| {
        let editors = Side::ALL.map(|side| view.pane(side).editor.read(cx));
        assert_eq!(editors.map(|editor| editor.scroll_offset().y), original.1);
        assert!(!original.0.is_current(editors, window));
        let fresh =
            crate::geometry::visible_bands(editors, window, &view.diff.as_ref().unwrap().1.chunks);
        assert!(fresh.layout.unwrap().is_current(editors, window));
    });
    let resized = h.update(cx, |view, window, cx| {
        let editors = Side::ALL.map(|side| view.pane(side).editor.read(cx));
        crate::geometry::visible_bands(editors, window, &view.diff.as_ref().unwrap().1.chunks)
            .layout
            .unwrap()
    });
    cx.simulate_window_scale_factor_change(h.handle, 1.5);
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(window.scale_factor(), 1.5);
        let editors = Side::ALL.map(|side| view.pane(side).editor.read(cx));
        assert!(!resized.is_current(editors, window));
    });
}

#[gpui_test_core::test]
fn text_toolbar_keeps_its_actions_on_one_row_and_the_drawer_reveals_the_change(
    cx: &mut TestAppContext,
) {
    use ccmp_config::native::NativeLanguage;
    use gpui_kit::{Focusable, Modifiers, VisualTestContext};

    let left = "same\n甲🧪\nend\n";
    let h = Harness::open(cx, left.as_bytes(), "same\n乙\nend\n".as_bytes());
    let mut visual = VisualTestContext::from_window(h.handle, cx);
    let click = |point, visual: &mut VisualTestContext, cx: &mut TestAppContext| {
        visual.simulate_click(point, Modifiers::default());
        h.frame(cx);
    };
    let editor_bounds = |cx: &mut TestAppContext| {
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.read(cx).input_bounds()
        })
    };
    for language in [NativeLanguage::English, NativeLanguage::Chinese] {
        crate::i18n::set_language(language);
        h.frame(cx);
        let editor_before = editor_bounds(cx);
        let (toolbar, toggle, last) = h.update(cx, |view, _, _| {
            (
                view.test_layout.toolbar.get(),
                view.test_layout.navigation_toggle.get(),
                view.test_layout.toolbar_end.get(),
            )
        });
        assert!(
            toolbar.size.height >= px(30.) && toolbar.size.height <= px(36.),
            "{language:?}: {toolbar:?}",
        );
        assert!(toolbar.contains(&toggle.center()));
        assert!(last.size.width >= px(24.) && toolbar.contains(&last.bottom_right()));
        assert_eq!(
            toggle.center().y,
            last.center().y,
            "controls should share a row"
        );
        click(toggle.center(), &mut visual, cx);
        let (drawer, row) = h.update(cx, |view, _, _| {
            assert!(view.navigation_open());
            (
                view.test_layout.navigation.get(),
                view.test_layout.first_change.get(),
            )
        });
        assert!(drawer.size.width > px(180.));
        assert!(drawer.origin.x <= editor_before.origin.x);
        assert_eq!(
            editor_bounds(cx),
            editor_before,
            "drawer should overlay the editor"
        );

        assert!(
            row.size.width >= drawer.size.width - px(4.) && drawer.contains(&row.center()),
            "row {row:?}, drawer {drawer:?}",
        );
        let selection = h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.read(cx).selected_range()
        });
        click(row.center(), &mut visual, cx);
        h.update(cx, |view, window, cx| {
            assert!(
                !view.navigation_open(),
                "row {row:?}, drawer {drawer:?}, selected {:?}",
                view.selected
            );
            assert_eq!(view.selected, Some(0));
            assert_eq!(view.change_for_action(cx), Some(0));
            let editor = view.pane(Side::Left).editor.read(cx);
            assert!(editor.focus_handle(cx).is_focused(window));
            assert_eq!(editor.selected_range(), selection);
            assert!(!view.has_unsaved(cx));
        });
    }

    h.resize(cx, 1280., 700.);
    let wide_before = editor_bounds(cx);
    let toggle = h.update(cx, |view, _, _| view.test_layout.navigation_toggle.get());
    click(toggle.center(), &mut visual, cx);
    let dock = h.update(cx, |view, _, _| view.test_layout.navigation.get());
    let wide_after = editor_bounds(cx);
    assert!(wide_after.origin.x > wide_before.origin.x);
    assert!(wide_after.origin.x >= dock.origin.x + dock.size.width);
    h.assert_text(cx, Side::Left, left);
}

#[gpui_test_core::test]
fn gutter_arrow_click_applies_only_the_displayed_change_and_can_undo(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, VisualTestContext};
    let left = "same\n源 😀\nanchor\nleft other\nlast\n";
    let right = "same\n目标 🐱\nanchor\nright other\nlast\n";
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    for _ in 0..3 {
        h.frame(cx);
    }
    let click = h.update(cx, |view, _, _| {
        let gutter = view.test_gutter_bounds.get();
        assert!(gutter.size.width >= px(50.));
        let band = view
            .gutter
            .bands
            .iter()
            .find(|band| band.index == 0)
            .unwrap();
        let inset = px(crate::geometry::ARROW_SIZE / 2.);
        gutter.origin
            + point(
                crate::ui::arrow_left(None, Side::Left) + inset,
                band.arrow[0].unwrap() + inset,
            )
    });
    let mut visual = VisualTestContext::from_window(h.handle, cx);
    h.update(cx, |view, window, cx| view.toggle_lock(Side::Right, window, cx));
    h.frame(cx);
    visual.simulate_click(click, Modifiers::default());
    h.frame(cx);
    h.assert_text(cx, Side::Right, right);
    h.update(cx, |view, window, cx| view.toggle_lock(Side::Right, window, cx));
    h.frame(cx);
    visual.simulate_click(click, Modifiers::default());
    h.frame(cx);
    h.assert_text(cx, Side::Left, left);
    h.assert_text(cx, Side::Right, "same\n源 😀\nanchor\nright other\nlast\n");
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Right, right);
}

#[cfg(target_os = "macos")]
const EDIT_KEYS: [&str; 3] = ["cmd-z", "cmd-shift-z", "cmd-v"];
#[cfg(not(target_os = "macos"))]
const EDIT_KEYS: [&str; 3] = ["ctrl-z", "ctrl-y", "ctrl-v"];

#[gpui_test_core::test]
fn save_all_writes_the_requested_snapshots_and_keeps_later_edits_dirty(cx: &mut TestAppContext) {
    let original = "\u{feff}标题\r\n第二行\r尾行";
    let h = Harness::open(cx, original.as_bytes(), original.as_bytes());
    for side in Side::ALL {
        h.input(cx, side, |input, window, cx| {
            input.replace_text_in_range(Some(0..0), "🧪 ", window, cx);
        });
    }
    h.update(cx, |view, window, cx| {
        assert!(view.save_all(window, cx));
        for side in Side::ALL {
            let editor = view.pane(side).editor.clone();
            let bounds = editor.read(cx).input_bounds();
            let mut input = ElementInputHandler::new(bounds, editor);
            input.replace_text_in_range(Some(0..0), "新", window, cx);
        }
    });
    h.frame(cx);
    for (side, path) in Side::ALL.into_iter().zip(&h.paths) {
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "\u{feff}🧪 标题\r\n第二行\r尾行"
        );
        h.assert_text(cx, side, "新🧪 标题\n第二行\n尾行");
        h.update(cx, |view, _, cx| assert!(view.pane(side).dirty(cx)));
    }
    h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
    h.frame(cx);
    for (side, path) in Side::ALL.into_iter().zip(&h.paths) {
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "\u{feff}新🧪 标题\r\n第二行\r尾行"
        );
        h.update(cx, |view, _, cx| assert!(!view.pane(side).dirty(cx)));
    }
}

#[cfg(windows)]
#[gpui_test_core::test]
fn save_all_retries_the_unsaved_pane_after_a_windows_reader_releases_it(cx: &mut TestAppContext) {
    use std::os::windows::fs::OpenOptionsExt;

    let h = Harness::open(cx, b"left\r\n", b"right\n");
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(3) // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE
        .open(&h.paths[0])
        .unwrap();
    for side in Side::ALL {
        h.input(cx, side, |input, window, cx| {
            input.replace_text_in_range(Some(0..0), "改", window, cx);
        });
    }
    h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
    h.frame(cx);
    assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\r\n");
    assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), "改right\n");
    h.assert_text(cx, Side::Left, "改left\n");
    h.update(cx, |view, _, cx| {
        assert!(view.pane(Side::Left).dirty(cx));
        assert!(!view.pane(Side::Right).dirty(cx));
        assert!(matches!(
            view.save_issue_at(Side::Left).map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::Io { .. }))
        ));
    });

    drop(reader);
    // Detect an unnecessary second write to the already clean right pane.
    fs::write(&h.paths[1], "external edit\n").unwrap();
    h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
    h.frame(cx);
    assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), "改left\r\n");
    assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), "external edit\n");
    h.update(cx, |view, _, cx| {
        for side in Side::ALL {
            assert!(!view.pane(side).dirty(cx));
            assert!(view.save_issue_at(side).is_none());
        }
    });
}

pub(crate) struct Harness {
    handle: AnyWindowHandle,
    workspace: Entity<Workspace>,
    pub(crate) paths: [PathBuf; 2],
    _directory: tempfile::TempDir,
}

impl Harness {
    pub(crate) fn open(cx: &mut TestAppContext, left: &[u8], right: &[u8]) -> Self {
        Self::open_named(cx, ["left.txt", "right.txt"], [left, right])
    }

    pub(crate) fn open_named(
        cx: &mut TestAppContext,
        names: [&str; 2],
        contents: [&[u8]; 2],
    ) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let paths = names.map(|name| directory.path().join(name));
        for (path, bytes) in paths.iter().zip(contents) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let harness = Self::new(cx, false, paths, directory);
        harness.update(cx, |view, window, cx| {
            // These direct workspace tests exercise stock editor geometry;
            // aligned geometry has its own suite and workbench coverage.
            let mut display = view.display;
            display.align_changes = false;
            view.apply_display(display, window, cx);
            view.request_replace(Replace::OpenPair(harness.paths.clone()), window, cx);
        });
        cx.run_until_parked();
        harness.frame(cx);
        harness.update(cx, |view, _, _| assert!(view.diff.is_some()));
        harness
    }

    pub(crate) fn open_merge(cx: &mut TestAppContext, contents: [&[u8]; 3]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let paths =
            ["local.txt", "result.txt", "remote.txt"].map(|name| directory.path().join(name));
        for (path, bytes) in paths.iter().zip(contents) {
            fs::write(path, bytes).unwrap();
        }
        let inputs = [paths[0].clone(), paths[2].clone()];
        let harness = Self::new(cx, true, inputs, directory);
        harness.update(cx, |view, window, cx| {
            let access = [true, false, true].map(|readonly| ccmp_service::InputAccess {
                readonly,
                ..Default::default()
            });
            let docs = ccmp_service::register_files(
                &view.state,
                paths.each_ref().map(|path| path.as_path()),
                ccmp_service::LoadTextOptions {
                    access: &access,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
            view.install_merge(docs, [0; 3], window, cx);
            view.focus_active(window, cx);
        });
        cx.run_until_parked();
        harness.frame(cx);
        harness.update(cx, |view, _, _| {
            assert!(view.merge.as_ref().unwrap().diff.is_some())
        });
        harness
    }

    fn new(
        cx: &mut TestAppContext,
        merge: bool,
        paths: [PathBuf; 2],
        directory: tempfile::TempDir,
    ) -> Self {
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::ui::bind_keys(cx);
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
                        Workspace::new_comparison(ccmp_service::AppState::new(), merge, window, cx)
                    })
                },
            )
        });
        cx.run_until_parked();
        let (handle, workspace) = futures_lite::future::block_on(pending_window).unwrap();
        Self {
            handle,
            workspace,
            paths,
            _directory: directory,
        }
    }

    pub(crate) fn update<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> R {
        cx.update_window(self.handle, |_, window, cx| {
            self.workspace.update(cx, |view, cx| f(view, window, cx))
        })
        .unwrap()
    }

    pub(crate) fn frame(&self, cx: &mut TestAppContext) {
        cx.update_window(self.handle, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    pub(crate) fn visual(&self, cx: &TestAppContext) -> gpui_kit::VisualTestContext {
        gpui_kit::VisualTestContext::from_window(self.handle, cx)
    }

    pub(crate) fn input(
        &self,
        cx: &mut TestAppContext,
        side: Side,
        f: impl FnOnce(&mut dyn InputHandler, &mut Window, &mut App),
    ) {
        cx.update_window(self.handle, |_, window, cx| {
            let editor = self.workspace.read(cx).pane(side).editor.clone();
            let bounds = editor.read(cx).input_bounds();
            let mut input = ElementInputHandler::new(bounds, editor);
            f(&mut input, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    pub(crate) fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.frame(cx);
        cx.simulate_keystrokes(self.handle, key);
        cx.run_until_parked();
    }

    pub(crate) fn resize(&self, cx: &mut TestAppContext, width: f32, height: f32) {
        cx.simulate_window_resize(self.handle, size(px(width), px(height)));
        cx.run_until_parked();
        self.frame(cx);
    }

    pub(crate) fn assert_text(&self, cx: &mut TestAppContext, side: Side, text: &str) {
        self.update(cx, |view, _, cx| {
            let pane = view.pane(side);
            assert!(!pane.desynced);
            assert_eq!(pane.editor.read(cx).text(), text);
            assert_eq!(
                view.state.text(pane.doc.as_ref().unwrap().doc_id).unwrap(),
                text
            );
        });
    }

    fn scroll(&self, cx: &mut TestAppContext, side: Side, delta: Point<Pixels>) {
        cx.update_window(self.handle, |_, window, cx| {
            let editor = self.workspace.read(cx).pane(side).editor.read(cx);
            let bounds = editor.input_bounds();
            assert!(bounds.size.height > px(0.));
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: bounds.center(),
                    delta: ScrollDelta::Pixels(delta),
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    }
}

#[gpui_test_core::test]
fn horizontal_scroll_follows_either_editor_without_echoing_a_clamp(cx: &mut TestAppContext) {
    let text = |columns| {
        (0..96)
            .map(|i| format!("{i:03} {}\n", "x".repeat(columns)))
            .collect::<String>()
    };
    let h = Harness::open(cx, text(400).as_bytes(), text(110).as_bytes());
    let offsets = |cx: &mut TestAppContext| {
        h.update(cx, |view, _, cx| {
            Side::ALL.map(|side| view.pane(side).editor.read(cx).scroll_offset())
        })
    };
    for _ in 0..2 {
        h.frame(cx);
    }
    h.scroll(cx, Side::Left, point(px(-900.), px(0.)));
    h.frame(cx);
    let [left, clamped] = offsets(cx);
    assert_eq!(left, point(px(-900.), px(0.)));
    assert!(clamped.x > left.x && clamped.x < px(-180.));
    // A new scroll in the recipient immediately after its layout must be
    // distinguished from the clamped reflection of the left scroll.
    h.scroll(cx, Side::Right, point(px(120.), px(0.)));
    h.frame(cx);
    let [left, right] = offsets(cx);
    assert_eq!(right.x, clamped.x + px(120.));
    assert_eq!(left, right);

    h.scroll(cx, Side::Left, point(px(-900.), px(0.)));
    for _ in 0..4 {
        h.frame(cx);
    }
    let [left, right] = offsets(cx);
    assert!(
        left.x < right.x,
        "a clamped recipient must not pull back the source"
    );

    h.update(cx, |view, _, cx| view.toggle_scroll_sync(cx));
    h.scroll(cx, Side::Right, point(px(120.), px(-120.)));
    for _ in 0..2 {
        h.frame(cx);
    }
    let [left_after, right_after] = offsets(cx);
    assert_eq!(left_after, left);
    assert!(right_after.x > right.x && right_after.y < px(0.));
    h.update(cx, |view, _, cx| view.toggle_scroll_sync(cx));
    h.scroll(cx, Side::Left, point(px(120.), px(0.)));
    for _ in 0..2 {
        h.frame(cx);
    }
    let [left_after, right_after_sync] = offsets(cx);
    assert_eq!(left_after.y, left.y);
    assert_eq!(
        right_after_sync.y, right_after.y,
        "horizontal motion must not jump to another line"
    );
}

#[gpui_test_core::test]
fn wrapped_scroll_keeps_corresponding_lines_at_the_center_across_insertions(
    cx: &mut TestAppContext,
) {
    let body = "code ".repeat(44);
    let lines: Vec<_> = (0..140)
        .map(|line| format!("common {line:03} {}\n", if line < 18 { "" } else { &body }))
        .collect();
    let inserted = (0..11)
        .map(|i| format!("insertion {i} {}\n", "added ".repeat(32)))
        .collect::<String>();
    let right = [lines[..8].concat(), inserted, lines[8..].concat()].concat();
    let h = Harness::open(cx, lines.concat().as_bytes(), right.as_bytes());
    h.update(cx, |view, window, cx| {
        view.apply_display(
            ccmp_config::native::TextPreferences {
                wrap: true,
                ..view.display
            },
            window,
            cx,
        );
    });
    for _ in 0..4 {
        h.frame(cx);
    }
    h.scroll(cx, Side::Left, point(px(0.), px(-120.)));
    for _ in 0..3 {
        h.frame(cx);
    }
    h.update(cx, |view, _, cx| {
        let [left, right] = Side::ALL.map(|side| view.pane(side).editor.read(cx));
        assert!(left.scroll_offset().y < px(0.));
        assert!(right.scroll_offset().y < left.scroll_offset().y - px(220.));
        let a = crate::geometry::line_at_anchor(left).unwrap();
        let b = crate::geometry::line_at_anchor(right).unwrap();
        assert!(a > 8. && (b - a - 11.).abs() < 0.08, "centers: {a} and {b}");
    });
}

#[gpui_test_core::test]
fn syntax_toggle_and_save_as_keep_the_original_editor_and_undo(cx: &mut TestAppContext) {
    let text = "fn main() { println!(\"中文🙂\"); }\n";
    let h = Harness::open_named(
        cx,
        ["左.RS", "right.json"],
        [text.as_bytes(), b"{\"k\":1}\n"],
    );
    let editor_id = h.update(cx, |view, _, _| {
        assert_eq!(view.pane(Side::Left).syntax_name.as_deref(), Some("左.RS"));
        assert_eq!(
            view.pane(Side::Right).syntax_name.as_deref(),
            Some("right.json")
        );
        view.pane(Side::Left).editor.entity_id()
    });
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "// draft\n", window, cx);
    });
    h.update(cx, |view, window, cx| {
        view.apply_display(
            ccmp_config::native::TextPreferences {
                syntax_highlight: false,
                ..view.display
            },
            window,
            cx,
        );
        assert!(view.panes.iter().all(|pane| pane.syntax_name.is_none()));
        assert!(view.has_unsaved(cx));
    });
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        view.apply_display(
            ccmp_config::native::TextPreferences {
                syntax_highlight: true,
                ..view.display
            },
            window,
            cx,
        );
        assert_eq!(view.pane(Side::Left).editor.entity_id(), editor_id);
    });
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, text);

    let new_path = h.paths[0].with_extension("py");
    h.update(cx, |view, window, cx| {
        view.write(Side::Left, Some(new_path.clone()), false, window, cx);
    });
    cx.run_until_parked();
    h.frame(cx);
    assert_eq!(fs::read_to_string(new_path).unwrap(), text);
    h.update(cx, |view, _, _| {
        let left = view.pane(Side::Left);
        assert_eq!(left.syntax_name.as_deref(), Some("左.py"));
        assert_eq!(left.editor.entity_id(), editor_id);
    });
}

#[gpui_test_core::test]
fn saving_a_locked_document_as_a_copy_restores_platform_input(cx: &mut TestAppContext) {
    let source = "左🧪\r\n原文\r\n";
    let original = "左🧪\n原文\n";
    for aligned in [false, true] {
        let h = Harness::open(cx, source.as_bytes(), b"other\n");
        let destination = h.paths[0].with_file_name("可编辑副本.txt");
        let editor_id = h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.align_changes = aligned;
            view.apply_display(display, window, cx);
            view.toggle_lock(Side::Left, window, cx);
            let pane = view.pane(Side::Left);
            assert!(pane.readonly());
            pane.editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(0..0, cx);
            });
            pane.editor.entity_id()
        });
        h.frame(cx);
        h.visual(cx).simulate_input("blocked");
        h.assert_text(cx, Side::Left, original);
        h.update(cx, |view, window, cx| {
            view.write(Side::Left, Some(destination.clone()), false, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(fs::read(&destination).unwrap(), source.as_bytes());
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Left);
            assert!(!pane.readonly());
            assert_eq!(pane.editor.entity_id(), editor_id);
            assert_eq!(PathBuf::from(&pane.doc.as_ref().unwrap().path), destination);
            assert!(pane.editor.read(cx).is_editable());
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.projected_rows(cx).is_some(), aligned);
        });
        h.visual(cx).simulate_input("新🧪");
        h.assert_text(cx, Side::Left, &format!("新🧪{original}"));
        h.press(cx, EDIT_KEYS[0]);
        h.assert_text(cx, Side::Left, original);
        h.press(cx, EDIT_KEYS[1]);
        h.assert_text(cx, Side::Left, &format!("新🧪{original}"));
        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        assert_eq!(
            fs::read(&destination).unwrap(),
            format!("新🧪{source}").as_bytes()
        );
        assert_eq!(fs::read(&h.paths[0]).unwrap(), source.as_bytes());
        h.update(cx, |_, window, _| window.remove_window());
    }
}

#[gpui_test_core::test]
fn open_format_menu_cannot_convert_a_newer_document_revision(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"left\n", b"right\n");
    let menu = h.update(cx, |view, _, _| {
        view.test_pane_menus[Side::Right.index()][1].get().center()
    });
    let mut visual = gpui_kit::VisualTestContext::from_window(h.handle, cx);
    visual.simulate_click(menu, gpui_kit::Modifiers::default());
    h.update(cx, |view, window, cx| {
        view.pane(Side::Right).editor.update(cx, |editor, cx| {
            editor.set_selected_range(0..0, cx);
            editor.replace("新", window, cx);
        });
    });
    h.press(cx, "down enter");
    h.update(cx, |view, window, cx| {
        assert_eq!(view.pane(Side::Right).doc.as_ref().unwrap().eol, "lf");
        assert!(view.save_all(window, cx));
    });
    h.frame(cx);
    assert_eq!(fs::read(&h.paths[1]).unwrap(), "新right\n".as_bytes());
}

#[gpui_test_core::test]
fn pane_file_commands_use_their_own_document_and_ignore_stale_menu_items(cx: &mut TestAppContext) {
    use crate::ui::PaneCommand;
    use ccmp_service::Eol;
    let h = Harness::open(cx, b"left\n", b"right\n");
    let target = h.update(cx, |view, _, _| {
        let bounds = view.test_pane_menus[Side::Right.index()][1].get();
        assert!(bounds.size.width > px(0.));
        bounds.center()
    });
    let mut visual = gpui_kit::VisualTestContext::from_window(h.handle, cx);
    visual.simulate_click(target, gpui_kit::Modifiers::default());
    h.press(cx, "down enter"); // The current LF is disabled; CRLF is the first available choice.
    let (id, save) = h.update(cx, |view, _, cx| {
        let id = view.pane(Side::Right).doc.as_ref().unwrap().doc_id;
        assert!(!view.pane(Side::Left).dirty(cx));
        assert!(view.pane(Side::Right).dirty(cx));
        let header = view.test_layout.pane_header[Side::Right.index()].get();
        let save = view.test_layout.pane_save[Side::Right.index()].get();
        assert!(save.size.width >= px(24.) && header.contains(&save.center()));
        (id, save.center())
    });
    visual.simulate_click(save, gpui_kit::Modifiers::default());
    h.frame(cx);
    assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
    assert_eq!(fs::read(&h.paths[1]).unwrap(), b"right\r\n");
    fs::write(&h.paths[1], b"external\r\n").unwrap();
    let reload = h.update(cx, |view, _, _| {
        let header = view.test_layout.pane_header[Side::Right.index()].get();
        let reload = view.test_layout.pane_reload[Side::Right.index()].get();
        assert!(reload.size.width >= px(24.) && header.contains(&reload.center()));
        reload.center()
    });
    visual.simulate_click(reload, gpui_kit::Modifiers::default());
    h.frame(cx);
    h.assert_text(cx, Side::Right, "external\n");
    let replacement = h.paths[1].with_file_name("replacement.txt");
    fs::write(&replacement, b"new\n").unwrap();
    h.update(cx, |view, window, cx| {
        view.open_input(Side::Right, replacement.clone(), window, cx)
    });
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        assert_ne!(view.pane(Side::Right).doc.as_ref().unwrap().doc_id, id);
        view.run_pane_command(
            Side::Right,
            id,
            PaneCommand::LineEnding(Eol::Cr),
            window,
            cx,
        );
        view.run_pane_command(Side::Right, id, PaneCommand::Decode(1), window, cx);
        assert!(view.busy.is_none());
        assert_eq!(view.pane(Side::Right).doc.as_ref().unwrap().eol, "lf");
        assert!(!view.pane(Side::Right).dirty(cx));
    });

    h.input(cx, Side::Right, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "草稿🧪 ", window, cx);
    });
    h.resize(cx, 540., 600.);
    let swap = h.update(cx, |view, _, _| {
        let [left, right] = Side::ALL.map(|side| view.test_layout.pane_header[side.index()].get());
        let swap = view.test_layout.swap.get();
        assert!(swap.size.width >= px(24.));
        assert!(left.right() <= swap.left() && swap.right() <= right.left());
        swap.center()
    });
    visual.simulate_click(swap, gpui_kit::Modifiers::default());
    h.frame(cx);
    h.assert_text(cx, Side::Left, "草稿🧪 new\n");
    h.assert_text(cx, Side::Right, "left\n");
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, "new\n");
    assert_eq!(fs::read_to_string(replacement).unwrap(), "new\n");
}

#[gpui_test_core::test]
fn desynced_editor_can_recover_to_a_safe_utf8_copy_and_continue_editing(cx: &mut TestAppContext) {
    let original = b"head\r\nbody\r\ntail\n";
    let h = Harness::open(cx, original, b"other\n");
    let id = h.update(cx, |view, _, _| {
        let id = view.pane(Side::Left).doc.as_ref().unwrap().doc_id;
        // Force a real version mismatch without touching the file.
        view.state
            .with_doc(id, |doc| doc.replace_text("head\nbody\ntail\n"))
            .unwrap();
        id
    });
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(5..5), "草稿🙂 ", window, cx);
    });
    let text = "head\n草稿🙂 body\ntail\n";
    let editor = h.update(cx, |view, _, cx| {
        let pane = view.pane(Side::Left);
        assert!(pane.desynced);
        assert_eq!(pane.editor.read(cx).text(), text);
        assert!(matches!(
            view.save_issue_at(Side::Left).map(|issue| &issue.problem),
            Some(SaveProblem::Recovery(_))
        ));
        pane.editor.entity_id()
    });
    for path in &h.paths {
        h.update(cx, |view, window, cx| {
            view.write(Side::Left, Some(path.clone()), true, window, cx)
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert!(view.pane(Side::Left).desynced);
            assert_eq!(view.pane(Side::Left).editor.read(cx).text(), text);
            assert_eq!(view.state.text(id).unwrap(), "head\nbody\ntail\n");
        });
    }
    let destination = h.paths[0].with_file_name("recovered.txt");
    h.update(cx, |view, window, cx| {
        view.write(Side::Left, Some(destination.clone()), true, window, cx)
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, text);
    h.update(cx, |view, _, cx| {
        let pane = view.pane(Side::Left);
        assert_eq!(pane.editor.entity_id(), editor);
        assert!(!pane.dirty(cx));
        assert_eq!(
            pane.doc.as_ref().unwrap().path,
            destination.to_string_lossy()
        );
        assert!(view.diff.is_some());
    });
    assert_eq!(
        fs::read(&destination).unwrap(),
        "head\r\n草稿🙂 body\r\ntail\n".as_bytes()
    );
    assert_eq!(fs::read(&h.paths[0]).unwrap(), original);
    assert_eq!(fs::read(&h.paths[1]).unwrap(), b"other\n");
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "next ", window, cx)
    });
    h.assert_text(cx, Side::Left, "next head\n草稿🙂 body\ntail\n");
    h.update(cx, |view, _, cx| assert!(view.pane(Side::Left).dirty(cx)));
}

#[gpui_test_core::test]
fn large_pane_disables_syntax_and_editing_back_below_threshold_restores_it(
    cx: &mut TestAppContext,
) {
    let text = format!("{}let value = 1;", "\n".repeat(99_999));
    let h = Harness::open_named(
        cx,
        ["left.rs", "right.rs"],
        [text.as_bytes(), b"let value = 2;"],
    );
    h.update(cx, |view, _, cx| {
        assert_eq!(
            view.pane(Side::Left).doc.as_ref().unwrap().line_count,
            100_000
        );
        assert!(view.pane(Side::Left).syntax_name.is_none());
        assert!(!view.pane(Side::Left).line_marks.get_ranges(cx).is_empty());
        assert!(view.pane(Side::Left).inline.get_ranges(cx).is_empty());
        assert!(!view.has_unsaved(cx));
        assert_eq!(
            view.pane(Side::Right).syntax_name.as_deref(),
            Some("right.rs")
        );
    });
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..99_999), "", window, cx);
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "let value = 1;");
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.pane(Side::Left).syntax_name.as_deref(),
            Some("left.rs")
        );
    });
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, &text);
    h.update(cx, |view, _, _| {
        assert!(view.pane(Side::Left).syntax_name.is_none())
    });
}

#[gpui_test_core::test]
fn overview_jumps_without_editing_and_inline_marks_clear_before_recompute(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, PlatformInput};
    let left = format!("let 甲 = 😀 + old;\n{}", "unchanged\n".repeat(140));
    let right = format!("let 乙 = 🐱 + new;\n{}", "unchanged\n".repeat(140));
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    h.frame(cx);
    let click = h.update(cx, |view, _, cx| {
        let pane = view.pane(Side::Left);
        assert_eq!(
            pane.line_marks.get_ranges(cx),
            [0..left.find('\n').unwrap() + 1]
        );
        let inline = pane.inline.get_ranges(cx);
        for side in Side::ALL {
            let pane = view.pane(side);
            assert_eq!(pane.inline_ink.get_ranges(cx), pane.inline.get_ranges(cx));
            assert_eq!(pane.inline_ink.get_ranges(cx).len(), 3);
        }
        assert_eq!(
            inline
                .iter()
                .map(|span| &left[span.clone()])
                .collect::<Vec<_>>(),
            ["甲", "😀", "old"]
        );
        let bounds = pane.overview_bounds.get();
        assert!(bounds.size.height > px(100.));
        bounds.center()
    });
    for enabled in [false, true] {
        h.update(cx, |view, window, cx| {
            view.apply_display(ccmp_config::native::TextPreferences {
                inline_changes: enabled,
                ..view.display
            }, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            for side in Side::ALL {
                let pane = view.pane(side);
                let words = pane.inline.get_ranges(cx);
                assert_eq!(words.len(), if enabled { 3 } else { 0 });
                assert_eq!(pane.inline_ink.get_ranges(cx), words);
            }
        });
    }
    cx.update_window(h.handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: click,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    })
    .unwrap();
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        let pane = view.pane(Side::Left);
        let editor = pane.editor.read(cx);
        use gpui_kit::component::input::RopeExt;
        assert_eq!(
            editor
                .text()
                .offset_to_point(editor.selected_range().start)
                .row,
            71
        );
        assert!(!view.has_unsaved(cx));
        pane.editor
            .update(cx, |editor, cx| editor.replace("edit", window, cx));
    });
    h.update(cx, |view, _, cx| {
        assert!(view.diff.is_none() && view.overview.is_none());
        assert!(view.pane(Side::Left).inline.get_ranges(cx).is_empty());
        assert!(view.pane(Side::Left).line_marks.get_ranges(cx).is_empty());
        assert!(view.has_unsaved(cx));
    });
}

#[gpui_test_core::test]
fn reload_confirmation_cannot_discard_edits_made_after_it_opened(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"left\n", b"right\n");
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "草稿🧪 ", window, cx);
    });
    fs::write(&h.paths[0], b"external\r\n").unwrap();
    let mut visual = h.visual(cx);
    let reload = |cx: &mut TestAppContext| {
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let bounds = view.test_layout.pane_reload[Side::Left.index()].get();
            assert!(bounds.size.width > px(0.));
            bounds.center()
        })
    };
    let confirm = |cx: &mut TestAppContext| {
        h.frame(cx);
        h.update(cx, |view, _, _| {
            assert!(matches!(view.notice, Some(Notice::Discard(_))));
            let bounds = view.test_layout.discard_confirm.get();
            assert!(bounds.size.width > px(0.));
            bounds.center()
        })
    };
    visual.simulate_click(reload(cx), gpui_kit::Modifiers::default());
    let first = h.update(cx, |view, _, _| match &view.notice {
        Some(Notice::Discard(request)) => request.clone(),
        _ => panic!("expected a confirmation for the dirty pane"),
    });
    h.press(cx, "escape");
    visual.simulate_click(reload(cx), gpui_kit::Modifiers::default());
    h.update(cx, |view, window, cx| {
        view.confirm_replace(&first, window, cx);
        assert!(view.busy.is_none());
        assert!(
            matches!(&view.notice, Some(Notice::Discard(current)) if !Arc::ptr_eq(current, &first))
        );
    });
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "新 ", window, cx);
    });
    visual.simulate_click(confirm(cx), gpui_kit::Modifiers::default());
    h.frame(cx);
    h.assert_text(cx, Side::Left, "新 草稿🧪 left\n");
    h.update(cx, |view, _, cx| {
        assert!(matches!(view.notice, Some(Notice::Error(_))));
        assert!(view.busy.is_none());
        assert!(view.pane(Side::Left).dirty(cx));
    });

    visual.simulate_click(reload(cx), gpui_kit::Modifiers::default());
    h.input(cx, Side::Right, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "右 ", window, cx);
    });
    visual.simulate_click(confirm(cx), gpui_kit::Modifiers::default());
    h.frame(cx);
    h.assert_text(cx, Side::Left, "external\n");
    h.assert_text(cx, Side::Right, "右 right\n");
    assert_eq!(fs::read(&h.paths[0]).unwrap(), b"external\r\n");
    assert_eq!(fs::read(&h.paths[1]).unwrap(), b"right\n");
}

#[gpui_test_core::test]
fn reload_confirmation_checks_preedit_and_queued_editor_events(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"left\n", b"right\n");
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_and_mark_text_in_range(Some(0..0), "中", Some(1..1), window, cx);
        assert_eq!(input.marked_text_range(window, cx), Some(0..1));
    });
    h.update(cx, |view, window, cx| {
        view.request_replace(Replace::Reload(Side::Left, None), window, cx);
        assert!(matches!(view.notice, Some(Notice::Error(_))));
        assert!(view.busy.is_none());
        assert_eq!(view.pane(Side::Left).editor.read(cx).text(), "中left\n");
    });
    h.input(cx, Side::Left, |input, window, cx| {
        input.unmark_text(window, cx)
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "中left\n");

    h.update(cx, |view, window, cx| {
        view.request_replace(Replace::Reload(Side::Left, None), window, cx);
        let Some(Notice::Discard(request)) = view.notice.clone() else {
            panic!("expected a confirmation for the dirty pane");
        };
        let left = view.pane(Side::Left);
        let doc = left.doc.as_ref().unwrap();
        left.editor.update(cx, |editor, cx| {
            editor.set_selected_range(0..0, cx);
            editor.replace("🧪", window, cx);
        });
        // This transaction has updated the editor, but its event has yet to
        // reach the document service.
        assert_eq!(view.state.text(doc.doc_id).unwrap(), "中left\n");
        view.confirm_replace(&request, window, cx);
        assert!(matches!(view.notice, Some(Notice::Error(_))));
        assert!(view.busy.is_none());
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "🧪中left\n");
    assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
}

#[gpui_test_core::test]
fn reload_confirmation_can_explicitly_recover_a_desynced_pane(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"left\n", b"right\n");
    h.update(cx, |view, _, _| {
        let id = view.pane(Side::Left).doc.as_ref().unwrap().doc_id;
        view.state
            .with_doc(id, |doc| doc.replace_text("newer backend text\n"))
            .unwrap();
    });
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "草稿 ", window, cx);
    });
    fs::write(&h.paths[0], b"current disk\n").unwrap();
    h.update(cx, |view, window, cx| {
        let pane = view.pane(Side::Left);
        assert!(pane.desynced);
        assert_eq!(pane.editor.read(cx).text(), "草稿 left\n");
        view.request_replace(Replace::Reload(Side::Left, None), window, cx);
        let Some(Notice::Discard(request)) = view.notice.clone() else {
            panic!("desynced panes still need an explicit discard confirmation");
        };
        view.confirm_replace(&request, window, cx);
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "current disk\n");
    h.update(cx, |view, _, cx| assert!(!view.pane(Side::Left).dirty(cx)));
}

#[gpui_test_core::test]
fn reload_undo_and_redo_preserve_the_loaded_mixed_line_endings(cx: &mut TestAppContext) {
    let original = "保留🧪\n旧文\n尾";
    let draft = format!("草稿🧪\n{original}");
    let on_disk = "\u{feff}保留🧪\r\n磁盘一\r磁盘二\n磁盘三\r\n尾";
    let loaded = "保留🧪\n磁盘一\n磁盘二\n磁盘三\n尾";
    let h = Harness::open(cx, original.as_bytes(), b"right\n");
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "草稿🧪\n", window, cx);
    });
    fs::write(&h.paths[0], on_disk.as_bytes()).unwrap();
    let draft_tail = draft.len() - '尾'.len_utf8()..draft.len();
    let previous = h.update(cx, |view, window, cx| {
        let meta = view.pane(Side::Left).doc.as_ref().unwrap();
        let previous = (meta.doc_id, meta.version);
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(draft_tail.clone(), true, cx);
        });
        view.request_replace(Replace::Reload(Side::Left, None), window, cx);
        let Some(Notice::Discard(request)) = view.notice.clone() else {
            panic!("expected a reload confirmation");
        };
        view.confirm_replace(&request, window, cx);
        previous
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, loaded);
    h.update(cx, |view, _, cx| {
        let pane = view.pane(Side::Left);
        let meta = pane.doc.as_ref().unwrap();
        assert_eq!((meta.doc_id, meta.version), (previous.0, previous.1 + 1));
        assert!(meta.mixed_eol && !meta.dirty);
        assert!(pane.reloaded_from.is_none());
        let editor = pane.editor.read(cx);
        assert_eq!(
            editor.selected_range(),
            loaded.len() - '尾'.len_utf8()..loaded.len()
        );
        assert!(editor.is_selection_reversed());
    });

    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, &draft);
    h.update(cx, |view, _, cx| {
        let editor = view.pane(Side::Left).editor.read(cx);
        assert_eq!(editor.selected_range(), draft_tail);
        assert!(editor.is_selection_reversed());
    });
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, original);
    for expected in [draft.as_str(), loaded] {
        h.press(cx, EDIT_KEYS[1]);
        h.assert_text(cx, Side::Left, expected);
    }
    h.update(cx, |view, _, cx| {
        let editor = view.pane(Side::Left).editor.read(cx);
        assert_eq!(
            editor.selected_range(),
            loaded.len() - '尾'.len_utf8()..loaded.len()
        );
        assert!(editor.is_selection_reversed());
    });
    assert_eq!(fs::read(&h.paths[0]).unwrap(), on_disk.as_bytes());
    h.update(cx, |view, window, cx| {
        view.save(Side::Left, false, false, window, cx)
    });
    h.frame(cx);
    assert_eq!(fs::read(&h.paths[0]).unwrap(), on_disk.as_bytes());
    h.update(cx, |view, _, cx| assert!(!view.pane(Side::Left).dirty(cx)));
}

#[gpui_test_core::test]
fn the_strict_gb2312_pane_can_recover_a_gbk_only_edit_to_utf8(cx: &mut TestAppContext) {
    let original = b"\xa1\xa4\xd6\xd0\r\n\xce\xc4\rend\n";
    let h = Harness::open(cx, original, b"right\n");
    let strict = crate::DECODERS
        .iter()
        .position(|&label| label == "EUC-CN")
        .unwrap();
    h.update(cx, |view, window, cx| {
        view.choose_decoder(Side::Left, strict, window, cx);
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "・中\n文\nend\n");
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(2..2), "丂", window, cx);
    });
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        view.save(Side::Left, false, false, window, cx);
    });
    h.frame(cx);
    assert_eq!(fs::read(&h.paths[0]).unwrap(), original);
    h.assert_text(cx, Side::Left, "・中丂\n文\nend\n");
    h.update(cx, |view, window, cx| {
        assert!(view.pane(Side::Left).dirty(cx));
        assert!(matches!(
            view.save_issue_at(Side::Left).map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::EncodingLoss { encoding })) if encoding == "EUC-CN"
        ));
        view.save(Side::Left, true, true, window, cx);
    });
    let copy = h.paths[0].with_file_name("utf8-copy.txt");
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    h.frame(cx);
    assert_eq!(fs::read(copy).unwrap(), "・中丂\r\n文\rend\n".as_bytes());
    assert_eq!(fs::read(&h.paths[0]).unwrap(), original);
    h.update(cx, |view, _, cx| assert!(!view.pane(Side::Left).dirty(cx)));
}

#[gpui_test_core::test]
fn same_text_reload_keeps_the_previous_undo_and_loads_the_new_format(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"base\n", b"right\n");
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "甲", window, cx);
    });
    let on_disk = "\u{feff}甲base\r\n";
    fs::write(&h.paths[0], on_disk.as_bytes()).unwrap();
    h.update(cx, |view, window, cx| {
        view.request_replace(Replace::Reload(Side::Left, None), window, cx);
        let Some(Notice::Discard(request)) = view.notice.clone() else {
            panic!("expected a reload confirmation");
        };
        view.confirm_replace(&request, window, cx);
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "甲base\n");
    h.update(cx, |view, _, cx| assert!(!view.pane(Side::Left).dirty(cx)));

    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, "base\n");
    h.press(cx, EDIT_KEYS[1]);
    h.assert_text(cx, Side::Left, "甲base\n");
    h.update(cx, |view, window, cx| {
        view.save(Side::Left, false, false, window, cx)
    });
    h.frame(cx);
    assert_eq!(fs::read(&h.paths[0]).unwrap(), on_disk.as_bytes());
}

#[gpui_test_core::test]
fn format_only_reload_keeps_selection_and_scroll_in_each_pane(cx: &mut TestAppContext) {
    let text = (0..160)
        .map(|line| format!("第{line:03}行 中文🧪\n"))
        .collect::<String>();
    let right = format!("仅右栏有此行\n{text}");
    let on_disk = format!("\u{feff}{}", text.replace('\n', "\r\n"));
    let selected = "第040行 中文🧪";
    let start = text.find(selected).unwrap();
    let range = start..start + selected.len();
    for aligned in [false, true] {
        let h = Harness::open(cx, text.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.align_changes = aligned;
            view.apply_display(display, window, cx);
            view.toggle_scroll_sync(cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(range.clone(), true, cx);
            });
        });
        for _ in 0..4 {
            h.frame(cx);
        }
        h.scroll(cx, Side::Left, point(px(0.), px(-754.)));
        h.frame(cx);
        h.scroll(cx, Side::Right, point(px(0.), px(-1118.)));
        for _ in 0..4 {
            h.frame(cx);
        }
        let positions = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                assert_eq!(view.projected_rows(cx).is_some(), aligned);
                Side::ALL.map(|side| {
                    let y = view.pane(side).editor.read(cx).scroll_offset().y;
                    let projected = view.alignment.measured_viewport(side).map(|view| view.top);
                    (y, projected)
                })
            })
        };
        let before = positions(cx);
        assert_ne!(before[0], before[1]);
        assert!(
            before
                .iter()
                .all(|(y, top)| *y < px(0.) || top.is_some_and(|top| top > 0.))
        );
        fs::write(&h.paths[0], on_disk.as_bytes()).unwrap();
        h.update(cx, |view, window, cx| {
            view.request_replace(Replace::Reload(Side::Left, None), window, cx);
        });
        for _ in 0..5 {
            h.frame(cx);
        }
        h.assert_text(cx, Side::Left, &text);
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Left);
            let editor = pane.editor.read(cx);
            assert_eq!(editor.selected_range(), range);
            assert!(editor.is_selection_reversed());
            assert_eq!(pane.doc.as_ref().unwrap().eol, "crlf");
            assert!(!pane.dirty(cx));
        });
        assert_eq!(positions(cx), before);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), on_disk.as_bytes());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }
}

#[gpui_test_core::test]
fn retained_preedit_becomes_dirty_and_the_next_editor_event_keeps_working(cx: &mut TestAppContext) {
    let original = "anchor\nA🧪Z\nend\n";
    let h = Harness::open(cx, original.as_bytes(), b"anchor\nother\nend\n");
    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_and_mark_text_in_range(Some(8..10), "中文", Some(2..2), window, cx);
        assert_eq!(input.marked_text_range(window, cx), Some(8..10));
    });
    h.frame(cx);
    h.update(cx, |view, _, cx| {
        let left = view.pane(Side::Left);
        assert_eq!(left.editor.read(cx).text(), "anchor\nA中文Z\nend\n");
        let doc = left.doc.as_ref().unwrap();
        assert_eq!(view.state.text(doc.doc_id).unwrap(), original);
        assert!(!doc.dirty);
    });

    h.input(cx, Side::Left, |input, window, cx| {
        input.unmark_text(window, cx);
        assert_eq!(input.marked_text_range(window, cx), None);
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "anchor\nA中文Z\nend\n");
    h.update(cx, |view, window, cx| {
        assert!(view.pane(Side::Left).doc.as_ref().unwrap().dirty);
        view.save(Side::Left, false, false, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(&h.paths[0]).unwrap(),
        "anchor\nA中文Z\nend\n"
    );

    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(None, "!", window, cx);
    });
    h.assert_text(cx, Side::Left, "anchor\nA中文!Z\nend\n");
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, "anchor\nA中文Z\nend\n");
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, original);
}

#[gpui_test_core::test]
fn unequal_eof_replacement_keeps_both_numbered_rows_and_copy_targets(cx: &mut TestAppContext) {
    for (source, index, expected) in [
        (Side::Left, 0, "IME-LEFT\n"),
        (Side::Right, 0, "IME-RIGHT\n你好"),
        (Side::Left, 1, "IME-RIGHT\n你好"),
        (Side::Right, 1, "IME-LEFT\n"),
    ] {
        let h = Harness::open(cx, "IME-LEFT\r\n你好".as_bytes(), b"IME-RIGHT\r\n");
        h.update(cx, |view, window, cx| {
            let (stamp, diff) = view.diff.as_ref().unwrap();
            assert_eq!(diff.chunks.len(), 2);
            for (i, chunk) in diff.chunks.iter().enumerate() {
                for side in Side::ALL {
                    assert_eq!(chunk.lines(side.pair_side()), i as u32..i as u32 + 1);
                }
            }
            view.copy(*stamp, index, source, window, cx);
        });
        h.assert_text(cx, source.other(), expected);
    }
}

#[gpui_test_core::test]
fn block_copy_replays_the_original_target_selection_in_both_directions(cx: &mut TestAppContext) {
    use gpui_kit::Focusable;
    for (source, tail) in [
        (Side::Left, String::new()),
        (Side::Right, "末尾🧪\n".repeat(32_000)),
    ] {
        let left = format!("标题🧪\n新值\n末行\n{tail}");
        let right = format!("标题🧪\n待替换\n末行\n{tail}");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        let target = source.other();
        let original = if target == Side::Right { &right } else { &left };
        let copied = if source == Side::Left { &left } else { &right };
        let selected =
            original.find("末行").unwrap()..original.find("末行").unwrap() + "末行".len();
        let mapped = copied.find("末行").unwrap()..copied.find("末行").unwrap() + "末行".len();
        h.update(cx, |view, window, cx| {
            view.pane(target).editor.update(cx, |e, cx| {
                e.set_selected_range_with_direction(selected.clone(), true, cx)
            });
            let stamp = view.diff.as_ref().unwrap().0;
            view.copy(stamp, 0, source, window, cx);
        });
        let check = |cx: &mut TestAppContext, range, reversed| {
            h.update(cx, |view, window, cx| {
                let editor = view.pane(target).editor.read(cx);
                assert!(editor.focus_handle(cx).is_focused(window));
                assert_eq!(editor.selected_range(), range);
                assert_eq!(editor.is_selection_reversed(), reversed);
            })
        };
        h.assert_text(cx, target, copied);
        check(cx, mapped.start..mapped.start, false);
        h.press(cx, EDIT_KEYS[0]);
        h.assert_text(cx, target, original);
        check(cx, selected, true);
        h.press(cx, EDIT_KEYS[1]);
        h.frame(cx);
        h.assert_text(cx, target, copied);
        check(cx, mapped, true);
    }
}

#[gpui_test_core::test]
fn block_copy_rejects_locked_and_stale_targets_and_undoes_atomically(cx: &mut TestAppContext) {
    let left = "anchor\n左🧪\nend";
    let right = "anchor\n右\nend";
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    let initial = h.update(cx, |view, _, _| {
        let (revision, diff) = view.diff.as_ref().unwrap();
        assert_eq!(diff.chunks.len(), 1);
        *revision
    });
    h.update(cx, |view, window, cx| {
        view.busy = Some(crate::Busy::Saving);
        view.copy(initial, 0, Side::Left, window, cx);
        assert!(!view.has_unsaved(cx));
        view.busy = None;
        view.set_visible(false, cx);
        view.copy(initial, 0, Side::Left, window, cx);
        assert!(!view.has_unsaved(cx));
        view.set_visible(true, cx);
        view.toggle_lock(Side::Right, window, cx);
        view.copy(initial, 0, Side::Left, window, cx);
        assert!(matches!(view.notice, Some(Notice::Error(_))));
    });
    h.assert_text(cx, Side::Right, right);
    h.update(cx, |view, window, cx| {
        view.toggle_lock(Side::Right, window, cx);
        view.copy(initial, 0, Side::Left, window, cx);
    });
    h.assert_text(cx, Side::Right, left);
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Right, right);
    h.press(cx, EDIT_KEYS[1]);
    h.assert_text(cx, Side::Right, left);
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Right, right);

    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(79));
    cx.run_until_parked();
    h.update(cx, |view, _, _| assert!(view.diff.is_none()));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    h.update(cx, |view, window, cx| {
        let current = view.diff.as_ref().unwrap().0;
        assert_eq!(Some(current), view.revision());
        assert_ne!(initial, current);
        view.copy(initial, 0, Side::Left, window, cx);
    });
    h.assert_text(cx, Side::Right, right);
}

#[gpui_test_core::test]
fn block_copy_at_eof_undoes_separately_from_adjacent_typing(cx: &mut TestAppContext) {
    let left = "标题🧪\n甲";
    let right = "标题🧪\n";
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    h.update(cx, |view, _, cx| {
        view.pane(Side::Right).editor.update(cx, |editor, cx| {
            editor.set_selected_range(right.len()..right.len(), cx);
        });
    });
    h.input(cx, Side::Right, |input, window, cx| {
        input.replace_text_in_range(None, "乙", window, cx);
    });
    h.assert_text(cx, Side::Right, "标题🧪\n乙");
    cx.executor().advance_clock(Duration::from_millis(80));
    cx.run_until_parked();
    h.update(cx, |view, window, cx| {
        let (stamp, diff) = view.diff.as_ref().unwrap();
        assert_eq!(diff.chunks.len(), 1);
        let stamp = *stamp;
        view.copy(stamp, 0, Side::Left, window, cx);
    });
    h.assert_text(cx, Side::Right, left);
    h.input(cx, Side::Right, |input, window, cx| {
        input.replace_text_in_range(None, "丙", window, cx);
    });
    let typed = "标题🧪\n甲丙";
    h.assert_text(cx, Side::Right, typed);
    for expected in [left, "标题🧪\n乙", right] {
        h.press(cx, EDIT_KEYS[0]);
        h.assert_text(cx, Side::Right, expected);
    }
    for expected in ["标题🧪\n乙", left, typed] {
        h.press(cx, EDIT_KEYS[1]);
        h.assert_text(cx, Side::Right, expected);
    }
}

#[gpui_test_core::test]
fn large_block_edits_keep_pending_drafts_and_native_undo(cx: &mut TestAppContext) {
    use gpui_kit::EntityInputHandler;

    let left = format!("anchor\n{}end", "新文本 🧪\n".repeat(12_000));
    let right = format!("anchor\n{}end", "旧行\n".repeat(12_000));
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    let draft = format!("anchor\n草稿{}", &left["anchor\n".len()..]);
    h.update(cx, |view, window, cx| {
        let stamp = view.diff.as_ref().unwrap().0;
        view.copy(stamp, 0, Side::Left, window, cx);
        assert!(view.change_job.is_some());
        assert_eq!(
            view.pane(Side::Right).editor.read(cx).text(),
            right.as_str()
        );
        view.pane(Side::Left).editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(7..7), "草稿", window, cx);
        });
    });
    cx.run_until_parked();
    h.assert_text(cx, Side::Left, &draft);
    h.assert_text(cx, Side::Right, &right);
    cx.executor().advance_clock(Duration::from_millis(80));
    cx.run_until_parked();

    h.update(cx, |view, window, cx| {
        let stamp = view.diff.as_ref().unwrap().0;
        view.copy(stamp, 0, Side::Left, window, cx);
        view.toggle_lock(Side::Right, window, cx);
    });
    cx.run_until_parked();
    h.assert_text(cx, Side::Right, &right);
    h.update(cx, |view, window, cx| {
        let stamp = view.diff.as_ref().unwrap().0;
        view.toggle_lock(Side::Right, window, cx);
        view.copy(stamp, 0, Side::Left, window, cx);
        view.set_visible(false, cx);
        view.set_visible(true, cx);
        assert!(view.busy.is_none());
    });
    cx.run_until_parked();
    h.assert_text(cx, Side::Right, &right);

    h.update(cx, |view, window, cx| {
        let stamp = view.diff.as_ref().unwrap().0;
        view.copy(stamp, 0, Side::Left, window, cx);
    });
    cx.run_until_parked();
    h.assert_text(cx, Side::Right, &draft);
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Right, &right);
    h.press(cx, EDIT_KEYS[1]);
    h.assert_text(cx, Side::Right, &draft);
    h.press(cx, EDIT_KEYS[0]);
    cx.executor().advance_clock(Duration::from_millis(80));
    cx.run_until_parked();
    h.update(cx, |view, window, cx| {
        let stamp = view.diff.as_ref().unwrap().0;
        view.activate_pane(Side::Left, cx);
        view.delete_change(stamp, 0, Side::Left, window, cx);
        assert!(view.change_job.is_some());
    });
    cx.run_until_parked();
    h.assert_text(cx, Side::Left, "anchor\nend");
    h.press(cx, EDIT_KEYS[0]);
    h.assert_text(cx, Side::Left, &draft);
}

#[gpui_test_core::test]
fn recovering_one_file_keeps_the_other_save_conflict_available(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"left\n", b"right\n");
    for side in Side::ALL {
        h.input(cx, side, |input, window, cx| {
            input.replace_text_in_range(Some(0..0), "草稿🧪 ", window, cx);
        });
    }
    fs::write(&h.paths[0], b"external left\n").unwrap();
    fs::write(&h.paths[1], b"external right\n").unwrap();
    h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
    h.frame(cx);
    let [first, second] = h.update(cx, |view, _, _| {
        assert_eq!(view.save_report.saved, 0);
        assert_eq!(view.save_report.issues.len(), 2);
        Side::ALL.map(|side| view.save_issue_at(side).unwrap().clone())
    });
    cx.executor().advance_clock(Duration::from_millis(80));
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        view.swap_panes(window, cx);
        assert_eq!(view.save_recovery_side(&first), Some(Side::Right));
        assert_eq!(view.save_recovery_side(&second), Some(Side::Left));
    });
    h.frame(cx);

    let click_copy = |cx: &mut TestAppContext| {
        let button = h.update(cx, |view, _, _| {
            view.test_layout.recovery_copy[Side::Right.index()].get()
        });
        assert!(button.size.width > px(0.));
        h.visual(cx)
            .simulate_click(button.center(), Default::default());
        assert!(cx.did_prompt_for_new_path());
    };
    click_copy(cx);
    cx.simulate_new_path_selection(|_| None);
    h.frame(cx);
    h.update(cx, |view, _, _| {
        assert_eq!(view.save_report.issues.len(), 2)
    });

    h.input(cx, Side::Right, |input, window, cx| {
        input.replace_text_in_range(Some(0..0), "更新 ", window, cx);
    });
    h.frame(cx);
    click_copy(cx);
    let copy = h.paths[0].with_file_name("左栏恢复.txt");
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    h.frame(cx);
    let copied = "更新 草稿🧪 left\n";
    assert_eq!(fs::read(&copy).unwrap(), copied.as_bytes());
    assert_eq!(fs::read(&h.paths[0]).unwrap(), b"external left\n");
    assert_eq!(fs::read(&h.paths[1]).unwrap(), b"external right\n");
    h.assert_text(cx, Side::Left, "草稿🧪 right\n");
    h.assert_text(cx, Side::Right, copied);
    h.update(cx, |view, _, cx| {
        assert!(view.pane(Side::Left).dirty(cx));
        assert!(!view.pane(Side::Right).dirty(cx));
        assert_eq!(view.save_report.saved, 1);
        assert_eq!(view.save_report.issues.len(), 1);
        assert_eq!(view.save_recovery_side(&first), None);
        assert_eq!(view.save_recovery_side(&second), Some(Side::Left));
    });

    let click_reload = |cx: &mut TestAppContext| {
        h.frame(cx);
        let button = h.update(cx, |view, _, _| {
            view.test_layout.recovery_reload[Side::Left.index()].get()
        });
        assert!(button.size.width > px(0.));
        h.visual(cx)
            .simulate_click(button.center(), Default::default());
        h.frame(cx);
    };
    click_reload(cx);
    let cancel = h.update(cx, |view, _, _| {
        assert!(matches!(view.notice, Some(Notice::Discard(_))));
        assert_eq!(view.save_recovery_side(&second), None);
        view.test_layout.dismiss_notice.get()
    });
    assert!(cancel.size.width > px(0.));
    h.visual(cx)
        .simulate_click(cancel.center(), Default::default());
    h.frame(cx);
    h.assert_text(cx, Side::Left, "草稿🧪 right\n");
    h.update(cx, |view, _, _| {
        assert_eq!(view.save_recovery_side(&second), Some(Side::Left))
    });

    click_reload(cx);
    h.update(cx, |view, window, cx| {
        let Some(Notice::Discard(request)) = view.notice.clone() else {
            panic!("reload must confirm discarding the draft");
        };
        view.confirm_replace(&request, window, cx);
    });
    h.frame(cx);
    h.assert_text(cx, Side::Left, "external right\n");
    h.assert_text(cx, Side::Right, copied);
    h.update(cx, |view, _, cx| {
        assert!(view.save_report.issues.is_empty());
        assert_eq!(view.save_recovery_side(&second), None);
        assert!(!view.has_unsaved(cx));
    });
    assert_eq!(fs::read(&h.paths[1]).unwrap(), b"external right\n");
}

#[gpui_test_core::test]
fn crlf_paste_and_external_save_conflict_keep_the_editor_buffer(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"\xef\xbb\xbffirst\r\nlast\r\n", b"other\n");
    h.update(cx, |view, window, cx| {
        let editor = &view.pane(Side::Left).editor;
        editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selected_range(6..6, cx);
        });
        cx.write_to_clipboard(ClipboardItem::new_string("新\r\n行\r\n".into()));
    });
    h.press(cx, EDIT_KEYS[2]);
    let pasted = "first\n新\n行\nlast\n";
    h.assert_text(cx, Side::Left, pasted);

    h.update(cx, |view, window, cx| {
        view.save(Side::Left, false, false, window, cx)
    });
    cx.run_until_parked();
    assert_eq!(
        fs::read(&h.paths[0]).unwrap(),
        "\u{feff}first\r\n新\r\n行\r\nlast\r\n".as_bytes()
    );

    h.input(cx, Side::Left, |input, window, cx| {
        input.replace_text_in_range(None, "本地", window, cx);
    });
    fs::write(&h.paths[0], b"outside edit").unwrap();
    h.update(cx, |view, window, cx| {
        view.save(Side::Left, false, false, window, cx)
    });
    cx.run_until_parked();
    h.update(cx, |view, _, cx| {
        assert!(matches!(
            view.save_issue_at(Side::Left).map(|issue| &issue.problem),
            Some(SaveProblem::Write(SaveError::ExternalChange { .. }))
        ));
        let left = view.pane(Side::Left);
        assert!(left.doc.as_ref().unwrap().dirty);
        assert!(left.editor.read(cx).text().to_string().contains("本地"));
    });
    assert_eq!(fs::read(&h.paths[0]).unwrap(), b"outside edit");
}
#[cfg(windows)]
#[path = "workspace_perf.rs"]
mod perf;

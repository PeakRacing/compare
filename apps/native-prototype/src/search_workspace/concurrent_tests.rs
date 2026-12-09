use std::{ops::Range, time::Duration};

use gpui_kit::{Focusable, Modifiers, TestAppContext, point, px};

use super::SearchScope;
use crate::{Side, workspace_tests::Harness};

const ALL: SearchScope = SearchScope::All;
const LEFT: SearchScope = SearchScope::Pane(Side::Left);
const RESULT: SearchScope = SearchScope::Pane(Side::Result);
const RIGHT: SearchScope = SearchScope::Pane(Side::Right);
const FIND: &str = if cfg!(target_os = "macos") {
    "cmd-f"
} else {
    "ctrl-f"
};
const FIND_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-shift-f"
} else {
    "ctrl-shift-f"
};
const REPLACE: &str = if cfg!(target_os = "macos") {
    "cmd-alt-f"
} else {
    "ctrl-h"
};
const GOTO: &str = if cfg!(target_os = "macos") {
    "cmd-alt-g"
} else {
    "ctrl-alt-g"
};

fn settle_search(h: &Harness, cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(80));
    for _ in 0..3 {
        h.frame(cx);
    }
}

fn enter_query(h: &Harness, cx: &mut TestAppContext, scope: SearchScope, query: &str) {
    h.frame(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.search_open(scope));
        assert!(
            view.search
                .panel(scope)
                .unwrap()
                .input_has_focus(window, cx)
        );
    });
    h.visual(cx).simulate_input(query);
    settle_search(h, cx);
}

fn focus_editor(h: &Harness, cx: &mut TestAppContext, side: Side) {
    h.update(cx, |view, window, cx| {
        view.pane(side).editor.update(cx, |editor, cx| {
            editor.set_selected_range(0..0, cx);
            editor.focus(window, cx);
        });
    });
}

fn assert_matches(
    h: &Harness,
    cx: &mut TestAppContext,
    scope: SearchScope,
    query: &str,
    expected: &[(usize, Range<usize>)],
) {
    h.update(cx, |view, _, cx| {
        assert!(view.search_open(scope));
        let panel = view.search.panel(scope).unwrap();
        assert_eq!(panel.query.read(cx).value().as_str(), query);
        let hits = &view.current_search(scope).unwrap().result.hits;
        let matches: Vec<_> = hits
            .iter()
            .map(|hit| (hit.input, hit.range.clone()))
            .collect();
        assert_eq!(matches, expected, "{scope:?}");
    });
}

fn assert_search_layout(h: &Harness, cx: &mut TestAppContext, sides: &[Side]) {
    h.update(cx, |view, window, _| {
        let global = view.test_layout.text_tool.get();
        let panes: Vec<_> = sides
            .iter()
            .map(|side| view.test_layout.pane_search[side.index()].get())
            .collect();
        for bounds in std::iter::once(global).chain(panes.iter().copied()) {
            assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
            assert!(bounds.left() >= px(0.) && bounds.top() >= px(0.));
            assert!(bounds.right() <= window.viewport_size().width);
            assert!(bounds.bottom() <= window.viewport_size().height);
        }
        assert!(panes.iter().all(|bounds| global.bottom() <= bounds.top()));
        assert!(
            panes
                .windows(2)
                .all(|pair| pair[0].right() <= pair[1].left())
        );
    });
}

fn replace_from_input(h: &Harness, cx: &mut TestAppContext, side: Side, value: &str) {
    focus_editor(h, cx, side);
    h.press(cx, REPLACE);
    h.update(cx, |view, window, cx| {
        let panel = view.search.panel(SearchScope::Pane(side)).unwrap();
        assert!(panel.show_replace);
        panel.replacement.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.focus(window, cx);
        });
    });
    h.press(cx, "enter");
    h.press(cx, "enter");
    settle_search(h, cx);
}

#[gpui_test_core::test]
fn concurrent_find_routes_navigation_replace_and_escape_to_the_focused_panel(
    cx: &mut TestAppContext,
) {
    let h = Harness::open(cx, b"both left both left", b"both right");
    h.press(cx, FIND_ALL);
    enter_query(&h, cx, ALL, "both");

    focus_editor(&h, cx, Side::Left);
    h.press(cx, FIND);
    h.update(cx, |view, _, _| {
        assert!(view.find_all_open());
        assert!(view.search_open(LEFT));
    });
    enter_query(&h, cx, LEFT, "left");
    h.press(cx, "f3");
    h.update(cx, |view, window, cx| {
        assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 5..9);
        assert!(view.search.panel(LEFT).unwrap().input_has_focus(window, cx));
    });

    focus_editor(&h, cx, Side::Right);
    h.press(cx, FIND);
    enter_query(&h, cx, RIGHT, "right");
    assert_matches(&h, cx, LEFT, "left", &[(0, 5..9), (0, 15..19)]);
    assert_matches(&h, cx, RIGHT, "right", &[(0, 5..10)]);
    assert_matches(&h, cx, ALL, "both", &[(0, 0..4), (0, 10..14), (1, 0..4)]);
    let [all_before, left_before, right_before] = h.update(cx, |view, _, _| {
        [ALL, LEFT, RIGHT].map(|scope| view.current_search(scope).unwrap().stamp)
    });

    focus_editor(&h, cx, Side::Left);
    h.press(cx, REPLACE);
    h.update(cx, |view, window, cx| {
        let left = view.search.panel(LEFT).unwrap();
        assert!(left.show_replace);
        assert_eq!(left.query.read(cx).value().as_str(), "left");
        left.replacement.update(cx, |input, cx| {
            input.set_value("done", window, cx);
            input.focus(window, cx);
        });
    });
    h.press(cx, "enter");
    h.press(cx, "enter");
    settle_search(&h, cx);
    h.assert_text(cx, Side::Left, "both done both left");
    h.assert_text(cx, Side::Right, "both right");
    assert_matches(&h, cx, LEFT, "left", &[(0, 15..19)]);
    assert_matches(&h, cx, RIGHT, "right", &[(0, 5..10)]);
    assert_matches(&h, cx, ALL, "both", &[(0, 0..4), (0, 10..14), (1, 0..4)]);
    h.update(cx, |view, _, _| {
        let [all_after, left_after, right_after] =
            [ALL, LEFT, RIGHT].map(|scope| view.current_search(scope).unwrap().stamp);
        assert_ne!(all_before.docs, all_after.docs);
        assert_ne!(left_before.docs, left_after.docs);
        assert_eq!(right_before, right_after);
    });

    h.press(cx, "escape");
    h.update(cx, |view, _, _| {
        assert!(!view.search_open(LEFT));
        assert!(view.search_open(RIGHT));
        assert!(view.find_all_open());
    });
    focus_editor(&h, cx, Side::Left);
    h.press(cx, FIND_ALL);
    h.press(cx, "f3");
    h.update(cx, |view, window, cx| {
        assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 0..4);
        assert!(view.search.panel(ALL).unwrap().input_has_focus(window, cx));
    });
    h.press(cx, "escape");
    h.update(cx, |view, _, _| {
        assert!(!view.find_all_open());
        assert!(view.search_open(RIGHT));
    });
}

#[gpui_test_core::test]
fn concurrent_find_panels_fit_narrow_windows_and_follow_swapped_documents(cx: &mut TestAppContext) {
    let left = "left both\nshared anchor\n";
    let right = "right both both\ninsert\nshared anchor\n";
    let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
    h.resize(cx, 540., 600.);
    h.update(cx, |view, window, cx| {
        let mut display = view.display;
        display.align_changes = true;
        view.apply_display(display, window, cx);
    });
    h.press(cx, FIND_ALL);
    enter_query(&h, cx, ALL, "both");
    focus_editor(&h, cx, Side::Left);
    h.press(cx, FIND);
    enter_query(&h, cx, LEFT, "left");
    focus_editor(&h, cx, Side::Right);
    h.press(cx, FIND);
    enter_query(&h, cx, RIGHT, "right");

    assert_search_layout(&h, cx, &Side::ALL);
    h.update(cx, |view, _, cx| {
        assert!(view.projected_rows(cx).is_some());
        let [global_marks, local_marks] = view.projected_search_marks(Side::Left, cx);
        assert_eq!(global_marks.unwrap().ranges.as_ref(), &[5..9]);
        assert_eq!(local_marks.unwrap().ranges.as_ref(), &[0..4]);
    });

    h.update(cx, |view, window, cx| {
        view.search
            .panel(RIGHT)
            .unwrap()
            .query
            .update(cx, |input, cx| input.set_value("insert", window, cx));
        view.schedule_search(RIGHT, true, window, cx);
        view.swap_panes(window, cx);
    });
    settle_search(&h, cx);
    assert_matches(&h, cx, LEFT, "insert", &[(0, 16..22)]);
    assert_matches(&h, cx, RIGHT, "left", &[(0, 0..4)]);
    assert_matches(&h, cx, ALL, "both", &[(0, 6..10), (0, 11..15), (1, 5..9)]);
    h.assert_text(cx, Side::Left, right);
    h.assert_text(cx, Side::Right, left);

    focus_editor(&h, cx, Side::Left);
    h.press(cx, "escape");
    settle_search(&h, cx);
    h.update(cx, |view, _, cx| {
        let [global_marks, local_marks] = view.projected_search_marks(Side::Left, cx);
        assert_eq!(global_marks.unwrap().ranges.as_ref(), &[6..10, 11..15]);
        assert!(local_marks.is_none());
    });
}

#[gpui_test_core::test]
fn concurrent_find_in_merge_keeps_source_and_result_searches_independent(cx: &mut TestAppContext) {
    let h = Harness::open_merge(cx, [b"both local", b"both pivot pivot", b"both remote"]);
    h.press(cx, FIND_ALL);
    enter_query(&h, cx, ALL, "both");
    for (side, query) in [
        (Side::Left, "local"),
        (Side::Result, "pivot"),
        (Side::Right, "remote"),
    ] {
        focus_editor(&h, cx, side);
        h.press(cx, FIND);
        enter_query(&h, cx, SearchScope::Pane(side), query);
    }
    assert_search_layout(&h, cx, &Side::MERGE);
    assert_matches(&h, cx, ALL, "both", &[(0, 0..4), (1, 0..4), (2, 0..4)]);
    assert_matches(&h, cx, LEFT, "local", &[(0, 5..10)]);
    assert_matches(&h, cx, RESULT, "pivot", &[(0, 5..10), (0, 11..16)]);
    assert_matches(&h, cx, RIGHT, "remote", &[(0, 5..11)]);
    h.update(cx, |view, _, _| {
        assert!(view.pane(Side::Left).readonly());
        assert!(view.pane(Side::Right).readonly());
        assert!(!view.pane(Side::Result).readonly());
    });

    replace_from_input(&h, cx, Side::Left, "blocked");
    h.assert_text(cx, Side::Left, "both local");
    h.assert_text(cx, Side::Result, "both pivot pivot");

    let before = h.update(cx, |view, _, _| {
        [ALL, LEFT, RESULT, RIGHT].map(|scope| view.current_search(scope).unwrap().stamp)
    });
    replace_from_input(&h, cx, Side::Result, "done");
    h.assert_text(cx, Side::Left, "both local");
    h.assert_text(cx, Side::Result, "both done pivot");
    h.assert_text(cx, Side::Right, "both remote");
    assert_matches(&h, cx, RESULT, "pivot", &[(0, 10..15)]);
    h.update(cx, |view, _, _| {
        let after =
            [ALL, LEFT, RESULT, RIGHT].map(|scope| view.current_search(scope).unwrap().stamp);
        assert_ne!(before[0].docs, after[0].docs);
        assert_eq!(before[1], after[1]);
        assert_ne!(before[2].docs, after[2].docs);
        assert_eq!(before[3], after[3]);
    });
    h.press(cx, "escape");
    assert_matches(&h, cx, ALL, "both", &[(0, 0..4), (1, 0..4), (2, 0..4)]);
    assert_matches(&h, cx, LEFT, "local", &[(0, 5..10)]);
    assert_matches(&h, cx, RIGHT, "remote", &[(0, 5..11)]);
    h.update(cx, |view, _, _| assert!(!view.search_open(RESULT)));
}

#[gpui_test_core::test]
fn concurrent_find_and_goto_keep_their_layout_and_queries(cx: &mut TestAppContext) {
    let h = Harness::open(
        cx,
        b"both left\nleft again\nlast",
        "both right\nnext\n尾🧪end".as_bytes(),
    );
    h.press(cx, FIND_ALL);
    enter_query(&h, cx, ALL, "both");
    focus_editor(&h, cx, Side::Left);
    h.press(cx, FIND);
    enter_query(&h, cx, LEFT, "left");
    h.press(cx, "f3");
    focus_editor(&h, cx, Side::Right);
    let before = h.update(cx, |view, _, _| {
        [ALL, LEFT].map(|scope| view.current_search(scope).unwrap().stamp)
    });

    h.press(cx, GOTO);
    for width in [960., 540.] {
        h.resize(cx, width, 600.);
        assert_search_layout(&h, cx, &[Side::Left]);
        h.update(cx, |view, window, cx| {
            let goto = view.test_layout.goto_tool.get();
            let global = view.test_layout.text_tool.get();
            let local = view.test_layout.pane_search[Side::Left.index()].get();
            assert!(goto.size.width > px(0.) && goto.size.height > px(0.));
            assert!(goto.left() >= px(0.) && goto.top() >= px(0.));
            assert!(goto.right() <= window.viewport_size().width);
            assert!(goto.bottom() <= local.top());
            assert!(
                goto.right() <= global.left()
                    || global.right() <= goto.left()
                    || goto.bottom() <= global.top()
                    || global.bottom() <= goto.top()
            );
            assert!(view.commands.input_has_focus(window, cx));
        });
    }

    h.press(cx, "escape");
    h.update(cx, |view, window, cx| {
        assert!(
            view.render_goto(crate::ui::Palette::current(cx), cx)
                .is_none()
        );
        let editor = view.pane(Side::Right).editor.read(cx);
        assert!(editor.focus_handle(cx).is_focused(window));
        assert_eq!(editor.selected_range(), 0..0);
    });

    h.press(cx, GOTO);
    h.visual(cx).simulate_input("3:3");
    h.press(cx, "enter");
    assert_matches(&h, cx, ALL, "both", &[(0, 0..4), (1, 0..4)]);
    assert_matches(&h, cx, LEFT, "left", &[(0, 5..9), (0, 10..14)]);
    h.update(cx, |view, window, cx| {
        assert!(
            view.render_goto(crate::ui::Palette::current(cx), cx)
                .is_none()
        );
        let after = [ALL, LEFT].map(|scope| view.current_search(scope).unwrap().stamp);
        assert_eq!(after, before);
        assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 5..9);
        let editor = view.pane(Side::Right).editor.read(cx);
        let target = "both right\nnext\n尾🧪".len();
        assert_eq!(editor.selected_range(), target..target);
        assert!(editor.focus_handle(cx).is_focused(window));
    });
}

#[gpui_test_core::test]
fn concurrent_goto_preserves_its_draft_when_focused_searches_close(cx: &mut TestAppContext) {
    let h = Harness::open(cx, b"both left", "both right\nnext\n尾🧪end".as_bytes());
    focus_editor(&h, cx, Side::Right);
    h.press(cx, GOTO);
    h.visual(cx).simulate_input("3:3");

    h.press(cx, FIND_ALL);
    enter_query(&h, cx, ALL, "both");
    h.press(cx, FIND);
    enter_query(&h, cx, RIGHT, "right");
    h.press(cx, "escape");
    assert_matches(&h, cx, ALL, "both", &[(0, 0..4), (1, 0..4)]);
    h.update(cx, |view, _, cx| {
        assert!(!view.search_open(RIGHT));
        assert!(
            view.render_goto(crate::ui::Palette::current(cx), cx)
                .is_some()
        );
    });

    h.press(cx, GOTO);
    h.frame(cx);
    let query_position = h.update(cx, |view, window, cx| {
        assert!(view.commands.input_has_focus(window, cx));
        view.test_layout.text_tool.get().origin + point(px(30.), px(18.))
    });
    h.visual(cx)
        .simulate_click(query_position, Modifiers::default());
    h.update(cx, |view, window, cx| {
        assert!(view.search.panel(ALL).unwrap().input_has_focus(window, cx));
        assert!(
            view.render_goto(crate::ui::Palette::current(cx), cx)
                .is_some()
        );
    });
    h.press(cx, "escape");
    h.update(cx, |view, _, cx| {
        assert!(!view.find_all_open());
        assert!(
            view.render_goto(crate::ui::Palette::current(cx), cx)
                .is_some()
        );
    });

    h.press(cx, GOTO);
    h.press(cx, "enter");
    h.update(cx, |view, window, cx| {
        assert!(
            view.render_goto(crate::ui::Palette::current(cx), cx)
                .is_none()
        );
        let editor = view.pane(Side::Right).editor.read(cx);
        let target = "both right\nnext\n尾🧪".len();
        assert_eq!(editor.selected_range(), target..target);
        assert!(editor.focus_handle(cx).is_focused(window));
    });
}

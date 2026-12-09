//! Verify that a projection can supply platform coordinates while the
//! existing editor remains the owner of text, selection and undo.

use std::{cell::Cell, fs, ops::Range, rc::Rc};

use ccmp_service::{AppState, LoadTextOptions, PairOptions, PairSide, open_pair};
use gpui_kit::{
    App, AppContext, Bounds, ClipboardItem, Context, ElementInputHandler, Entity, Focusable,
    InputHandler, InteractiveElement, Modifiers, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Point, Render, Styled, Subscription, TestAppContext, TextInputConfiguration,
    UTF16Selection, Window, canvas,
    component::input::{Editor, EditorState},
    div, point, px,
};

use super::probe::{Host, PAGE, ROW_HEIGHT, WIDTH};

struct AlignedInput {
    native: ElementInputHandler<EditorState>,
    editor: Entity<EditorState>,
    surface: Entity<Host<2>>,
    replacements: Rc<Cell<usize>>,
}

impl AlignedInput {
    fn new(
        editor: Entity<EditorState>,
        surface: Entity<Host<2>>,
        replacements: Rc<Cell<usize>>,
        window: &Window,
        cx: &App,
    ) -> Self {
        let bounds = surface.read(cx).pane_bounds(0, window).unwrap_or_default();
        Self {
            native: ElementInputHandler::new(bounds, editor.clone()),
            editor,
            surface,
            replacements,
        }
    }
}

impl InputHandler for AlignedInput {
    fn selected_text_range(
        &mut self,
        ignore_disabled: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        self.native.selected_text_range(ignore_disabled, window, cx)
    }

    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.native.marked_text_range(window, cx)
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.native.text_for_range(range, adjusted, window, cx)
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.replacements.set(self.replacements.get() + 1);
        self.native.replace_text_in_range(range, text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.native
            .replace_and_mark_text_in_range(range, text, selection, window, cx);
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        self.native.unmark_text(window, cx);
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut App) {
        self.native.paste(item, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        self.surface
            .read(cx)
            .native_bounds(0, range, self.editor.read(cx).text(), window)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        self.surface
            .read(cx)
            .native_index(0, point, self.editor.read(cx).text(), window)
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Bounds<Pixels>> {
        self.surface
            .read(cx)
            .selection_bounds(0, range, self.editor.read(cx).text(), window)
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut App) {
        self.native.set_selected_text_range(range, window, cx);
    }

    fn element_bounds(&mut self, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
        self.surface.read(cx).pane_bounds(0, window)
    }

    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut App) -> Option<usize> {
        self.native.text_length_utf16(window, cx)
    }

    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.native.accepts_text_input(window, cx)
    }

    fn text_input_editable_range(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Range<usize>> {
        self.native.text_input_editable_range(window, cx)
    }

    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.native.prefers_ime_for_printable_keys(window, cx)
    }

    fn text_input_configuration(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> TextInputConfiguration {
        self.native.text_input_configuration(window, cx)
    }
}

struct Bridge {
    editor: Entity<EditorState>,
    surface: Entity<Host<2>>,
    replacements: Rc<Cell<usize>>,
    _watch: Subscription,
}

impl Bridge {
    fn input(&self, window: &Window, cx: &App) -> AlignedInput {
        AlignedInput::new(
            self.editor.clone(),
            self.surface.clone(),
            self.replacements.clone(),
            window,
            cx,
        )
    }
}

impl Render for Bridge {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let editor = self.editor.clone();
        let surface = self.surface.clone();
        let replacements = self.replacements.clone();
        div()
            .relative()
            .w(WIDTH * 2)
            .h(ROW_HEIGHT * PAGE)
            // Keep the native action and focus node mounted. The input
            // adapter is installed after it, in front of the model's layout.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(WIDTH)
                    .h(ROW_HEIGHT * PAGE)
                    .opacity(0.)
                    .child(Editor::new(&self.editor).w_full().h_full()),
            )
            .child(self.surface.clone())
            .child(
                div()
                    .id("aligned-hit-area")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let mut input = this.input(window, cx);
                            if let Some(at) =
                                input.character_index_for_point(event.position, window, cx)
                            {
                                this.editor.update(cx, |editor, cx| {
                                    editor.focus(window, cx);
                                    let byte = editor.text().utf16_to_byte_idx(at);
                                    editor.set_selected_range(byte..byte, cx);
                                });
                            }
                        }),
                    ),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, cx| {
                        let focus = editor.read(cx).focus_handle(cx);
                        let input = AlignedInput::new(editor, surface, replacements, window, cx);
                        window.handle_input(&focus, input, cx);
                    },
                )
                .absolute()
                .size_0(),
            )
    }
}

#[gpui_test_core::test]
fn aligned_pointer_and_platform_input_reuse_native_composition_and_undo(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let paths = ["left.txt", "right.txt"].map(|f| temp.path().join(f));
    let original = "共同\n甲🧪尾\n末行";
    fs::write(&paths[0], original).unwrap();
    fs::write(&paths[1], "共同\n新增\n甲🧪尾\n末行").unwrap();
    let state = AppState::new();
    let pair = open_pair(
        &state,
        paths.each_ref().map(|p| p.as_path()),
        LoadTextOptions::default(),
        PairOptions::default(),
        None,
    )
    .unwrap();
    let mut host = Host::new(
        [pair.left, pair.right],
        pair.chunks
            .iter()
            .map(|chunk| PairSide::ALL.map(|side| chunk.lines(side))),
        0,
    );

    cx.update(gpui_kit::init);
    let (view, vcx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx).smart_indent(false);
            editor.set_soft_wrap(false, window, cx);
            editor.set_value(original, window, cx);
            editor
        });
        host.follow_editor(0, editor.read(cx).text().clone());
        let surface = cx.new(|_| host);
        let watch = cx.observe(&editor, |this: &mut Bridge, editor, cx| {
            let text = editor.read(cx).text().clone();
            this.surface.update(cx, |surface, cx| {
                if surface.follow_editor(0, text) {
                    cx.notify();
                }
            });
        });
        Bridge {
            editor,
            surface,
            replacements: Default::default(),
            _watch: watch,
        }
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));

    let prefix = "共同\n甲🧪";
    let end = prefix.encode_utf16().count();
    let (gap, caret) = vcx.update(|window, cx| {
        let mut input = view.read(cx).input(window, cx);
        let row = input.element_bounds(window, cx).unwrap();
        let gap = row.origin + point(px(4.), ROW_HEIGHT + px(4.));
        assert!(input.character_index_for_point(gap, window, cx).is_none());
        let caret = input.bounds_for_range(end..end, window, cx).unwrap();
        assert_eq!(caret.origin.y, row.origin.y + ROW_HEIGHT * 2);
        assert!(caret.size.height > px(0.));
        // An offset between the two UTF-16 units of the emoji has no caret.
        assert!(input.bounds_for_range(end - 1..end, window, cx).is_none());
        (gap, caret.origin + point(px(0.), px(2.)))
    });
    vcx.simulate_click(gap, Modifiers::default());
    vcx.update(|_, cx| assert_eq!(view.read(cx).editor.read(cx).cursor(), 0));
    vcx.simulate_click(caret, Modifiers::default());
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    vcx.update(|window, cx| {
        let mut input = view.read(cx).input(window, cx);
        assert_eq!(
            input.selected_text_range(false, window, cx).unwrap().range,
            end..end
        );
        assert_eq!(view.read(cx).editor.read(cx).cursor(), prefix.len());
    });
    vcx.update(|window, cx| {
        let editor = view.read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction("共".len()..prefix.len(), true, cx);
        });
        let mut input = view.read(cx).input(window, cx);
        let selection = input.selected_text_range(false, window, cx).unwrap();
        assert!(selection.reversed);
        assert_eq!(selection.range, 1..end);
        let origin = input.element_bounds(window, cx).unwrap().origin.y;
        let rects = input.selection_bounds_for_range(selection.range, window, cx);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].origin.y, origin);
        assert_eq!(rects[1].origin.y, origin + ROW_HEIGHT * 2);
    });
    vcx.simulate_click(caret, Modifiers::default());

    // Drive a printable key through the actual installed window input
    // handler, rather than calling the editor's text setter.
    vcx.simulate_keystrokes("x");
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    let redo = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-y"
    };
    vcx.update(|_, cx| {
        let bridge = view.read(cx);
        assert_eq!(bridge.replacements.get(), 1);
        assert_eq!(
            bridge.editor.read(cx).value().as_ref(),
            "共同\n甲🧪x尾\n末行"
        );
    });
    vcx.simulate_keystrokes(undo);
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    vcx.update(|window, cx| {
        let mut input = view.read(cx).input(window, cx);
        assert_eq!(view.read(cx).editor.read(cx).value().as_ref(), original);
        input.replace_and_mark_text_in_range(Some(end..end), "ni", Some(2..2), window, cx);
        assert_eq!(input.marked_text_range(window, cx), Some(end..end + 2));
        assert!(input.bounds_for_range(end..end + 2, window, cx).is_none());
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    vcx.update(|window, cx| {
        let mut input = view.read(cx).input(window, cx);
        let composing = input.bounds_for_range(end..end + 2, window, cx).unwrap();
        assert_eq!(composing.origin.y, caret.y - px(2.));
        assert!(composing.size.width > px(1.));
        input.replace_text_in_range(None, "你", window, cx);
        assert!(input.marked_text_range(window, cx).is_none());
        assert_eq!(
            view.read(cx).editor.read(cx).value().as_ref(),
            "共同\n甲🧪你尾\n末行"
        );
    });
    vcx.simulate_keystrokes(undo);
    vcx.update(|_, cx| assert_eq!(view.read(cx).editor.read(cx).value().as_ref(), original));
    vcx.simulate_keystrokes(redo);
    vcx.update(|window, cx| {
        let editor = view.read(cx).editor.clone();
        assert_eq!(editor.read(cx).value().as_ref(), "共同\n甲🧪你尾\n末行");
        editor.update(cx, |editor, cx| editor.set_readonly(true, cx));
        let mut input = view.read(cx).input(window, cx);
        input.replace_text_in_range(None, "意外", window, cx);
        assert_eq!(editor.read(cx).value().as_ref(), "共同\n甲🧪你尾\n末行");
    });
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), original);
}

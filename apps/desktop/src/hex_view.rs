use std::sync::Arc;

use ccmp_service::BinaryComparison;
use gpui_kit::{
    component::{
        Sizable, Size as ControlSize, StyledExt,
        button::ButtonVariants,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};

use crate::{
    ui::{Palette, action},
    workbench::{OpenMode, OpenRequest, path_name},
};

const PAGE: usize = 128;
const ROW_BYTES: usize = 16;
const OFFSET_WIDTH: Pixels = px(86.);
const OUTER_PAD: Pixels = px(12.);
const COLUMN_PAD: Pixels = px(8.);
const ROW_PAD: Pixels = px(3.);
const STRIP_HEIGHT: Pixels = px(18.);
const HEX_FONT_SIZE: Pixels = px(11.);
const HEX_FONT_FAMILY: &str = "Consolas";
const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
const LIST_CONTEXT: &str = "NativeHexList";

#[derive(Clone, Copy, PartialEq, Eq)]
struct HexLayout {
    strip_bytes: usize,
}

impl HexLayout {
    const WIDE: Self = Self {
        strip_bytes: ROW_BYTES,
    };

    fn fit(width: Pixels, cell: Pixels) -> Self {
        let column = (width - OUTER_PAD * 2. - OFFSET_WIDTH) / 2.;
        let strip_bytes = [16, 8, 4]
            .into_iter()
            .find(|&bytes| {
                // Hex pairs plus their separators, the divider, and ASCII.
                cell * (4 * bytes + 2) as f32 + COLUMN_PAD * 2. + px(2.) <= column
            })
            .unwrap_or(4);
        Self { strip_bytes }
    }

    fn row_height(self) -> Pixels {
        STRIP_HEIGHT * (ROW_BYTES / self.strip_bytes) + ROW_PAD * 2.
    }

    fn strips(self) -> impl Iterator<Item = usize> {
        (0..ROW_BYTES).step_by(self.strip_bytes)
    }
}

gpui_kit::actions!(
    ccmp_hex,
    [
        RowUp,
        RowDown,
        FirstRow,
        LastRow,
        PageBack,
        PageForward,
        PreviousDifference,
        NextDifference,
        ByteLeft,
        ByteRight,
        ExtendLeft,
        ExtendRight,
        ExtendUp,
        ExtendDown,
        CopyBytes
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(LIST_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", RowUp, context),
        KeyBinding::new("down", RowDown, context),
        KeyBinding::new("home", FirstRow, context),
        KeyBinding::new("end", LastRow, context),
        KeyBinding::new("pageup", PageBack, context),
        KeyBinding::new("pagedown", PageForward, context),
        KeyBinding::new("alt-up", PreviousDifference, context),
        KeyBinding::new("alt-down", NextDifference, context),
        KeyBinding::new("left", ByteLeft, context),
        KeyBinding::new("right", ByteRight, context),
        KeyBinding::new("shift-left", ExtendLeft, context),
        KeyBinding::new("shift-right", ExtendRight, context),
        KeyBinding::new("shift-up", ExtendUp, context),
        KeyBinding::new("shift-down", ExtendDown, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            CopyBytes,
            context,
        ),
    ]);
}

#[cfg(test)]
mod tests {
    use super::{
        BinaryComparison, ByteDisplay, COLUMN_PAD, HexView, OpenMode, OpenRequest, PAGE, bind_keys,
    };
    use gpui_kit::{
        AnyWindowHandle, AppContext, Bounds, Focusable, Hsla, MouseButton, MouseDownEvent,
        MouseUpEvent, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, px,
        size,
    };

    #[test]
    fn hex_byte_counts_match_desktop_number_grouping() {
        for (count, expected) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1,000"),
            (1_048_576, "1,048,576"),
            (10_485_760, "10,485,760"),
        ] {
            assert_eq!(super::grouped_count(count), expected);
        }
    }

    #[gpui_test_core::test]
    fn keyboard_pages_reach_a_short_final_page_and_keep_address_input_independent(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["left.bin", "right.bin"].map(|name| tmp.path().join(name));
        let last = PAGE * 2;
        let left = vec![0; last * 16];
        let mut right = left.clone();
        right[0] = 1;
        right.push(1);
        std::fs::write(&paths[0], left).unwrap();
        std::fs::write(&paths[1], right).unwrap();
        let data = BinaryComparison::open(paths.clone()).unwrap();
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    HexView::new(
                        data,
                        OpenRequest::new(paths.into(), OpenMode::Hex),
                        window,
                        cx,
                    )
                })
            })
        });
        cx.run_until_parked();
        let (handle, entity) = futures_lite::future::block_on(pending_window).unwrap();
        let handle = AnyWindowHandle::from(handle);
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        cx.update_window(handle, |_, window, cx| {
            entity.read(cx).list_focus_handle().focus(window, cx);
        })
        .unwrap();
        draw(cx);
        // Scroll past the first difference without selecting a row. Like
        // the desktop page, "Next" still includes the start of this page.
        cx.update_window(handle, |_, _, cx| {
            let view = entity.read(cx);
            view.scroll.0.borrow().base_handle.set_offset(point(
                px(0.), -view.layout.row_height() * 8.,
            ));
            assert_eq!(view.viewport_row(), 8);
            assert!(view.selected.is_none());
        })
        .unwrap();
        cx.simulate_keystrokes(handle, "alt-down");
        cx.update_window(handle, |_, _, cx| assert_eq!(entity.read(cx).selected, Some(0)))
            .unwrap();
        for (key, expected) in [
            ("home", 0),
            ("pagedown", PAGE),
            ("pagedown", last),
            ("pagedown", last),
            ("pageup", PAGE),
            ("home", 0),
            ("down", 1),
            ("alt-down", last),
            ("alt-down", 0),
            ("end", last),
        ] {
            cx.simulate_keystrokes(handle, key);
            draw(cx);
            cx.update_window(handle, |_, _, cx| {
                assert_eq!(entity.read(cx).selected, Some(expected))
            })
            .unwrap();
        }
        cx.update_window(handle, |_, _, cx| {
            let view = entity.read(cx);
            view.scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.), px(0.)));
            assert_eq!(view.page_anchor(), 0);
        })
        .unwrap();
        draw(cx);
        cx.simulate_keystrokes(handle, "pagedown");
        draw(cx);
        cx.update_window(handle, |_, _, cx| {
            assert_eq!(entity.read(cx).selected, Some(PAGE))
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            let offset = &entity.read(cx).offset;
            offset.read(cx).focus_handle(cx).focus(window, cx);
        })
        .unwrap();
        draw(cx);
        cx.simulate_keystrokes(handle, "home");
        cx.update_window(handle, |_, _, cx| {
            assert_eq!(entity.read(cx).selected, Some(PAGE))
        })
        .unwrap();
        for text in ["+10", "0X+10", "0x", "１0", "1001", "\u{85}1F"] {
            cx.update_window(handle, |_, window, cx| {
                entity.read(cx).offset.clone().update(cx, |input, cx| {
                    input.set_value(text, window, cx);
                });
            })
            .unwrap();
            cx.simulate_keystrokes(handle, "enter");
            cx.update_window(handle, |_, _, cx| {
                let view = entity.read(cx);
                assert!(view.error.is_some(), "{text}");
                assert_eq!(view.selected, Some(PAGE), "{text}");
                assert_eq!(view.offset.read(cx).value().as_ref(), text);
            })
            .unwrap();
        }
        cx.update_window(handle, |_, window, cx| {
            entity.read(cx).offset.clone().update(cx, |input, cx| {
                input.set_value("\u{feff}0X1F\u{a0}", window, cx);
            });
        })
        .unwrap();
        cx.simulate_keystrokes(handle, "enter");
        cx.update_window(handle, |_, window, cx| {
            let view = entity.read(cx);
            assert!(view.error.is_none());
            assert_eq!((view.selected, view.selected_byte), (Some(1), Some(15)));
            assert_eq!(view.offset.read(cx).value().as_ref(), "0000001F");
            view.list_focus_handle().focus(window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(handle, "alt-down");
        cx.update_window(handle, |_, _, cx| {
            assert_eq!(entity.read(cx).selected, Some(last));
        })
        .unwrap();
        // Navigate twice before the next explicit paint. The second
        // command must start at the row selected by the first.
        cx.simulate_keystrokes(handle, "alt-down alt-down");
        draw(cx);
        cx.update_window(handle, |_, _, cx| {
            assert_eq!(entity.read(cx).selected, Some(last));
        })
        .unwrap();
    }

    #[gpui_test_core::test]
    fn narrow_hex_keeps_both_ascii_columns_and_the_exact_byte_at_high_dpi(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let paths =
            ["左右同名样本-左.bin", "左右同名样本-右.bin"].map(|name| tmp.path().join(name));
        let desired_row = PAGE * 2 + 13;
        let desired_byte = desired_row * 16 + 15;
        let left = b"abcdefghijklmnop".repeat(PAGE * 4 + 8);
        let mut right = left.clone();
        right[desired_byte] = b'Q';
        std::fs::write(&paths[0], &left).unwrap();
        std::fs::write(&paths[1], &right).unwrap();
        let data = BinaryComparison::open(paths.clone()).unwrap();
        let window_paths = paths.to_vec();
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1600.), px(600.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        HexView::new(
                            data,
                            OpenRequest::new(window_paths, OpenMode::Hex),
                            window,
                            cx,
                        )
                    })
                },
            )
        });
        cx.run_until_parked();
        let (handle, entity) = futures_lite::future::block_on(pending_window).unwrap();
        let handle = AnyWindowHandle::from(handle);
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        cx.simulate_window_scale_factor_change(handle, 1.);
        draw(cx);
        cx.update_window(handle, |_, window, cx| {
            let view = entity.read(cx);
            assert_eq!(view.layout.strip_bytes, 16);
            let input = view.offset.clone();
            input.update(cx, |value, cx| {
                value.set_value(format!("0x{desired_byte:x}"), window, cx);
                value.focus(window, cx);
            });
        })
        .unwrap();
        draw(cx);
        cx.simulate_keystrokes(handle, "enter");

        let check = |cx: &mut TestAppContext, width: f32, scale: f32| {
            cx.update_window(handle, |_, window, cx| {
                let view = entity.read(cx);
                assert_eq!(window.scale_factor(), scale);
                assert_eq!(view.selected, Some(desired_row));
                assert_eq!(view.selected_byte, Some(15));
                assert_eq!(
                    view.offset.read(cx).value().as_ref(),
                    format!("{desired_byte:08X}")
                );
                assert_eq!(view.page_anchor(), desired_row);
                assert_eq!(view.scroll.0.borrow().base_handle.max_offset().x, px(0.));
                if width <= 640. {
                    assert!(view.layout.strip_bytes <= 8);
                }
                let focused = Hsla::from(crate::ui::Palette::current(cx).teal).opacity(0.24);
                let quads = window.painted_quads();
                for side in 0..2 {
                    let header = view.test_headers[side].get();
                    let cell = view.test_selected_columns[side].get();
                    assert_eq!(header.left(), cell.left());
                    assert_eq!(header.right(), cell.right());
                    assert!(cell.right() <= px(width));
                    let cell = cell.scale(scale);
                    let marks = quads
                        .iter()
                        .filter(|quad| {
                            quad.background == focused.into()
                                && cell.contains(&quad.bounds.center())
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        marks.len(),
                        2,
                        "two visible byte highlights per side, {width}px at {scale}, side {side}"
                    );
                    for quad in marks {
                        assert!(
                            quad.bounds.left() > cell.left() && quad.bounds.right() < cell.right()
                        );
                    }
                }
            })
            .unwrap();
        };
        draw(cx);
        check(cx, 1600., 1.);
        cx.simulate_window_resize(handle, size(px(960.), px(600.)));
        draw(cx);
        check(cx, 960., 1.);
        cx.simulate_window_resize(handle, size(px(640.), px(600.)));
        cx.simulate_window_scale_factor_change(handle, 1.5);
        draw(cx);
        check(cx, 640., 1.5);

        cx.update_window(handle, |_, window, cx| {
            entity.read(cx).list_focus_handle().focus(window, cx)
        })
        .unwrap();
        draw(cx);
        cx.simulate_keystrokes(handle, "pagedown");
        draw(cx);
        cx.update_window(handle, |_, _, cx| {
            let view = entity.read(cx);
            assert_eq!(view.selected, Some(PAGE * 3));
            assert_eq!(view.selected_byte, None);
        })
        .unwrap();
        assert_eq!(std::fs::read(&paths[0]).unwrap(), left);
        assert_eq!(std::fs::read(&paths[1]).unwrap(), right);
    }

    #[gpui_test_core::test]
    fn hex_and_ascii_selection_copies_across_rows_without_editing_files(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["left.bin", "right.bin"].map(|name| tmp.path().join(name));
        let mut left = vec![b'A'; 16];
        left.extend([b'B', 0x00, b'C']);
        let mut right = vec![b'R'; 16];
        right[15] = b'X';
        right.extend([b' ', 0xff]);
        std::fs::write(&paths[0], &left).unwrap();
        std::fs::write(&paths[1], &right).unwrap();
        let comparison = BinaryComparison::open(paths.clone()).unwrap();
        let window_paths = paths.to_vec();
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(960.), px(600.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    HexView::new(
                        comparison,
                        OpenRequest::new(window_paths, OpenMode::Hex),
                        window,
                        cx,
                    )
                })
            })
        });
        cx.run_until_parked();
        let (handle, entity) = futures_lite::future::block_on(pending_window).unwrap();
        let handle = AnyWindowHandle::from(handle);
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        cx.update_window(handle, |_, window, cx| {
            entity.update(cx, |view, cx| view.select(0, window, cx));
        })
        .unwrap();
        draw(cx);
        let position = cx
            .update_window(handle, |_, _, cx| {
                let column = entity.read(cx).test_selected_columns[0].get();
                point(column.left() + COLUMN_PAD + px(3.), column.top() + px(6.))
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle, cx);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        });
        draw(cx);
        cx.update_window(handle, |_, window, cx| {
            let view = entity.read(cx);
            assert!(view.list_focus_handle().is_focused(window));
            let selection = view.byte_selection.unwrap();
            assert_eq!(selection.side, 0);
            assert_eq!(selection.bounds(), (0, 0));
        })
        .unwrap();

        let copy = if cfg!(target_os = "macos") {
            "cmd-c"
        } else {
            "ctrl-c"
        };
        cx.simulate_keystrokes(handle, "shift-down shift-right");
        draw(cx);
        cx.simulate_keystrokes(handle, copy);
        let expected = format!("{} 42 00", vec!["41"; 16].join(" "));
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected);

        cx.update_window(handle, |_, window, cx| {
            entity.update(cx, |view, cx| {
                view.click_byte(1, ByteDisplay::Ascii, 17, false, window, cx);
                view.click_byte(1, ByteDisplay::Ascii, 15, true, window, cx);
                assert_eq!(view.byte_selection.unwrap().bounds(), (15, 17));
            });
        })
        .unwrap();
        draw(cx);
        cx.simulate_keystrokes(handle, copy);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "X ·");
        cx.update_window(handle, |_, _, cx| {
            entity.update(cx, |view, cx| view.copy_bytes(Some(ByteDisplay::Hex), cx));
        })
        .unwrap();
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "58 20 FF"
        );
        assert_eq!(std::fs::read(&paths[0]).unwrap(), left);
        assert_eq!(std::fs::read(&paths[1]).unwrap(), right);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ByteDisplay {
    Hex,
    Ascii,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ByteSelection {
    side: usize,
    display: ByteDisplay,
    anchor: usize,
    head: usize,
}

impl ByteSelection {
    fn bounds(self) -> (usize, usize) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
}

pub(crate) struct HexView {
    comparison: Option<Arc<BinaryComparison>>,
    size_labels: [SharedString; 2],
    changed_count: String,
    request: OpenRequest,
    offset: Entity<InputState>,
    selected: Option<usize>,
    selected_byte: Option<usize>,
    byte_selection: Option<ByteSelection>,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    layout: HexLayout,
    cell_width: Option<(f32, Pixels)>,
    error: Option<String>,
    #[cfg(test)]
    test_headers: [crate::OverviewBounds; 2],
    #[cfg(test)]
    test_selected_columns: [crate::OverviewBounds; 2],
    _submit: Subscription,
}

impl HexView {
    pub fn comparison(&self) -> Option<&BinaryComparison> {
        self.comparison.as_deref()
    }

    pub fn can_export(&self) -> bool {
        self.comparison.is_some() && !self.request.requires_protection()
    }

    pub fn export_paths(&self) -> Option<Vec<String>> {
        self.can_export().then_some(())?;
        Some(
            self.request
                .paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        )
    }

    pub fn text_request(&self) -> Option<OpenRequest> {
        self.comparison()?;
        let mut request = self.request.clone();
        request.mode = OpenMode::Text;
        Some(request)
    }

    pub fn release(&mut self, cx: &mut Context<Self>) {
        let comparison = self.comparison.take();
        let access = std::mem::take(&mut self.request.access);
        cx.background_spawn(async move {
            drop((comparison, access));
        })
        .detach();
    }

    pub fn new(
        comparison: BinaryComparison,
        request: OpenRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let offset = cx.new(|cx| InputState::new(window, cx).placeholder("0x00000000"));
        let submit = cx.subscribe_in(
            &offset,
            window,
            |view, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.jump_to_address(window, cx);
                }
            },
        );
        Self {
            size_labels: comparison
                .sizes()
                .map(|bytes| format!("{} B", grouped_count(bytes)).into()),
            changed_count: grouped_count(comparison.changed_bytes()),
            comparison: Some(Arc::new(comparison)),
            request,
            offset,
            selected: None,
            selected_byte: None,
            byte_selection: None,
            list_focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::default(),
            layout: HexLayout::WIDE,
            cell_width: None,
            error: None,
            #[cfg(test)]
            test_headers: Default::default(),
            #[cfg(test)]
            test_selected_columns: Default::default(),
            _submit: submit,
        }
    }

    pub(crate) fn list_focus_handle(&self) -> FocusHandle {
        self.list_focus.clone()
    }

    fn move_row(&mut self, previous: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self
            .comparison()
            .and_then(|data| data.row_count().checked_sub(1))
        else {
            return;
        };
        let index = self.selected.map_or_else(
            || self.viewport_row(),
            |row| {
                if previous {
                    row.saturating_sub(1)
                } else {
                    (row + 1).min(last)
                }
            },
        );
        self.select(index, window, cx);
    }

    fn select(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select_at(row, None, window, cx);
    }

    fn select_at(
        &mut self,
        row: usize,
        byte: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.byte_selection = None;
        self.position_cursor(row, byte, true, window, cx);
    }

    fn position_cursor(
        &mut self,
        row: usize,
        byte: Option<usize>,
        center: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(data) = self.comparison().and_then(|comparison| comparison.row(row)) {
            let address = format!("{:08X}", data.offset + byte.unwrap_or(0));
            self.selected = Some(row);
            self.selected_byte = byte;
            if center {
                self.scroll.scroll_to_item(row, ScrollStrategy::Center);
            }
            self.offset
                .update(cx, |input, cx| input.set_value(address, window, cx));
            self.error = None;
            cx.notify();
        }
    }

    fn set_byte_selection(
        &mut self,
        selection: ByteSelection,
        center: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.byte_selection = Some(selection);
        self.position_cursor(
            selection.head / ROW_BYTES,
            Some(selection.head % ROW_BYTES),
            center,
            window,
            cx,
        );
    }

    fn click_byte(
        &mut self,
        side: usize,
        display: ByteDisplay,
        offset: usize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let anchor = self
            .byte_selection
            .filter(|selection| extend && selection.side == side)
            .map_or(offset, |selection| selection.anchor);
        self.list_focus.focus(window, cx);
        self.set_byte_selection(
            ByteSelection {
                side,
                display,
                anchor,
                head: offset,
            },
            false,
            window,
            cx,
        );
    }

    fn move_byte(
        &mut self,
        step: isize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.comparison() else {
            return;
        };
        let sizes = data.sizes();
        let origin = self.byte_selection.or_else(|| {
            let head = self.selected.unwrap_or_else(|| self.viewport_row()) * ROW_BYTES
                + self.selected_byte.unwrap_or(0);
            let side = sizes.into_iter().position(|size| head < size)?;
            Some(ByteSelection {
                side,
                display: ByteDisplay::Hex,
                anchor: head,
                head,
            })
        });
        if let Some(mut selection) = origin {
            selection.head = selection
                .head
                .saturating_add_signed(step)
                .min(sizes[selection.side] - 1);
            if !extend {
                selection.anchor = selection.head;
            }
            self.set_byte_selection(selection, true, window, cx);
        }
    }

    fn copy_bytes(&self, display: Option<ByteDisplay>, cx: &mut App) {
        if let (Some(data), Some(selection)) = (self.comparison(), self.byte_selection)
            && let Some(text) = selected_bytes(data, selection, display.unwrap_or(selection.display))
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn jump_to_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.offset.read(cx).value();
        // Use the same whitespace set as the desktop address field's JS trim().
        let text = raw.trim_matches(|ch: char| {
            ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace())
        });
        let address = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text);
        // from_str_radix accepts a leading '+', but the address field takes hex digits only.
        if let Some((row, offset)) = usize::from_str_radix(address, 16)
            .ok()
            .filter(|_| !address.starts_with('+'))
            .and_then(|offset| Some((self.comparison()?.row_for_offset(offset)?, offset)))
        {
            self.select_at(row, Some(offset % ROW_BYTES), window, cx);
        } else {
            self.error = Some(
                tr!(
                    "偏移不在文件范围内。请输入十六进制地址。",
                    "Enter a hexadecimal offset within the file."
                )
                .into(),
            );
            cx.notify();
        }
    }

    fn difference(&mut self, previous: bool, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.comparison().and_then(|comparison| {
            if self.selected.is_none() && !previous {
                comparison
                    .nearest(self.viewport_row() / PAGE * PAGE, false)
                    .or_else(|| comparison.adjacent(None, false))
            } else {
                comparison.adjacent(self.selected, previous)
            }
        });
        if let Some(row) = row {
            self.select(row, window, cx);
        }
    }

    fn page(&mut self, previous: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The list clamps its scroll offset near EOF. After a jump, the
        // selected row still tells us which logical page was requested.
        let row = self.page_anchor();
        let start = row / PAGE * PAGE;
        let next = if previous {
            start.saturating_sub(PAGE)
        } else {
            start.saturating_add(PAGE)
        };
        if next != start
            && self
                .comparison()
                .is_some_and(|comparison| next < comparison.row_count())
        {
            self.select(next, window, cx);
            self.scroll.scroll_to_item_strict(next, ScrollStrategy::Top);
        }
    }

    fn page_anchor(&self) -> usize {
        let top = self.viewport_row();
        let scroll = self.scroll.0.borrow();
        if scroll.deferred_scroll_to_item.is_some() {
            return top;
        }
        let height = scroll.base_handle.bounds().size.height.as_f32();
        let offset = (-scroll.base_handle.offset().y.as_f32()).max(0.);
        let end = ((offset + height) / self.layout.row_height().as_f32()).ceil() as usize;
        self.selected
            .filter(|&row| row >= top && row < end)
            .unwrap_or(top)
    }

    fn viewport_row(&self) -> usize {
        let scroll = self.scroll.0.borrow();
        let row = scroll.deferred_scroll_to_item.as_ref().map_or_else(
            || ((-scroll.base_handle.offset().y).max(px(0.)) / self.layout.row_height()) as usize,
            |deferred| deferred.item_index,
        );
        row.min(
            self.comparison()
                .map_or(0, |comparison| comparison.row_count().saturating_sub(1)),
        )
    }

    fn update_layout(&mut self, window: &Window) {
        let scale = window.scale_factor();
        let cell = match self.cell_width {
            Some((cached_scale, cell)) if cached_scale == scale => cell,
            _ => {
                let text = window.text_system();
                let regular = font(HEX_FONT_FAMILY);
                let bold = Font {
                    weight: FontWeight::SEMIBOLD,
                    ..regular.clone()
                };
                let cell = [regular, bold]
                    .iter()
                    .map(|face| text.resolve_font(face))
                    .flat_map(|face| {
                        ['0', 'W', '·', '│'].map(|ch| text.layout_width(face, HEX_FONT_SIZE, ch))
                    })
                    .fold(px(6.), Pixels::max);
                self.cell_width = Some((scale, cell));
                cell
            }
        };
        let next = HexLayout::fit(window.viewport_size().width, cell);
        if next == self.layout {
            return;
        }
        let top = self.viewport_row();
        let anchor = self.page_anchor();
        let keep_top = {
            let scroll = self.scroll.0.borrow();
            // Respect a concurrent jump or keyboard move, which will use the
            // new item height in its own deferred scroll.
            if scroll.last_item_size.is_none() || scroll.deferred_scroll_to_item.is_some() {
                None
            } else {
                let height = scroll.base_handle.bounds().size.height;
                let capacity = (height / next.row_height()).max(1.) as usize;
                Some(top.max(anchor.saturating_sub(capacity - 1)))
            }
        };
        self.layout = next;
        if let Some(row) = keep_top {
            self.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
        }
    }
}

fn ascii_byte(byte: u8) -> char {
    match byte {
        32..=126 => byte as char,
        _ => '·',
    }
}

fn selected_bytes(
    data: &BinaryComparison,
    selection: ByteSelection,
    display: ByteDisplay,
) -> Option<String> {
    let (start, end) = selection.bounds();
    let bytes = data.byte_range(selection.side, start..=end)?;
    let chars = if display == ByteDisplay::Hex { 3 } else { 2 };
    let mut text = String::with_capacity(bytes.len() * chars);
    match display {
        ByteDisplay::Hex => append_hex(&mut text, bytes),
        ByteDisplay::Ascii => text.extend(bytes.iter().copied().map(ascii_byte)),
    }
    Some(text)
}

fn append_hex(text: &mut String, bytes: &[u8]) {
    for &byte in bytes {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push(DIGITS[(byte >> 4) as usize] as char);
        text.push(DIGITS[(byte & 15) as usize] as char);
    }
}

#[derive(Clone, Copy)]
struct StripPositions {
    // Even a full strip of multibyte placeholders uses fewer than 256 UTF-8 bytes.
    hex: [u8; ROW_BYTES + 1],
    ascii: [u8; ROW_BYTES + 1],
}

impl StripPositions {
    fn byte_at(&self, position: usize, bytes: usize) -> Option<(ByteDisplay, usize)> {
        let (display, starts) = if position < usize::from(self.ascii[0]) {
            (ByteDisplay::Hex, &self.hex)
        } else {
            (ByteDisplay::Ascii, &self.ascii)
        };
        if position >= usize::from(starts[bytes]) {
            return None;
        }
        let byte = starts[..bytes]
            .partition_point(|&start| usize::from(start) <= position)
            .checked_sub(1)?;
        Some((display, byte))
    }
}

fn byte_strip(
    bytes: &[u8],
    mask: u16,
    first: usize,
    len: usize,
    cursor: Option<usize>,
    selected: Option<(usize, usize)>,
    palette: Palette,
) -> (StyledText, StripPositions) {
    let mut line = String::with_capacity(5 * len + 4); // room for middle dots and the divider
    let mut positions = StripPositions {
        hex: [0; ROW_BYTES + 1],
        ascii: [0; ROW_BYTES + 1],
    };
    let mut highlights = Vec::new();
    let changed = HighlightStyle {
        color: Some(palette.changed.into()),
        background_color: Some(Hsla::from(palette.changed).opacity(0.16)),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let focused = Hsla::from(palette.teal).opacity(0.24);
    let end = first + len;
    let style_at = |index| {
        let modified = mask & (1u16 << index) != 0;
        if cursor == Some(index)
            || selected.is_some_and(|(start, end)| (start..=end).contains(&index))
        {
            Some(HighlightStyle {
                color: Some(
                    if modified {
                        palette.changed
                    } else {
                        palette.teal
                    }
                    .into(),
                ),
                background_color: Some(focused),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(palette.teal.into()),
                    wavy: false,
                }),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            })
        } else {
            modified.then_some(changed)
        }
    };
    for index in first..end {
        let start = line.len();
        positions.hex[index - first] = start as u8;
        match bytes.get(index) {
            Some(&byte) => {
                line.push(DIGITS[(byte >> 4) as usize] as char);
                line.push(DIGITS[(byte & 15) as usize] as char);
            }
            None if mask & (1 << index) != 0 => line.push_str("··"),
            None => line.push_str("  "),
        }
        if let Some(style) = style_at(index) {
            highlights.push((start..line.len(), style));
        }
        if index + 1 != end {
            line.push(' ');
        }
    }
    positions.hex[len] = line.len() as u8;
    line.push_str(" │ ");
    for index in first..end {
        let start = line.len();
        positions.ascii[index - first] = start as u8;
        line.push(bytes.get(index).copied().map_or(' ', ascii_byte));
        if let Some(style) = style_at(index) {
            highlights.push((start..line.len(), style));
        }
    }
    positions.ascii[len] = line.len() as u8;
    (StyledText::new(line).with_highlights(highlights), positions)
}

fn hex_column(p: Palette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .px(COLUMN_PAD)
        .border_l_1()
        .border_color(p.line)
}

fn strip_line() -> Div {
    div()
        .h(STRIP_HEIGHT)
        .flex_shrink_0()
        .line_height(STRIP_HEIGHT)
        .whitespace_nowrap()
}

#[cfg(test)]
fn measure_hex(column: Div, bounds: crate::OverviewBounds) -> Div {
    column.relative().child(
        canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {})
            .absolute()
            .inset_0(),
    )
}

fn grouped_count(value: usize) -> String {
    let mut digits = value.to_string();
    let mut end = digits.len();
    while end > 3 {
        end -= 3;
        digits.insert(end, ',');
    }
    digits
}

impl Render for HexView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let Some(data) = self.comparison.clone() else {
            return div();
        };
        self.update_layout(window);
        let layout = self.layout;
        let rows = data.row_count();
        let changed = data.changed_bytes();
        let selected = self.selected;
        let selected_byte = self.selected_byte;
        let byte_selection = self.byte_selection;
        let page = self.page_anchor() / PAGE;
        let count = &self.changed_count;
        let elapsed = data.elapsed_ms();
        let status = trf!(
            "{count} 个不同字节 · {elapsed} ms",
            "Different bytes: {count} · {elapsed} ms"
        );
        let view = cx.entity().downgrade();
        #[cfg(test)]
        let test_columns = self.test_selected_columns.clone();
        let list_focus = self.list_focus.clone();
        let content = uniform_list("hex-rows", rows, move |range, window, _| {
            range
                .filter_map(|index| {
                    let row = data.row(index)?;
                    let view = view.clone();
                    let active = selected == Some(index);
                    let cursor = selected_byte.filter(|_| active && byte_selection.is_none());
                    Some(
                        div()
                            .id(("hex-row", index))
                            .when(window.is_a11y_active(), |item| {
                                let [left, right] = row.bytes.map(|bytes| {
                                    let mut text = String::with_capacity(3 * bytes.len());
                                    append_hex(&mut text, bytes);
                                    if text.is_empty() { "—".to_owned() } else { text }
                                });
                                let offset = format!("{:08X}", row.offset);
                                let count = row.mask.count_ones();
                                item.role(Role::ListBoxOption)
                                    .aria_selected(active)
                                    .aria_label(trf!(
                                        "{offset}，左侧 {left}，右侧 {right}，{count} 个不同字节",
                                        "{offset}, Left {left}, Right {right}, different bytes: {count}"
                                    ))
                                    .when(active && list_focus.is_focused(window), |item| item.aria_active_descendant())
                            })
                            .flex()
                            .items_center()
                            .h(layout.row_height())
                            .px(OUTER_PAD)
                            .w_full()
                            .overflow_hidden()
                            .font_family(HEX_FONT_FAMILY)
                            .text_size(HEX_FONT_SIZE)
                            .border_b_1()
                            .border_color(p.line.opacity(0.55))
                            .bg(if active { p.accent_bg } else { p.paper })
                            .hover(|s| s.bg(p.bg))
                            .on_mouse_down(MouseButton::Left, {
                                let view = view.clone();
                                move |_, window, cx| {
                                    let _ = view.update(cx, |view, cx| {
                                        view.list_focus.focus(window, cx);
                                        view.select(index, window, cx);
                                    });
                                }
                            })
                            .child(
                                div()
                                    .w(OFFSET_WIDTH)
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .children(layout.strips().map(|first| {
                                        let changed = row.mask >> first
                                            & ((1u32 << layout.strip_bytes) - 1) as u16
                                            != 0;
                                        strip_line()
                                            .text_color(if changed { p.changed } else { p.muted })
                                            .children(
                                                row.bytes
                                                    .iter()
                                                    .any(|bytes| first < bytes.len())
                                                    .then(|| {
                                                        format!(
                                                            "{} {:08X}",
                                                            if changed { "±" } else { " " },
                                                            row.offset + first
                                                        )
                                                    }),
                                            )
                                    })),
                            )
                            .children(row.bytes.into_iter().enumerate().map(|(side, bytes)| {
                                let selected = byte_selection
                                    .filter(|selection| selection.side == side)
                                    .map(ByteSelection::bounds)
                                    .filter(|&(start, end)| {
                                        start < row.offset + ROW_BYTES && end >= row.offset
                                    })
                                    .map(|(start, end)| {
                                        (start.saturating_sub(row.offset), end - row.offset)
                                    });
                                let column =
                                    hex_column(p)
                                        .flex()
                                        .flex_col()
                                        .children(layout.strips().map(|first| {
                                            let (text, positions) = byte_strip(
                                                bytes,
                                                row.mask,
                                                first,
                                                layout.strip_bytes,
                                                cursor,
                                                selected,
                                                p,
                                            );
                                            let line = strip_line();
                                            let byte_count = bytes
                                                .len()
                                                .saturating_sub(first)
                                                .min(layout.strip_bytes);
                                            if byte_count == 0 {
                                                return line.child(text);
                                            }
                                            let view = view.clone();
                                            let text_layout = text.layout().clone();
                                            let start = row.offset + first;
                                            line.on_mouse_down(
                                                MouseButton::Left,
                                                move |event, window, cx| {
                                                    let Some((display, byte)) = text_layout
                                                        .index_for_position(event.position)
                                                        .ok()
                                                        .and_then(|index| {
                                                            positions.byte_at(index, byte_count)
                                                        })
                                                    else {
                                                        return;
                                                    };
                                                    cx.stop_propagation();
                                                    let _ = view.update(cx, |view, cx| {
                                                        view.click_byte(
                                                            side,
                                                            display,
                                                            start + byte,
                                                            event.modifiers.shift,
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                },
                                            )
                                            .child(text)
                                        }));
                                #[cfg(test)]
                                let column = column.when(active, |column| {
                                    measure_hex(column, test_columns[side].clone())
                                });
                                column
                            })),
                    )
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .w_full()
        .flex_1()
        .min_h_0();
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .bg(p.paper)
            .text_color(p.text)
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .font_semibold()
                            .mr_2()
                            .child(tr!("十六进制比较", "Hex comparison")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(tr!("磁盘原始字节 · 只读", "Disk bytes · Read-only")),
                    )
                    .child(
                        action("hex-prev", tr!("↑ 上一处", "↑ Previous"), changed > 0)
                            .ghost()
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.difference(true, window, cx)
                                }),
                            ),
                    )
                    .child(
                        action("hex-next", tr!("↓ 下一处", "↓ Next"), changed > 0)
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.difference(false, window, cx)
                            })),
                    )
                    .when(rows > 0, |bar| {
                        bar.child(
                            div().w(px(126.)).child(
                                Input::new(&self.offset)
                                    .with_size(ControlSize::Small)
                                    .aria_label(tr!("十六进制地址", "Hex offset")),
                            ),
                        )
                    })
                    .child(action("hex-go", tr!("跳转", "Go"), rows > 0).on_click(
                        cx.listener(|this, _, window, cx| this.jump_to_address(window, cx)),
                    )),
            )
            .children(self.error.as_ref().map(|error| {
                div()
                    .id("hex-error")
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .px_3()
                    .py_2()
                    .text_color(p.removed)
                    .child(error.clone())
            }))
            .child(
                div()
                    .flex()
                    .items_stretch()
                    .px(OUTER_PAD)
                    .bg(p.bg)
                    .border_b_1()
                    .border_color(p.line)
                    .text_xs()
                    .child(
                        div()
                            .w(OFFSET_WIDTH)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .text_color(p.muted)
                            .child(tr!("偏移", "Offset")),
                    )
                    .children(
                        self.request
                            .paths
                            .iter()
                            .zip(&self.size_labels)
                            .enumerate()
                            .map(|(index, (path, bytes))| {
                                let name = path_name(path);
                                let path: SharedString = path.to_string_lossy().into_owned().into();
                                let side = if index == 0 {
                                    tr!("左侧", "Left")
                                } else {
                                    tr!("右侧", "Right")
                                };
                                let column = hex_column(p).py_1().child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_color(p.teal)
                                                .font_semibold()
                                                .flex_shrink_0()
                                                .child(side),
                                        )
                                        .child(
                                            div()
                                                .id(("hex-title", index))
                                                .min_w_0()
                                                .flex_1()
                                                .truncate()
                                                .font_semibold()
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(path.clone()).build(window, cx)
                                                })
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .text_color(p.muted)
                                                .flex_shrink_0()
                                                .child(bytes.clone()),
                                        ),
                                );
                                #[cfg(test)]
                                let column = measure_hex(column, self.test_headers[index].clone());
                                column
                            }),
                    ),
            )
            .when(rows == 0, |body| {
                let message = tr!("两侧文件均为空。", "Both files are empty.");
                body.child(
                    div()
                        .id("hex-empty")
                        .role(Role::Status)
                        .aria_label(message)
                        .flex_1()
                        .p_5()
                        .text_color(p.muted)
                        .child(message),
                )
            })
            .when(rows > 0, |body| {
                body.child(
                    div()
                        .id("hex-list")
                        .role(Role::ListBox)
                        .key_context(LIST_CONTEXT)
                        .track_focus(&self.list_focus)
                        .aria_label(tr!("十六进制字节列表", "Hex byte list"))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .on_action(cx.listener(|this, _: &RowUp, window, cx| {
                            this.move_row(true, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &RowDown, window, cx| {
                            this.move_row(false, window, cx)
                        }))
                        .on_action(
                            cx.listener(|this, _: &FirstRow, window, cx| {
                                this.select(0, window, cx)
                            }),
                        )
                        .on_action(cx.listener(|this, _: &LastRow, window, cx| {
                            if let Some(last) = this
                                .comparison()
                                .and_then(|data| data.row_count().checked_sub(1))
                            {
                                this.select(last, window, cx);
                            }
                        }))
                        .on_action(
                            cx.listener(|this, _: &PageBack, window, cx| {
                                this.page(true, window, cx)
                            }),
                        )
                        .on_action(cx.listener(|this, _: &PageForward, window, cx| {
                            this.page(false, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &PreviousDifference, window, cx| {
                            this.difference(true, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &NextDifference, window, cx| {
                            this.difference(false, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &ByteLeft, window, cx| {
                            this.move_byte(-1, false, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &ByteRight, window, cx| {
                            this.move_byte(1, false, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &ExtendLeft, window, cx| {
                            this.move_byte(-1, true, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &ExtendRight, window, cx| {
                            this.move_byte(1, true, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &ExtendUp, window, cx| {
                            this.move_byte(-(ROW_BYTES as isize), true, window, cx)
                        }))
                        .on_action(cx.listener(|this, _: &ExtendDown, window, cx| {
                            this.move_byte(ROW_BYTES as isize, true, window, cx)
                        }))
                        .on_action(
                            cx.listener(|this, _: &CopyBytes, _, cx| this.copy_bytes(None, cx)),
                        )
                        .child(content)
                        .vertical_scrollbar(&self.scroll),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(p.line)
                    .text_xs()
                    .child(
                        div()
                            .id("hex-comparison-status")
                            .role(Role::Status)
                            .aria_label(status.clone())
                            .child(status),
                    )
                    .children(byte_selection.map(|selection| {
                        let (start, end) = selection.bounds();
                        let side = if selection.side == 0 {
                            tr!("左侧", "Left")
                        } else {
                            tr!("右侧", "Right")
                        };
                        div().text_color(p.teal).child(trf!(
                            "{side} {start:08X}–{end:08X} · {} 字节",
                            "{side} {start:08X}–{end:08X} · {} bytes",
                            end - start + 1
                        ))
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                action(
                                    "hex-copy-bytes",
                                    tr!("复制十六进制", "Copy hex"),
                                    byte_selection.is_some(),
                                )
                                .ghost()
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.copy_bytes(Some(ByteDisplay::Hex), cx),
                                )),
                            )
                            .child(
                                action(
                                    "hex-copy-ascii",
                                    tr!("复制 ASCII", "Copy ASCII"),
                                    byte_selection.is_some(),
                                )
                                .ghost()
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.copy_bytes(Some(ByteDisplay::Ascii), cx),
                                )),
                            )
                            .child(
                                action("hex-page-back", tr!("上一页", "Previous page"), page > 0)
                                    .ghost()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.page(true, window, cx)
                                    })),
                            )
                            .child(
                                action(
                                    "hex-page-next",
                                    tr!("下一页", "Next page"),
                                    (page + 1) * PAGE < rows,
                                )
                                .ghost()
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.page(false, window, cx)),
                                ),
                            ),
                    ),
            )
    }
}

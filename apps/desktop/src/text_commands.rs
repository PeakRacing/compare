use std::{ops::Range, path::PathBuf, sync::Arc};

use ccmp_service::{
    DiffResult, DocumentVersion, Eol, MergeRevision, PairSide, SyncPoint, TripleDiff,
    text_tools::{self, FilterListFormat, FilterValidationError},
};
use gpui_kit::{
    base::FocusTrapElement as _,
    component::{
        Sizable, Size as ControlSize, StyledExt,
        button::ButtonVariants,
        input::{
            Editor, EditorState, Input, InputEvent, InputState, Rope, RopeExt, Textarea,
            TextareaState,
        },
    },
    prelude::FluentBuilder,
    *,
};

use crate::{
    Busy, ComparisonRevision, Notice, PairStamp, Side, Workspace, geometry,
    search_workspace::{EditEndings, SearchScope},
    ui::{Palette, action},
};

const CHANGE_LIST_CONTEXT: &str = "NativeChangeList";
const PATCH_PAGE_BYTES: usize = 256 * 1024;
pub(super) const NAVIGATION_WIDTH: f32 = 216.;
gpui_kit::actions!(
    ccmp_change_list,
    [ListUp, ListDown, ListFirst, ListLast, EditSelectedChange]
);

pub(super) fn bind_change_list_keys(cx: &mut App) {
    let context = Some(CHANGE_LIST_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", ListUp, context),
        KeyBinding::new("down", ListDown, context),
        KeyBinding::new("home", ListFirst, context),
        KeyBinding::new("end", ListLast, context),
        KeyBinding::new("enter", EditSelectedChange, context),
    ]);
}

#[derive(Default)]
pub(super) struct TextCommands {
    navigation: Option<UniformListScrollHandle>,
    navigation_focus: Option<FocusHandle>,
    goto: Option<GotoPanel>,
    filters: Option<FiltersPanel>,
    patch: PatchPanel,
    pub(super) file_confirmation: Option<crate::file_commands::FileConfirmationFocus>,
    pub(super) trash_preview: crate::file_commands::TrashPreviewQueue,
}

impl TextCommands {
    pub(super) fn patch_focus(&self) -> Option<&FocusHandle> {
        self.patch.focus.as_ref()
    }

    pub(super) fn dismiss_goto(&mut self) -> bool {
        self.goto.take().is_some()
    }

    pub(super) fn input_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.goto
            .as_ref()
            .is_some_and(|panel| panel.has_focus(window, cx))
            || self
                .filters
                .as_ref()
                .is_some_and(|panel| panel.input.read(cx).focus_handle(cx).is_focused(window))
            || self
                .patch
                .preview
                .as_ref()
                .is_some_and(|preview| preview.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(super) fn reset_navigation(&self) {
        if let Some(scroll) = &self.navigation {
            scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
    }

    pub(super) fn scroll_to_change(&self, index: usize) {
        if let Some(scroll) = &self.navigation {
            scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }
}

struct GotoPanel {
    side: Side,
    id: u64,
    value: Entity<InputState>,
    focus: FocusHandle,
    invalid: bool,
    _input: Subscription,
}

impl GotoPanel {
    fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.value.read(cx).focus_handle(cx).is_focused(window)
    }
}

fn decimal(text: &str) -> Option<usize> {
    if text.is_empty() {
        return None;
    }
    text.bytes().try_fold(0usize, |value, byte| {
        byte.is_ascii_digit().then(|| {
            value
                .saturating_mul(10)
                .saturating_add(usize::from(byte - b'0'))
        })
    })
}

fn goto_offset(text: &Rope, cursor: usize, input: &str) -> Option<usize> {
    let input = input.trim();
    let (position, percent) = input
        .strip_suffix('%')
        .map_or((input, false), |position| (position, true));
    let (line, column) = match position.split_once(':') {
        Some((line, col)) => (line, Some(decimal(col)?)),
        None => (position, None),
    };
    let (direction, digits) = if let Some(digits) = line.strip_prefix('+') {
        (1, digits)
    } else if let Some(digits) = line.strip_prefix('-') {
        (-1, digits)
    } else {
        (0, line)
    };
    let current = text.offset_to_point(cursor).row as u128 + 1;
    let total = text.lines_len() as u128;
    let target = if line.is_empty() && !percent && column.is_some() {
        current
    } else {
        let digits = decimal(digits)? as u128;
        let distance = if percent {
            // Calculate the rounded row without floating point precision loss.
            // Like CodeMirror, a half row rounds toward the later line.
            (total * digits + if direction < 0 { 49 } else { 50 }) / 100
        } else {
            digits
        };
        match direction {
            1 => current + distance,
            -1 => current.saturating_sub(distance),
            _ => distance,
        }
    };
    let row = (target.clamp(1, total) - 1) as usize;
    let start = text.line_start_offset(row);
    let content = text.slice(start..text.line_end_offset(row));
    Some(start + content.utf16_to_byte_idx(column.unwrap_or(0).min(content.len_utf16())))
}

struct FiltersPanel {
    input: Entity<TextareaState>,
    validating: bool,
    error: Option<FilterValidationError>,
}

pub(super) fn filter_error_message(error: &FilterValidationError) -> String {
    match error {
        FilterValidationError::TooLong => tr!(
            "文本过滤规则总长度不得超过 8192 字节。",
            "Text filters can contain up to 8192 bytes."
        )
        .into(),
        FilterValidationError::TooManyRules => tr!(
            "最多使用 64 条文本过滤规则。",
            "You can use up to 64 text filters."
        )
        .into(),
        FilterValidationError::InvalidRule { index, detail } => trf!(
            "第 {index} 条规则无法编译。\n{detail}",
            "Cannot compile rule {index}.\n{detail}"
        ),
    }
}

#[derive(Default)]
struct PatchPanel {
    open: bool,
    reverse: bool,
    loading: bool,
    pending_reverse: Option<bool>,
    preview: Option<Entity<EditorState>>,
    snapshot: Option<Arc<PatchText>>,
    page: usize,
    error: Option<String>,
    focus: Option<FocusHandle>,
}

impl PatchPanel {
    fn dismiss(&mut self) {
        *self = Self {
            reverse: self.reverse,
            loading: self.loading,
            ..Self::default()
        };
    }
}

struct PatchText {
    docs: [DocumentVersion; 2],
    labels: [String; 2],
    text: String,
}

impl PatchText {
    fn page_count(&self) -> usize {
        self.text.len().div_ceil(PATCH_PAGE_BYTES)
    }

    fn page(&self, index: usize) -> &str {
        let boundary = |page: usize| {
            self.text
                .floor_char_boundary((page * PATCH_PAGE_BYTES).min(self.text.len()))
        };
        &self.text[boundary(index)..boundary(index + 1)]
    }
}

#[derive(Clone)]
enum ChangeList {
    Pair(PairStamp, Arc<DiffResult>),
    Merge(MergeRevision, Arc<TripleDiff>),
}

impl ChangeList {
    fn revision(&self) -> ComparisonRevision {
        match self {
            Self::Pair(revision, _) => ComparisonRevision::Pair(*revision),
            Self::Merge(revision, _) => ComparisonRevision::Merge(*revision),
        }
    }

    fn count(&self) -> usize {
        match self {
            Self::Pair(_, diff) => diff.chunks.len(),
            Self::Merge(_, diff) => diff.chunks.len(),
        }
    }

    fn row(&self, index: usize) -> (&'static str, u32) {
        match self {
            Self::Pair(_, diff) => (diff.chunks[index].kind, diff.chunks[index].base_start),
            Self::Merge(_, diff) => (diff.chunks[index].kind, diff.chunks[index].merged_start),
        }
    }
}

impl Workspace {
    pub(super) fn relabel_text_command_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.commands.filters {
            panel.input.update(cx, |input, cx| {
                input.set_placeholder(
                    tr!("每行一条正则表达式", "One regular expression per line"),
                    window,
                    cx,
                )
            });
        }
    }

    fn change_list(&self) -> Option<ChangeList> {
        if let Some((stamp, diff)) = &self.diff {
            return Some(ChangeList::Pair(*stamp, diff.clone()));
        }
        let (stamp, diff) = self.merge.as_ref()?.diff.as_ref()?;
        Some(ChangeList::Merge(*stamp, diff.clone()))
    }

    pub(super) fn prepare_navigation(&mut self, cx: &mut App) {
        if self.navigation_open() && self.commands.navigation.is_none() {
            self.commands.navigation = Some(UniformListScrollHandle::new());
            self.commands.navigation_focus = Some(cx.focus_handle().tab_stop(true));
            if let Some(index) = self.selected {
                self.commands.scroll_to_change(index);
            }
        }
    }

    pub(super) fn toggle_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = !self.navigation_open();
        self.window_text_options.navigation_open.set(open);
        if open {
            self.prepare_navigation(cx);
            if let Some(index) = self.selected {
                self.commands.scroll_to_change(index);
            }
            self.commands
                .navigation_focus
                .as_ref()
                .expect("navigation is prepared")
                .focus(window, cx);
        } else {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn keyboard_change(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(list) = self.change_list()
            && let Some(index) = index.filter(|&index| index < list.count())
        {
            self.select_navigation(list.revision(), index, window, cx);
        }
    }

    fn select_navigation(
        &mut self,
        revision: ComparisonRevision,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.comparison_revision() != Some(revision)
            || self
                .change_list()
                .is_none_or(|list| list.revision() != revision || index >= list.count())
            || !self.editors_committed(window, cx)
        {
            return false;
        }
        self.jump_to_change(index, window, cx);
        true
    }

    pub(super) fn render_navigation(
        &self,
        p: Palette,
        drawer: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut panel = div()
            .id("change-navigator")
            .key_context(CHANGE_LIST_CONTEXT)
            .track_focus(
                self.commands
                    .navigation_focus
                    .as_ref()
                    .expect("navigator is open"),
            )
            .aria_label(tr!("差异列表", "Differences"))
            .on_action(cx.listener(|this, _: &ListUp, window, cx| {
                let index = this.selected.map_or_else(
                    || this.change_count().saturating_sub(1),
                    |i| i.saturating_sub(1),
                );
                this.keyboard_change(Some(index), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ListDown, window, cx| {
                let index = this.selected.map_or(0, |i| i + 1);
                this.keyboard_change(Some(index), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ListFirst, window, cx| {
                this.keyboard_change(Some(0), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ListLast, window, cx| {
                this.keyboard_change(this.change_count().checked_sub(1), window, cx);
            }))
            .on_action(
                cx.listener(move |this, _: &EditSelectedChange, window, cx| {
                    if this.selected.is_some() {
                        if drawer {
                            this.toggle_navigation(window, cx);
                        } else {
                            this.focus_active(window, cx);
                        }
                    }
                }),
            )
            .flex()
            .flex_col()
            .h_full()
            .w(px(NAVIGATION_WIDTH))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(p.paper)
            .border_r_1()
            .border_color(p.line)
            .occlude()
            .when(drawer, |panel| {
                panel.absolute().left_0().top_0().bottom_0().shadow_md()
            });
        #[cfg(test)]
        {
            let bounds = self.test_layout.navigation.clone();
            panel = panel.child(
                canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            );
        }
        let count = self.change_count();
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .h(px(38.))
                .border_b_1()
                .border_color(p.line)
                .flex_shrink_0()
                .child(div().font_semibold().child(tr!("差异列表", "Differences")))
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(p.muted)
                        .child(count.to_string()),
                )
                .child(
                    action("nav-close", "×", true)
                        .ghost()
                        .accessibility_label(tr!("关闭差异列表", "Close differences"))
                        .tooltip(tr!("关闭差异列表", "Close differences"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_navigation(window, cx)),
                        ),
                ),
        );
        let Some(changes) = self.change_list().filter(|list| list.count() > 0) else {
            return panel.child(div().p_3().text_xs().text_color(p.muted).child(
                if self.calculating {
                    tr!("正在更新差异…", "Updating differences…")
                } else {
                    tr!("没有差异", "No differences")
                },
            ));
        };
        let stamp = changes.revision();
        let selected = self.selected;
        let view = cx.entity().downgrade();
        #[cfg(test)]
        let first_change = self.test_layout.first_change.clone();
        panel.child(
            uniform_list("change-list", count, move |range, _, _| {
                range
                    .map(|index| {
                        let (kind, line) = changes.row(index);
                        let (symbol, name) = match kind {
                            "insert" => ("+", tr!("新增", "Added")),
                            "delete" => ("−", tr!("缺失", "Missing")),
                            "conflict" => ("!", tr!("冲突", "Conflicts")),
                            _ => ("±", tr!("修改", "Modified")),
                        };
                        let target = view.clone();
                        let active = selected == Some(index);
                        let color = p.change(kind);
                        let row = div()
                            .flex()
                            .w_full()
                            .h(px(34.))
                            .px_1()
                            .items_center()
                            .child(
                                gpui_kit::component::button::Button::new((
                                    "change-list-row",
                                    index,
                                ))
                                .with_size(ControlSize::Small)
                                .w_full()
                                .h(px(30.))
                                .ghost()
                                .toggled(active)
                                .when(active, |row| {
                                    row.bg(p.accent_bg)
                                        .border_l_2()
                                        .border_color(p.accent_border)
                                })
                                .accessibility_label(trf!(
                                    "第 {} 段，{name}，第 {} 行",
                                    "Change {}, {name}, line {}",
                                    index + 1,
                                    line + 1
                                ))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .w_5()
                                                .h_5()
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_sm()
                                                .bg(color.opacity(0.14))
                                                .text_color(color)
                                                .font_semibold()
                                                .child(symbol),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(p.text)
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(p.muted)
                                                .child(format!("L{}", line + 1)),
                                        ),
                                )
                                .on_click(move |_, window, cx| {
                                    let _ = target.update(cx, |this, cx| {
                                        if this.select_navigation(stamp, index, window, cx)
                                            && drawer
                                        {
                                            this.toggle_navigation(window, cx);
                                        } else if let Some(focus) = &this.commands.navigation_focus
                                        {
                                            focus.focus(window, cx);
                                        }
                                    });
                                }),
                            );
                        #[cfg(test)]
                        let row = if index == 0 {
                            let bounds = first_change.clone();
                            row.relative().child(
                                canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {})
                                    .absolute()
                                    .inset_0(),
                            )
                        } else {
                            row
                        };
                        row
                    })
                    .collect::<Vec<_>>()
            })
            .flex_1()
            .min_h_0()
            .track_scroll(
                self.commands
                    .navigation
                    .as_ref()
                    .expect("navigator is open"),
            ),
        )
    }

    pub(super) fn open_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let side = match self.focused_search(window, cx) {
            Some(SearchScope::Pane(side)) => side,
            _ => self.command_side(window, cx),
        };
        self.active = side;
        let pane = self.pane(side);
        let Some(id) = pane.doc.as_ref().map(|doc| doc.doc_id) else {
            return;
        };
        if let Some(panel) = &self.commands.goto
            && panel.id == id
        {
            panel.value.update(cx, |input, cx| {
                input.focus(window, cx);
                input.set_selected_range(0..input.text().len(), cx);
            });
            return;
        }
        let editor = pane.editor.read(cx);
        let line = editor.text().offset_to_point(editor.cursor()).row + 1;
        self.cancel_search_navigation(cx);
        let value = cx.new(|cx| InputState::new(window, cx).default_value(line.to_string()));
        let subscription =
            cx.subscribe_in(&value, window, |view, field, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(panel) = &mut view.commands.goto
                    && panel.value == *field
                    && std::mem::take(&mut panel.invalid)
                {
                    cx.notify();
                }
            });
        value.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..input.text().len(), cx);
        });
        self.commands.goto = Some(GotoPanel {
            side,
            id,
            value,
            focus: cx.focus_handle(),
            invalid: false,
            _input: subscription,
        });
        cx.notify();
    }

    pub(super) fn submit_focused_goto(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .commands
            .goto
            .as_ref()
            .is_some_and(|panel| panel.value.read(cx).focus_handle(cx).is_focused(window))
        {
            return false;
        }
        self.goto_line(window, cx);
        true
    }

    fn goto_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.commands.goto else {
            return;
        };
        let side = panel.side;
        let id = panel.id;
        let pane = self.pane(side);
        if pane.doc.as_ref().is_some_and(|doc| doc.doc_id == id) {
            let editor = pane.editor.read(cx);
            let value = panel.value.read(cx).value();
            let Some(offset) = goto_offset(editor.text(), editor.cursor(), &value) else {
                self.commands.goto.as_mut().unwrap().invalid = true;
                cx.notify();
                return;
            };
            if !self.show_text_location(side, offset..offset, true, window, cx) {
                return;
            }
        }
        self.commands.dismiss_goto();
        cx.notify();
    }

    fn cancel_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.commands.goto.take() else {
            return false;
        };
        if self
            .pane(panel.side)
            .doc
            .as_ref()
            .is_some_and(|doc| doc.doc_id == panel.id)
        {
            self.active = panel.side;
        }
        self.focus_active(window, cx);
        cx.notify();
        true
    }

    pub(super) fn show_text_location(
        &mut self,
        side: Side,
        range: Range<usize>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = self.pane(side);
        let Some(version) = pane.doc.as_ref().map(DocumentVersion::from) else {
            return false;
        };
        if !self.visible
            || geometry::composing(&pane.editor, window, cx)
            || !pane.text_is_committed(cx)
        {
            return false;
        }
        self.reset_occurrences(None);
        let pane = &mut self.panes[side.index()];
        pane.cursors.mark(false);
        let x = pane.editor.update(cx, |editor, cx| {
            geometry::center_selection(editor, range.clone(), cx);
            if focus {
                editor.focus(window, cx);
            }
            editor.scroll_offset().x
        });
        self.active = side;
        self.reveal_projected_location(side, range.start, window, cx);
        self.queue_frame(window, cx);
        if !self.display.wrap {
            // Wait for shaping of the newly visible line; frame callbacks
            // themselves run before layout, so read it on the following frame.
            cx.on_next_frame(window, move |_, window, cx| {
                let weak = cx.weak_entity();
                window.on_next_frame(move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if !view.visible || view.active != side || view.display.wrap {
                            return;
                        }
                        let pane = view.pane(side);
                        let editor = pane.editor.read(cx);
                        if editor.selected_range() != range
                            || editor.scroll_offset().x != x
                            || (focus && !editor.focus_handle(cx).is_focused(window))
                            || pane.doc.as_ref().map(DocumentVersion::from) != Some(version)
                            || !pane.text_is_committed(cx)
                        {
                            return;
                        }
                        pane.editor.update(cx, |editor, cx| {
                            geometry::reveal_column(editor, range.start, cx);
                        });
                    });
                });
            });
        }
        true
    }

    pub(super) fn render_goto(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let panel = self.commands.goto.as_ref()?;
        Some(
            div()
                .track_focus(&panel.focus)
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().font_semibold().child(trf!(
                    "转到行 · {}",
                    "Go to line · {}",
                    self.side_label(panel.side)
                )))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&panel.value)
                                    .with_size(ControlSize::Small)
                                    .aria_label(tr!("行号或位置", "Line number or position")),
                            ),
                        )
                        .child(
                            action("goto-line", tr!("转到", "Go"), true)
                                .primary()
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.goto_line(window, cx)),
                                ),
                        )
                        .child(
                            action("goto-cancel", tr!("取消", "Cancel"), true)
                                .ghost()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_goto(window, cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if panel.invalid { p.removed } else { p.muted })
                        .child(if panel.invalid {
                            tr!(
                                "格式不正确。示例：42:5、+5、50%",
                                "Invalid position. Try 42:5, +5 or 50%."
                            )
                        } else {
                            tr!(
                                "示例：42:5、+5、50%（列从 0 起）",
                                "Examples: 42:5, +5, 50% (column starts at 0)"
                            )
                        }),
                ),
        )
    }

    fn patch_matches(&self, patch: &PatchText) -> bool {
        Side::ALL
            .into_iter()
            .zip(patch.docs.iter().zip(&patch.labels))
            .all(|(side, (version, label))| {
                let pane = self.pane(side);
                !pane.desynced
                    && pane.doc.as_ref().is_some_and(|doc| {
                        DocumentVersion::from(doc) == *version && &doc.path == label
                    })
            })
    }

    pub(super) fn open_patch(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.merge.is_some() || self.busy.is_some() || !self.editors_committed(window, cx) {
            return;
        }
        let [Some(left), Some(right)] = Side::ALL.map(|side| self.pane(side).doc.as_ref()) else {
            return;
        };
        let docs = [left, right].map(DocumentVersion::from);
        let labels = [left.path.clone(), right.path.clone()];
        let patch = &mut self.commands.patch;
        let reopening = !patch.open;
        patch.open = true;
        let focus = patch.focus.get_or_insert_with(|| cx.focus_handle());
        if self.visible {
            focus.focus(window, cx);
        }
        if patch.loading {
            if reopening || patch.pending_reverse.is_some() || patch.reverse != reverse {
                patch.pending_reverse = Some(reverse);
            }
            cx.notify();
            return;
        }
        patch.reverse = reverse;
        patch.loading = true;
        patch.error = None;
        patch.snapshot = None;
        patch.page = 0;
        let state = self.state.clone();
        let work = cx.background_spawn(async move {
            let text = text_tools::unified_patch(
                &state,
                docs.map(|doc| doc.id),
                Some(docs.map(|doc| doc.version)),
                labels.each_ref().map(String::as_str),
                reverse,
                3,
            )?;
            Ok::<_, String>(Arc::new(PatchText { docs, labels, text }))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.commands.patch.loading = false;
                if !this.commands.patch.open {
                    return;
                }
                if let Some(reverse) = this.commands.patch.pending_reverse.take() {
                    this.open_patch(reverse, window, cx);
                    return;
                }
                match result {
                    Ok(snapshot) if this.patch_matches(&snapshot) => {
                        let preview = this.commands.patch.preview.get_or_insert_with(|| {
                            cx.new(|cx| {
                                let mut editor = EditorState::new(window, cx).line_number(false);
                                editor.set_indent_guides(false, window, cx);
                                editor.set_soft_wrap(false, window, cx);
                                editor.set_readonly(true, cx);
                                editor
                            })
                        });
                        preview.update(cx, |editor, cx| {
                            editor.set_value(snapshot.page(0), window, cx)
                        });
                        this.commands.patch.snapshot = Some(snapshot);
                    }
                    Ok(_) => {
                        this.commands.patch.error = Some(
                            tr!(
                                "生成期间文档已变化，请更新补丁。",
                                "A document changed while generating the patch. Refresh the patch."
                            )
                            .into(),
                        )
                    }
                    Err(error) => this.commands.patch.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_current_patch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_patch(self.commands.patch.reverse, window, cx);
    }

    fn show_patch_page(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        let patch = &self.commands.patch;
        let (Some(snapshot), Some(preview)) = (&patch.snapshot, &patch.preview) else {
            return;
        };
        if !patch.open
            || page == patch.page
            || page >= snapshot.page_count()
            || !self.patch_matches(snapshot)
        {
            return;
        }
        preview.update(cx, |editor, cx| {
            editor.set_value(snapshot.page(page), window, cx)
        });
        self.commands.patch.page = page;
        cx.notify();
    }

    fn copy_patch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(patch) = self
            .commands
            .patch
            .snapshot
            .as_ref()
            .filter(|patch| !patch.text.is_empty())
        else {
            return;
        };
        if self.busy.is_some() || !self.patch_matches(patch) || !self.editors_committed(window, cx)
        {
            return;
        }
        let error = if cfg!(windows) && patch.text.contains('\0') {
            Some(tr!(
                "补丁含 NUL 字符。请保存补丁文件以保留完整内容。",
                "The patch contains NUL characters. Save it to a file to keep the full contents."
            ))
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(patch.text.clone()));
            let copied = cx.read_from_clipboard().and_then(|item| item.text());
            (copied.as_deref() != Some(patch.text.as_str())).then(|| {
                tr!(
                    "剪贴板未收到完整补丁。可以重试复制或保存补丁文件。",
                    "The clipboard did not retain the full patch. Try copying again or save it to a file."
                )
            })
        };
        self.commands.patch.error = error.map(str::to_owned);
        if error.is_none() {
            self.set_notice(
                Notice::Info(tr!("补丁已复制。", "Patch copied.").into()),
                cx,
            );
        } else {
            cx.notify();
        }
    }

    fn save_patch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(patch) = self
            .commands
            .patch
            .snapshot
            .as_ref()
            .filter(|patch| !patch.text.is_empty())
            .cloned()
        else {
            return;
        };
        if self.busy.is_some() || !self.patch_matches(&patch) || !self.editors_committed(window, cx)
        {
            return;
        }
        let picker = crate::path_picker::ExportFormat::Patch.pick_destination(window, cx);
        self.busy = Some(Busy::Picker);
        cx.spawn_in(window, async move |this, cx| {
            let result = picker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(Some(path)) if this.patch_matches(&patch) => {
                        this.write_patch(patch, path, window, cx)
                    }
                    Ok(Some(_)) => this.fail(
                        tr!(
                            "文档已变化，请更新补丁再保存。",
                            "A document changed. Refresh the patch before saving."
                        ),
                        cx,
                    ),
                    Err(error) => this.fail(error, cx),
                    Ok(None) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn write_patch(
        &mut self,
        patch: Arc<PatchText>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() || !self.patch_matches(&patch) || !self.editors_committed(window, cx)
        {
            return;
        }
        self.busy = Some(Busy::Saving);
        let state = self.state.clone();
        let work = cx.background_spawn(async move {
            state
                .write_export_protecting(&path, patch.text.as_bytes(), &patch.labels)
                .map(|()| path)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.busy = None;
                match result {
                    Ok(path) => this.set_notice(
                        Notice::Info(trf!("补丁已保存：{}", "Patch saved: {}", path.display())),
                        cx,
                    ),
                    Err(error) => this.fail(error, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_patch(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let patch = &self.commands.patch;
        if !patch.open {
            return None;
        }
        let valid = patch
            .snapshot
            .as_ref()
            .filter(|snapshot| self.patch_matches(snapshot));
        let page = patch.page;
        let pages = valid.map_or(0, |snapshot| snapshot.page_count());
        let actions =
            self.busy.is_none() && valid.is_some_and(|snapshot| !snapshot.text.is_empty());
        Some(
            div()
                .id("patch-preview")
                .absolute()
                .inset_0()
                .p_3()
                .bg(Hsla::from(p.text).opacity(0.14))
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_text_tools(window, cx);
                }))
                .child(
                    div()
                        .id("patch-content")
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .h_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .bg(p.paper)
                        .rounded_md()
                        .border_1()
                        .border_color(p.line)
                        .shadow_md()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(p.line)
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .flex_1()
                                        .font_semibold()
                                        .child(tr!("统一补丁", "Unified patch")),
                                )
                                .child(
                                    action(
                                        "patch-reverse",
                                        if patch.reverse {
                                            tr!("右 → 左", "Right → Left")
                                        } else {
                                            tr!("左 → 右", "Left → Right")
                                        },
                                        !patch.loading,
                                    )
                                    .ghost()
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.open_patch(
                                                !this.commands.patch.reverse,
                                                window,
                                                cx,
                                            )
                                        },
                                    )),
                                )
                                .child(
                                    action("patch-update", tr!("更新", "Update"), !patch.loading)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_patch(this.commands.patch.reverse, window, cx)
                                        })),
                                )
                                .child(
                                    action("patch-copy", tr!("复制", "Copy"), actions)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.copy_patch(window, cx)
                                        })),
                                )
                                .child(
                                    action("patch-save", tr!("保存补丁…", "Save patch…"), actions)
                                        .primary()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_patch(window, cx)
                                        })),
                                )
                                .child(
                                    action("patch-close", "×", true)
                                        .ghost()
                                        .accessibility_id(tr!("关闭补丁", "Close patch"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_text_tools(window, cx);
                                        })),
                                ),
                        )
                        .children(patch.error.iter().filter(|_| valid.is_some()).map(|error| {
                            div()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(p.line)
                                .text_color(p.removed)
                                .child(error.clone())
                        }))
                        .children((pages > 1).then(|| {
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_2()
                                .px_3()
                                .py_1()
                                .border_b_1()
                                .border_color(p.line)
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(p.muted)
                                .child(trf!("第 {} / {pages} 页", "Page {} of {pages}", page + 1))
                                .child(
                                    action(
                                        "patch-previous-page",
                                        tr!("上一页", "Previous page"),
                                        page > 0,
                                    )
                                    .ghost()
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            if let Some(previous) = page.checked_sub(1) {
                                                this.show_patch_page(previous, window, cx);
                                            }
                                        },
                                    )),
                                )
                                .child(
                                    action(
                                        "patch-next-page",
                                        tr!("下一页", "Next page"),
                                        page + 1 < pages,
                                    )
                                    .ghost()
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.show_patch_page(page + 1, window, cx);
                                        },
                                    )),
                                )
                        }))
                        .child(
                            if valid.is_some_and(|snapshot| !snapshot.text.is_empty())
                                && patch.preview.is_some()
                            {
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .child(
                                        Editor::new(patch.preview.as_ref().unwrap())
                                            .readonly(true)
                                            .bordered(false)
                                            .aria_label(tr!(
                                                "统一补丁预览",
                                                "Unified patch preview"
                                            ))
                                            .h(relative(1.))
                                            .font_family("Consolas")
                                            .text_size(px(12.)),
                                    )
                                    .into_any_element()
                            } else {
                                let message = if patch.loading {
                                    tr!("正在生成补丁…", "Generating patch…")
                                } else if patch.snapshot.is_some() && valid.is_none() {
                                    tr!(
                                        "文档已变化，请更新补丁。",
                                        "A document changed. Refresh the patch."
                                    )
                                } else {
                                    patch.error.as_deref().unwrap_or(tr!(
                                        "两份文本相同，没有补丁。",
                                        "The texts are identical. There is no patch."
                                    ))
                                };
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .p_4()
                                    .text_color(p.muted)
                                    .child(message.to_owned())
                                    .into_any_element()
                            },
                        ),
                )
                .focus_trap("patch-dialog-focus", patch.focus.as_ref().unwrap()),
        )
    }

    pub(super) fn close_text_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dismiss_file_confirmation(window, cx) {
            return true;
        }
        if self.commands.trash_preview.cancel() {
            return true;
        }
        if self.commands.patch.open {
            self.commands.patch.dismiss();
        } else if self
            .commands
            .goto
            .as_ref()
            .is_some_and(|panel| panel.has_focus(window, cx))
        {
            return self.cancel_goto(window, cx);
        } else if self.close_search(window, cx) || self.cancel_goto(window, cx) {
            return true;
        } else if self.commands.filters.take().is_some() {
        } else if self.navigation_open() {
            self.window_text_options.navigation_open.set(false);
        } else if self.notice.take().is_some() {
        } else {
            return false;
        }
        self.focus_active(window, cx);
        cx.notify();
        true
    }

    pub(super) fn rules_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rules.generation = self.rules.generation.wrapping_add(1);
        self.refresh_diff(false, window, cx);
    }

    pub(super) fn open_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commands.filters.take().is_none() {
            let value = self.rules.filters.join("\n");
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 4)
                    .default_value(value)
                    .placeholder(tr!("每行一条正则表达式", "One regular expression per line"))
            });
            input.update(cx, |input, cx| input.focus(window, cx));
            self.commands.filters = Some(FiltersPanel {
                input,
                validating: false,
                error: None,
            });
        }
        cx.notify();
    }

    fn apply_filters(
        &mut self,
        format: FilterListFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(filters) = self
            .commands
            .filters
            .as_mut()
            .filter(|filters| !filters.validating)
        else {
            return;
        };
        let draft = filters.input.read(cx).value();
        let text = draft.clone();
        filters.validating = true;
        filters.error = None;
        let input = filters.input.clone();
        let work = cx.background_spawn(async move { text_tools::validated_filters(&text, format) });
        cx.spawn_in(window, async move |this, cx| {
            let rules = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(panel) = this
                    .commands
                    .filters
                    .as_mut()
                    .filter(|panel| panel.input == input)
                else {
                    return;
                };
                panel.validating = false;
                if input.read(cx).value() != draft {
                    cx.notify();
                    return;
                }
                match rules {
                    Ok(rules) => {
                        this.commands.filters = None;
                        if this.rules.filters.as_ref() != rules.as_slice() {
                            this.rules.filters = rules.into();
                            this.rules_changed(window, cx);
                            this.publish_compare(cx);
                        }
                        this.focus_active(window, cx);
                        cx.notify();
                    }
                    Err(error) => {
                        panel.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_filters(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let filters = self.commands.filters.as_ref()?;
        let commas = action(
            "filter-apply-commas",
            tr!("按逗号应用", "Apply comma-separated"),
            !filters.validating,
        )
        .ghost()
        .on_click(cx.listener(|this, _, window, cx| {
            this.apply_filters(FilterListFormat::Commas, window, cx)
        }));
        #[cfg(test)]
        let commas =
            crate::ui::measure_control(commas, self.test_layout.filter_apply_commas.clone());
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py_2()
                .bg(p.inset)
                .flex_shrink_0()
                .child(div().text_xs().child(tr!(
                    "比较时忽略匹配的文本 · 每行一条正则表达式",
                    "Ignore matching text in the comparison · One regular expression per line"
                )))
                .child(Textarea::new(&filters.input).disabled(filters.validating))
                .children(filters.error.as_ref().map(|error| {
                    div()
                        .text_xs()
                        .text_color(p.removed)
                        .child(filter_error_message(error))
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap_1()
                        .child(commas)
                        .child(
                            action("filter-apply", tr!("应用", "Apply"), !filters.validating)
                                .primary()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.apply_filters(FilterListFormat::Lines, window, cx)
                                })),
                        )
                        .child(
                            action("filter-cancel", tr!("取消", "Cancel"), true)
                                .ghost()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.commands.filters = None;
                                    this.focus_active(window, cx);
                                    cx.notify();
                                })),
                        ),
                ),
        )
    }

    pub(super) fn add_sync_point(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((stamp, diff)) = &self.diff else {
            return;
        };
        if self.revision() != Some(*stamp) || !self.editors_committed(window, cx) {
            return;
        }
        let from = self.active.pair_side();
        let row = self.cursor_line(cx).0;
        let mapped = diff.map_display_line(from, f64::from(row)).round().max(0.) as u32;
        let max = self
            .pane(self.active.other())
            .doc
            .as_ref()
            .unwrap()
            .line_count
            .saturating_sub(1);
        let mapped = mapped.min(max);
        let point = match from {
            PairSide::Left => SyncPoint {
                base: row,
                target: mapped,
            },
            PairSide::Right => SyncPoint {
                base: mapped,
                target: row,
            },
        };
        if point.base == 0
            || point.target == 0
            || self.rules.points.iter().any(|old| {
                old.base == point.base
                    || old.target == point.target
                    || (old.base < point.base) != (old.target < point.target)
            })
        {
            self.fail(tr!("同步点需位于首行之后，并与已有同步点保持同序。", "Sync points must follow the first line and stay in the same order on both sides."), cx);
            return;
        }
        let mut points = self.rules.points.to_vec();
        points.push(point);
        points.sort_unstable_by_key(|point| point.base);
        self.rules.points = points.into();
        self.rules_changed(window, cx);
        self.set_notice(
            Notice::Info(trf!(
                "同步点：第 {} 行 ↔ 第 {} 行",
                "Sync point: line {} ↔ line {}",
                point.base + 1,
                point.target + 1
            )),
            cx,
        );
    }

    pub(super) fn swap_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.revision().is_none() || !self.editors_committed(window, cx) {
            return;
        }
        self.reset_occurrences(None);
        self.alignment.reset_scroll();
        self.panes.swap(0, 1);
        self.labels.swap(0, 1);
        self.active = self.active.other();
        if let Some(goto) = &mut self.commands.goto {
            goto.side = goto.side.other();
        }
        self.rules.points = self
            .rules
            .points
            .iter()
            .map(|point| SyncPoint {
                base: point.target,
                target: point.base,
            })
            .collect();
        self.swap_search_scope(window, cx);
        self.scroll_sync.rebase_after_layout();
        self.refresh_diff(true, window, cx);
        self.focus_active(window, cx);
        self.set_notice(
            Notice::Info(tr!("左右栏已交换。", "Left and right panes swapped.").into()),
            cx,
        );
    }

    pub(super) fn set_line_endings(
        &mut self,
        side: Side,
        eol: Eol,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        let Some(version) = pane.doc.as_ref().map(DocumentVersion::from) else {
            return;
        };
        if self.busy.is_some()
            || pane.readonly()
            || super::geometry::composing(&pane.editor, window, cx)
            || !pane.text_is_committed(cx)
        {
            return;
        }
        match self
            .state
            .with_doc(version.id, |doc| doc.set_endings(eol, version.version))
        {
            Ok(meta) if meta.version == version.version => {}
            Ok(meta) => {
                let pane = &mut self.panes[side.index()];
                pane.edit_endings = EditEndings::default();
                pane.doc = Some(meta);
                self.refresh_diff(false, window, cx);
                self.search_document_changed(Some(side), window, cx);
            }
            Err(error) => self.fail(error, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Arc, time::Duration};

    use crate::{ComparisonRevision, Notice, Side, workspace_tests::Harness};
    use gpui_kit::{ClipboardItem, Focusable, TestAppContext};

    #[gpui_test_core::test]
    fn choosing_current_eol_preserves_navigation_and_converting_it_preserves_encoding(
        cx: &mut TestAppContext,
    ) {
        let encoded = |text: &str| -> Vec<u8> {
            std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect()
        };
        let left = encoded("甲\r\n旧🧪\r\n尾");
        let right = encoded("甲\r\n新🧪\r\n尾");
        let h = Harness::open(cx, &left, &right);
        h.update(cx, |view, window, cx| {
            view.navigate(true, window, cx);
            assert_eq!(view.selected, Some(0));
            let diff = view.diff.as_ref().unwrap().1.clone();
            view.set_line_endings(Side::Left, super::Eol::CrLf, window, cx);
            assert_eq!(view.selected, Some(0));
            assert!(Arc::ptr_eq(&view.diff.as_ref().unwrap().1, &diff));
            assert!(!view.has_unsaved(cx));
            view.set_line_endings(Side::Left, super::Eol::Cr, window, cx);
            assert!(view.pane(Side::Left).dirty(cx));
            assert!(view.save_all(window, cx));
        });
        h.frame(cx);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), encoded("甲\r旧🧪\r尾"));
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right);
    }

    #[gpui_test_core::test]
    fn applying_a_comma_list_keeps_the_original_last_line_copy_range(cx: &mut TestAppContext) {
        let left = "stamp=123\nheader\n123";
        let right = "stamp=456\nheader\nkeep me";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            view.open_filters(window, cx);
            let input = &view.commands.filters.as_ref().unwrap().input;
            input.update(cx, |input, cx| {
                input.set_value("^stamp=[0-9]+$, ^[0-9]+$", window, cx);
            });
        });
        h.frame(cx);
        let button = h.update(cx, |view, _, _| {
            let bounds = view.test_layout.filter_apply_commas.get();
            assert!(bounds.size.width > gpui_kit::px(0.));
            bounds.center()
        });
        h.visual(cx)
            .simulate_click(button, gpui_kit::Modifiers::default());
        h.frame(cx);
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert!(view.commands.filters.is_none());
            assert_eq!(view.rules.filters.as_ref(), ["^stamp=[0-9]+$", "^[0-9]+$"]);
            let (stamp, diff) = view.diff.as_ref().unwrap();
            let [change] = diff.chunks.as_slice() else {
                panic!("expected only the last line to differ");
            };
            assert_eq!(change.kind, "replace");
            assert_eq!(change.base_start..change.base_end, 2..3);
            assert_eq!(change.target_start..change.target_end, 2..3);
            view.copy(*stamp, 0, Side::Right, window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, "stamp=123\nheader\nkeep me");
        h.assert_text(cx, Side::Right, right);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, left);
    }

    #[test]
    fn goto_position_uses_codemirror_rows_and_utf16_columns() {
        let text = super::Rope::from("one\n甲🧪Z\nthree\nfour\nlast");
        let cursor = "one\n甲".len();
        for (value, prefix) in [
            ("2", "one\n"),
            ("2:3", "one\n甲🧪"),
            ("2:2", "one\n甲"), // A column inside 🧪 snaps to its start.
            (":99", "one\n甲🧪Z"),
            ("+2:2", "one\n甲🧪Z\nthree\nfo"),
            (" -1:1 ", "o"),
            ("50%", "one\n甲🧪Z\n"),
            ("+10%", "one\n甲🧪Z\n"),
            ("-10%", "one\n"),
            ("-40%", ""),
            ("0%", ""),
            ("100:99", "one\n甲🧪Z\nthree\nfour\nlast"),
            (
                "999999999999999999999999999999999999999%",
                "one\n甲🧪Z\nthree\nfour\n",
            ),
        ] {
            assert_eq!(
                super::goto_offset(&text, cursor, value),
                Some(prefix.len()),
                "{value}"
            );
        }
        for invalid in [
            "", "+", "%", "-%", "1:", "1:-2", "1.5", "1::3", "50%:2", "3 2",
        ] {
            assert_eq!(
                super::goto_offset(&text, cursor, invalid),
                None,
                "{invalid}"
            );
        }
        assert_eq!(super::goto_offset(&super::Rope::new(), 0, "9:20"), Some(0));
    }

    #[gpui_test_core::test]
    fn goto_reveals_far_unicode_column_in_wrapped_and_unwrapped_panes(cx: &mut TestAppContext) {
        use gpui_kit::{Focusable, px};

        let lead = "按行导航\n".repeat(150);
        let middle = "A".repeat(1_200);
        let tail = "\nlast\n".repeat(100);
        let text = format!("{lead}{middle}甲🧪目标{tail}");
        let prefix = format!("{lead}{middle}甲🧪");
        let h = Harness::open(cx, text.as_bytes(), text.as_bytes());
        let key = if cfg!(target_os = "macos") {
            "cmd-alt-g"
        } else {
            "ctrl-alt-g"
        };
        for wrap in [false, true] {
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.wrap = wrap;
                view.apply_display(display, window, cx);
                if view.sync_scroll() {
                    view.toggle_scroll_sync(cx);
                }
                view.active = Side::Left;
                let pane = view.pane(Side::Left);
                pane.editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(0..lead.len(), false, cx);
                    editor.set_scroll_offset(Default::default(), cx);
                    editor.focus(window, cx);
                });
            });
            h.press(cx, key);
            h.update(cx, |view, _, cx| {
                assert_eq!(
                    view.commands.goto.as_ref().unwrap().value.read(cx).value(),
                    "151"
                );
            });
            let set_input = |cx: &mut TestAppContext, text| {
                h.update(cx, |view, window, cx| {
                    view.commands
                        .goto
                        .as_ref()
                        .unwrap()
                        .value
                        .update(cx, |input, cx| {
                            input.set_value(text, window, cx);
                            input.focus(window, cx);
                            assert_eq!(input.value(), text);
                        });
                });
            };
            set_input(cx, "151:1203!");
            h.press(cx, "enter");
            h.update(cx, |view, window, cx| {
                let panel = view.commands.goto.as_ref().unwrap();
                assert!(
                    panel.invalid,
                    "wrap={wrap}, field={:?}, focused={:?}",
                    panel.value.read(cx).value(),
                    panel.value.read(cx).focus_handle(cx).is_focused(window),
                );
                assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), lead.len());
                assert!(view.pane(Side::Left).text_is_committed(cx));
            });
            set_input(cx, ":1203");
            h.press(cx, "enter");
            for _ in 0..4 {
                h.frame(cx);
            }
            h.update(cx, |view, window, cx| {
                assert!(view.commands.goto.is_none());
                let pane = view.pane(Side::Left);
                let editor = pane.editor.read(cx);
                let cursor = prefix.len();
                assert!(editor.focus_handle(cx).is_focused(window));
                assert_eq!(editor.selected_range(), cursor..cursor);
                assert!(editor.scroll_offset().y < px(0.));
                assert_eq!(editor.scroll_offset().x < px(0.), !wrap);
                let viewport = editor.input_bounds();
                let caret = editor
                    .range_to_bounds(&(cursor..cursor))
                    .expect("visible caret");
                assert!(
                    viewport.contains(&caret.center()),
                    "{wrap}: {viewport:?} vs {caret:?}"
                );
                assert!(!view.has_unsaved(cx));
            });
        }
    }

    #[gpui_test_core::test]
    fn goto_centers_the_actual_aligned_row_after_a_long_insertion(cx: &mut TestAppContext) {
        use gpui_kit::{Focusable, px};

        let lines: Vec<_> = (0..320).map(|n| format!("行 {n:03} 🧪\n")).collect();
        let left = lines.concat();
        let inserted: String = (0..220).map(|n| format!("Inserted {n}\n")).collect();
        let right = [lines[..150].concat(), inserted, lines[150..].concat()].concat();
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.align_changes = true;
            display.wrap = false;
            view.apply_display(display, window, cx);
        });
        for _ in 0..5 {
            h.frame(cx);
        }
        let before = h.update(cx, |view, _, _| {
            view.alignment.measured_viewport(Side::Left).unwrap()
        });
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-alt-g"
            } else {
                "ctrl-alt-g"
            },
        );
        h.update(cx, |view, window, cx| {
            let panel = view.commands.goto.as_ref().unwrap();
            assert_eq!(
                view.alignment.measured_viewport(Side::Left).unwrap().bounds,
                before.bounds
            );
            assert!(view.test_layout.goto_tool.get().size.width > px(250.));
            panel
                .value
                .update(cx, |input, cx| input.set_value("201:2", window, cx));
        });
        h.press(cx, "enter");
        for _ in 0..5 {
            h.frame(cx);
        }
        h.update(cx, |view, window, cx| {
            assert!(view.commands.goto.is_none());
            let rows = view.projected_rows(cx).unwrap();
            let row = rows.visual(Side::Left.index(), 200).unwrap();
            assert_eq!(row, 420);
            let viewport = view.alignment.measured_viewport(Side::Left).unwrap();
            assert!((viewport.top + viewport.page() / 2. - row as f64 - 0.5).abs() < 0.1);
            assert_eq!(
                viewport.top,
                view.alignment.measured_viewport(Side::Right).unwrap().top
            );
            let editor = view.pane(Side::Left).editor.read(cx);
            let cursor = lines[..200].iter().map(String::len).sum::<usize>() + "行 ".len();
            assert_eq!(editor.selected_range(), cursor..cursor);
            assert!(editor.focus_handle(cx).is_focused(window));
            assert!(!view.has_unsaved(cx));
        });
    }

    #[gpui_test_core::test]
    fn change_list_keys_move_between_chunks_then_return_to_the_editor(cx: &mut TestAppContext) {
        let h = Harness::open(
            cx,
            b"root\nleft\nmid\nold\ntail\n",
            b"root\nright\nmid\nnew\ntail\n",
        );
        h.update(cx, |view, window, cx| view.toggle_navigation(window, cx));
        for (key, selected) in [("end", 1), ("up", 0), ("down", 1), ("home", 0)] {
            h.press(cx, key);
            h.update(cx, |view, window, cx| {
                assert_eq!(view.selected, Some(selected));
                assert!(
                    view.commands
                        .navigation_focus
                        .as_ref()
                        .unwrap()
                        .is_focused(window)
                );
                assert!(!view.has_unsaved(cx));
            });
        }
        h.press(cx, "enter");
        h.update(cx, |view, window, _| {
            assert!(
                !view
                    .commands
                    .navigation_focus
                    .as_ref()
                    .unwrap()
                    .is_focused(window)
            );
            assert!(!view.navigation_open());
        });
        h.resize(cx, 1280., 700.);
        h.update(cx, |view, window, cx| {
            assert_eq!(window.viewport_size().width, gpui_kit::px(1280.));
            view.toggle_navigation(window, cx);
        });
        h.press(cx, "enter");
        h.update(cx, |view, window, cx| {
            assert!(view.navigation_open());
            use gpui_kit::Focusable;
            assert!(
                view.pane(view.active)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        h.press(cx, "escape");
        h.update(cx, |view, _, _| assert!(!view.navigation_open()));
    }

    #[gpui_test_core::test]
    fn sync_points_mark_both_editors_without_changing_text_or_dirty_state(cx: &mut TestAppContext) {
        use ccmp_service::SyncPoint;
        let left = "top\n左🙂\ntail\n";
        let right = "top\ninsert\n右🙂\ntail\n";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            view.rules.points = Arc::from([SyncPoint { base: 1, target: 2 }]);
            view.rules_changed(window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(
                view.pane(Side::Left)
                    .sync_marks
                    .as_ref()
                    .unwrap()
                    .get_ranges(cx),
                [4..12]
            );
            assert_eq!(
                view.pane(Side::Right)
                    .sync_marks
                    .as_ref()
                    .unwrap()
                    .get_ranges(cx),
                [11..19]
            );
            assert!(!view.has_unsaved(cx));
            view.swap_panes(window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, right);
        h.assert_text(cx, Side::Right, left);
        h.update(cx, |view, window, cx| {
            assert_eq!(
                view.pane(Side::Left)
                    .sync_marks
                    .as_ref()
                    .unwrap()
                    .get_ranges(cx),
                [11..19]
            );
            assert_eq!(
                view.pane(Side::Right)
                    .sync_marks
                    .as_ref()
                    .unwrap()
                    .get_ranges(cx),
                [4..12]
            );
            view.rules.points = Arc::from([]);
            view.rules_changed(window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert!(view.panes.iter().all(|pane| pane.sync_marks.is_none()));
            assert!(!view.has_unsaved(cx));
        });
    }

    #[gpui_test_core::test]
    fn change_list_and_goto_ignore_stale_rules_and_follow_swapped_documents(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open(
            cx,
            b"root\ntime=1\nmid\nleft\ntail\n",
            b"root\ntime=2\nmid\nright\ntail\n",
        );
        let (previous, cursor_line) = h.update(cx, |view, window, cx| {
            assert_eq!(view.change_count(), 2);
            let cursor_line = view.cursor_line(cx).0;
            view.toggle_navigation(window, cx);
            let revision = ComparisonRevision::Pair(view.diff.as_ref().unwrap().0);
            view.select_navigation(revision, 1, window, cx);
            assert_eq!(view.selected, Some(1));
            view.rules.filters = Arc::from([String::from("^time=.*$")]);
            view.rules_changed(window, cx);
            (revision, cursor_line)
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.change_count(), 1);
            view.select_navigation(previous, 0, window, cx);
            assert_eq!(view.selected, None);
            assert_eq!(view.cursor_line(cx).0, cursor_line);
        });
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-i"
            } else {
                "ctrl-i"
            },
        );
        h.update(cx, |view, window, cx| {
            let goto = view.commands.goto.as_ref().unwrap();
            goto.value
                .update(cx, |input, cx| input.set_value("3", window, cx));
        });
        h.press(cx, "enter");
        h.update(cx, |view, _, cx| {
            assert!(view.commands.goto.is_none());
            assert_eq!(view.cursor_line(cx).0, 2);
        });
        h.update(cx, |view, window, cx| {
            let left = view.pane(Side::Left).editor.entity_id();
            view.swap_panes(window, cx);
            assert_eq!(view.active, Side::Right);
            assert_eq!(view.pane(Side::Right).editor.entity_id(), left);
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
                editor.replace("changed ", window, cx);
            });
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "changed root\ntime=1\nmid\nleft\ntail\n");
        h.assert_text(cx, Side::Left, "root\ntime=2\nmid\nright\ntail\n");
        h.update(cx, |view, window, cx| {
            assert!(view.save_all(window, cx));
        });
        h.frame(cx);
        assert!(
            fs::read_to_string(&h.paths[0])
                .unwrap()
                .starts_with("changed root")
        );
        assert!(fs::read_to_string(&h.paths[1]).unwrap().starts_with("root"));
    }

    #[gpui_test_core::test]
    fn closing_a_patch_releases_its_preview_and_reopening_uses_the_latest_direction(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open(cx, b"left\n", b"right\n");
        h.update(cx, |view, window, cx| {
            view.open_patch(false, window, cx);
            assert!(view.commands.patch.loading);
            view.close_text_tools(window, cx);
            view.open_patch(true, window, cx);
        });
        h.frame(cx);
        let snapshot = h.update(cx, |view, _, _| {
            let patch = &view.commands.patch;
            assert!(patch.open && patch.reverse && !patch.loading);
            let snapshot = patch.snapshot.as_ref().unwrap();
            assert!(snapshot.text.contains("-right\n+left"));
            Arc::downgrade(snapshot)
        });
        h.frame(cx);
        let mut visual = h.visual(cx);
        visual.simulate_click(
            gpui_kit::point(gpui_kit::px(470.), gpui_kit::px(300.)),
            Default::default(),
        );
        h.update(cx, |view, _, _| assert!(view.commands.patch.open));
        visual.simulate_click(
            gpui_kit::point(gpui_kit::px(3.), gpui_kit::px(3.)),
            Default::default(),
        );
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let patch = &view.commands.patch;
            assert!(!patch.open && patch.preview.is_none() && patch.focus.is_none());
            assert!(snapshot.upgrade().is_none());
        });
    }

    #[gpui_test_core::test]
    fn patch_preview_keeps_workspace_shortcuts_out_of_the_comparison(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"left\n", b"right\n");
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(4..4, cx);
                editor.insert(" draft", window, cx);
            });
        });
        h.frame(cx);
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, window, cx| view.open_patch(false, window, cx));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let patch = &view.commands.patch;
            assert!(patch.snapshot.is_some());
            assert!(patch.focus.as_ref().unwrap().is_focused(window));
            assert!(view.pane(Side::Left).dirty(cx));
        });

        h.press(cx, "alt-right");
        h.assert_text(cx, Side::Right, "right\n");
        let (save, find) = if cfg!(target_os = "macos") {
            ("cmd-s", "cmd-shift-f")
        } else {
            ("ctrl-s", "ctrl-shift-f")
        };
        h.press(cx, save);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
        h.press(cx, find);
        h.update(cx, |view, _, _| {
            assert!(view.commands.patch.open);
            assert!(!view.find_all_open());
        });
        for key in ["tab", "tab", "tab", "tab", "tab", "tab", "shift-tab"] {
            h.press(cx, key);
            h.update(cx, |view, window, cx| {
                assert!(
                    view.commands
                        .patch_focus()
                        .unwrap()
                        .contains_focused(window, cx)
                );
            });
        }
        h.press(cx, "escape");
        h.update(cx, |view, _, _| assert!(!view.commands.patch.open));
        h.press(cx, save);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left draft\n");
    }

    #[gpui_test_core::test]
    fn large_patch_pages_expose_the_full_snapshot_and_keep_modal_focus(cx: &mut TestAppContext) {
        let marker = "最后一处差异 🧪";
        let line = format!("{}🧬\r\n", "甲".repeat(40));
        let right = format!(
            "anchor\r\n{}{marker}\r\n",
            line.repeat(3 * super::PATCH_PAGE_BYTES / line.len())
        );
        let h = Harness::open(cx, b"anchor\n", right.as_bytes());
        h.update(cx, |view, window, cx| view.open_patch(false, window, cx));
        h.frame(cx);

        let output = h.paths[0].with_file_name("full-review.patch");
        let full = h.update(cx, |view, window, cx| {
            let patch = &view.commands.patch;
            let snapshot = patch.snapshot.as_ref().unwrap().clone();
            let preview = patch.preview.as_ref().unwrap().clone();
            let focus = patch.focus.as_ref().unwrap().clone();
            assert_eq!(patch.page, 0);
            let count = snapshot.page_count();
            assert!(count >= 3);
            assert!(!preview.read(cx).text().to_string().contains(marker));
            preview.update(cx, |editor, cx| editor.focus(window, cx));

            let mut read_back = String::with_capacity(snapshot.text.len());
            for page in 0..count {
                view.show_patch_page(page, window, cx);
                assert_eq!(view.commands.patch.page, page);
                let editor = preview.read(cx);
                assert!(!editor.is_editable());
                assert!(editor.text().len() <= super::PATCH_PAGE_BYTES + 3);
                read_back.push_str(&editor.text().to_string());
                assert!(editor.focus_handle(cx).is_focused(window));
                assert!(focus.contains_focused(window, cx));
            }
            assert!(preview.read(cx).text().to_string().contains(marker));
            assert!(read_back == snapshot.text);
            view.show_patch_page(count, window, cx);
            assert_eq!(view.commands.patch.page, count - 1);
            view.show_patch_page(count - 2, window, cx);
            assert_eq!(preview.read(cx).text(), snapshot.page(count - 2));

            view.copy_patch(window, cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some(snapshot.text.as_str())
            );
            view.save_patch(window, cx);
            snapshot
        });
        cx.simulate_new_path_selection(|_| Some(output.clone()));
        h.frame(cx);
        assert_eq!(fs::read(output).unwrap(), full.text.as_bytes());

        h.update(cx, |view, window, cx| view.open_patch(true, window, cx));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let patch = &view.commands.patch;
            assert!(patch.open && patch.reverse && patch.page == 0);
            assert!(patch.focus.as_ref().unwrap().contains_focused(window, cx));
        });
        h.press(cx, "tab");
        h.update(cx, |view, window, cx| {
            assert!(
                view.commands
                    .patch_focus()
                    .unwrap()
                    .contains_focused(window, cx)
            );
        });
        h.press(cx, "escape");
        h.update(cx, |view, _, _| {
            assert!(!view.commands.patch.open);
            assert!(view.commands.patch.preview.is_none());
        });
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"anchor\n");
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn windows_patch_with_nul_can_be_saved_without_replacing_the_clipboard(
        cx: &mut TestAppContext,
    ) {
        let raw: Vec<_> = std::iter::once(0xFEFF_u16)
            .chain("甲\0🧪\r\n尾".encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        let h = Harness::open(cx, &raw, b"right\n");
        h.update(cx, |view, window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("previous copy".into()));
            view.open_patch(false, window, cx);
        });
        h.frame(cx);
        let path = h.paths[0].with_file_name("完整补丁.patch");
        let patch = h.update(cx, |view, window, cx| {
            let patch = view.commands.patch.snapshot.as_ref().unwrap().clone();
            assert!(patch.text.contains("-甲\0🧪"));
            view.copy_patch(window, cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("previous copy")
            );
            assert!(view.commands.patch.error.is_some());
            assert!(!matches!(view.notice, Some(Notice::Info(_))));
            view.save_patch(window, cx);
            patch
        });
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        h.frame(cx);
        assert_eq!(fs::read(&path).unwrap(), patch.text.as_bytes());
        assert_eq!(fs::read(&h.paths[0]).unwrap(), raw);
    }

    #[gpui_test_core::test]
    fn patch_preview_reverses_and_exports_the_same_text_then_detects_new_edits(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open(cx, b"common\nleft", b"common\nright");
        h.update(cx, |view, window, cx| view.open_patch(true, window, cx));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let preview = view.commands.patch.preview.as_ref().unwrap();
            preview.update(cx, |editor, cx| editor.focus(window, cx));
            assert!(view.commands.input_has_focus(window, cx));
        });
        h.press(cx, "alt-left alt-right alt-delete");
        h.assert_text(cx, Side::Left, "common\nleft");
        h.assert_text(cx, Side::Right, "common\nright");
        h.update(cx, |view, _, _| assert!(view.notice.is_none()));
        let path = h.paths[0].with_file_name("审阅.diff");
        let exported = h.update(cx, |view, window, cx| {
            let patch = view.commands.patch.snapshot.as_ref().unwrap().clone();
            assert!(
                patch
                    .text
                    .contains("-right\n\\ No newline at end of file\n+left")
            );
            let preview = view
                .commands
                .patch
                .preview
                .as_ref()
                .unwrap()
                .read(cx)
                .text();
            assert_eq!(preview, patch.text.as_str());
            view.copy_patch(window, cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some(patch.text.as_str())
            );
            view.save_patch(window, cx);
            patch
        });
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| None);
        h.frame(cx);
        assert!(!path.exists());
        h.update(cx, |view, window, cx| {
            assert!(view.busy.is_none());
            assert!(view.commands.patch.open);
            view.save_patch(window, cx);
        });
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        h.frame(cx);
        assert_eq!(fs::read_to_string(&path).unwrap(), exported.text);
        let existing = path.with_file_name("existing.patch");
        fs::write(&existing, "retain").unwrap();
        h.update(cx, |view, window, cx| {
            view.save_patch(window, cx);
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.insert("later", window, cx));
        });
        h.frame(cx);
        cx.simulate_new_path_selection(|_| Some(existing.clone()));
        h.frame(cx);
        assert_eq!(fs::read_to_string(existing).unwrap(), "retain");
        h.update(cx, |view, window, cx| {
            assert!(view.busy.is_none());
            assert!(!view.patch_matches(&exported));
            assert!(view.close_text_tools(window, cx));
            assert!(!view.commands.patch.open);
        });
    }
}

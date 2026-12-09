//! Keyboard selection and virtual rows for the folder comparison.

use std::{path::Path, sync::Arc};

use gpui_kit::{
    assets::IconName,
    component::{Icon, StyledExt, scroll::ScrollableElement, tooltip::Tooltip},
    prelude::FluentBuilder,
    *,
};

use super::{
    EntryKind, FileState, FolderRevision, FolderView, Listing, Node, Palette, Row, STATE_SYMBOLS,
    entry_kind, permissions_label, side_name, state_color, state_name, time_label,
};

const LIST_CONTEXT: &str = "NativeFolderList";
pub(super) const ROW_HEIGHT: Pixels = px(36.);
const MARKER_WIDTH: Pixels = px(22.);
const SCROLL_GUTTER: Pixels = px(12.);
const ROW_HOVER_TINT: f32 = 0.04;

/// Root names published by the current open request. These cells have no session or row IDs.
pub(crate) struct FolderOpeningList {
    roots: Vec<String>,
    page: Arc<ccmp_service::FolderRootListing>,
    confirmed_rows: usize,
    scroll: UniformListScrollHandle,
}

impl FolderOpeningList {
    #[cfg(test)]
    pub(crate) fn drawn_rows(&self) -> (usize, usize, Bounds<Pixels>) {
        (
            self.page.rows.len(),
            self.page.observed,
            self.scroll.0.borrow().base_handle.bounds(),
        )
    }

    pub(crate) fn new(
        roots: Vec<std::path::PathBuf>,
        page: ccmp_service::FolderRootListing,
    ) -> Self {
        Self {
            confirmed_rows: Self::count_confirmed(&page, roots.len()),
            roots: roots.iter().map(|p| p.display().to_string()).collect(),
            page: Arc::new(page),
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn count_confirmed(page: &ccmp_service::FolderRootListing, sides: usize) -> usize {
        page.rows
            .iter()
            .filter(|row| row.states[..sides].iter().all(Option::is_some))
            .count()
    }

    #[cfg(test)]
    pub(crate) fn confirmed_rows(&self) -> usize {
        self.confirmed_rows
    }

    pub(crate) fn update(&mut self, page: ccmp_service::FolderRootListing) {
        self.confirmed_rows = Self::count_confirmed(&page, self.roots.len());
        self.page = Arc::new(page);
    }

    pub(crate) fn render(&self, p: Palette, compact: bool) -> Stateful<Div> {
        let sides = self.roots.len();
        let page = self.page.clone();
        let shown = page.rows.len();
        let observed = page.observed;
        let status = if page.complete {
            let confirmed = self.confirmed_rows;
            trf!(
                "扫描中 · 根条目 {observed} 个 · 当前页已确认 {confirmed}/{shown}",
                "Scanning · {observed} root entries · {confirmed}/{shown} confirmed on this page"
            )
        } else {
            trf!(
                "根目录列表不完整 · 暂显示 {shown} 项",
                "Partial root listing · showing {shown} entries"
            )
        };
        let list = uniform_list("opening-folder-entries", shown, move |range, _, _| {
            range
                .map(|i| {
                    let row = &page.rows[i];
                    div()
                        .flex()
                        .w_full()
                        .h(ROW_HEIGHT)
                        .border_b_1()
                        .border_color(p.line)
                        .children((0..sides).map(|side| {
                            let status = row.states[side];
                            let entry = opening_entry(row, side);
                            let directory = entry.is_some_and(|(_, k)| *k == EntryKind::Directory);
                            let ink = status.and_then(|state| difference_ink(state, p));
                            let cell = column_panel(side, p)
                                .flex()
                                .items_center()
                                .px_3()
                                .gap_2()
                                .when_some(status, |cell, state| {
                                    cell.bg(row_background(
                                        state.filter_index(),
                                        directory,
                                        false,
                                        p,
                                    ))
                                });
                            let name = div().min_w_0().flex_1().truncate();
                            let cell = if let Some((label, kind)) = entry {
                                let (glyph, tint) = entry_icon(*kind, label, false, p);
                                cell.child(icon(glyph, ink.unwrap_or(tint))).child(
                                    name.when_some(ink, |v, color| v.text_color(color))
                                        .when(
                                            directory
                                                || ink.is_some()
                                                    && status != Some(FileState::Missing),
                                            |v| v.font_semibold(),
                                        )
                                        .child(label.clone()),
                                )
                            } else {
                                cell.child(name.text_color(p.muted).child("—"))
                            };
                            let badge = div().flex_shrink_0().text_xs();
                            cell.child(if let Some(state) = status {
                                let (symbol, label) = state_badge(state);
                                badge
                                    .text_color(ink.unwrap_or(p.muted))
                                    .child(format!("{symbol} {label}"))
                            } else {
                                badge.text_color(p.muted).child(tr!("待比较", "Pending"))
                            })
                        }))
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        div()
            .id("opening-folder-list")
            .flex()
            .flex_col()
            .min_h_0()
            .bg(p.paper)
            .when(compact, |v| {
                v.h(px(168.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(p.line)
            })
            .when(!compact, |v| v.size_full())
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_color(p.teal)
                    .font_semibold()
                    .child(status),
            )
            .child(div().flex().pr(SCROLL_GUTTER).bg(p.inset).children(
                self.roots.iter().enumerate().map(|(side, path)| {
                    column_panel(side, p)
                        .px_3()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(p.teal)
                                .child(side_name(sides, side)),
                        )
                        .child(div().truncate().min_w_0().child(path.clone()))
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .relative()
                    .min_h_0()
                    .flex_1()
                    .pr(SCROLL_GUTTER)
                    .child(list)
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

#[derive(Clone, Copy)]
pub(super) struct FolderColumns {
    status_label: bool,
    status: Pixels,
    size: Option<Pixels>,
    date: Option<Pixels>,
    permissions: Option<Pixels>,
    indent_limit: Pixels,
}

impl FolderColumns {
    pub(super) fn new(width: Pixels, sides: usize, permissions: bool) -> Self {
        let side = (width - SCROLL_GUTTER) / sides.max(1) as f32;
        let size = (side >= px(282.)).then_some(px(64.));
        let permissions = (permissions && side >= px(348.)).then_some(px(86.));
        let date =
            (side >= px(if permissions.is_some() { 460. } else { 370. })).then_some(px(122.));
        let status_label = side >= px(if permissions.is_some() { 552. } else { 460. });
        let status = px(if status_label { 94. } else { 24. });
        let metadata = [size, date, permissions]
            .into_iter()
            .flatten()
            .fold(status + px(6.), |used, width| used + width + px(6.));
        Self {
            status_label,
            status,
            size,
            date,
            permissions,
            // Keep the name usable even in a deep tree in a narrow window.
            indent_limit: (side - metadata - px(150.)).clamp(px(0.), px(112.)),
        }
    }

    fn indent(self, depth: usize) -> Pixels {
        px(depth.min(8) as f32 * 14.).min(self.indent_limit)
    }

    fn content(self) -> Div {
        div().size_full().flex().items_center().gap_1p5().px_2()
    }
}

gpui_kit::actions!(
    ccmp_folder,
    [
        RowUp,
        RowDown,
        PageUp,
        PageDown,
        FirstRow,
        LastRow,
        SelectLeftSide,
        SelectRightSide,
        OpenRow,
        MarkRow,
        PreviewDelete,
        PreviewCopyLeft,
        PreviewCopyRight,
        CancelFolderAction
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(LIST_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", RowUp, context),
        KeyBinding::new("down", RowDown, context),
        KeyBinding::new("pageup", PageUp, context),
        KeyBinding::new("pagedown", PageDown, context),
        KeyBinding::new("home", FirstRow, context),
        KeyBinding::new("end", LastRow, context),
        KeyBinding::new("left", SelectLeftSide, context),
        KeyBinding::new("right", SelectRightSide, context),
        KeyBinding::new("enter", OpenRow, context),
        KeyBinding::new("space", MarkRow, context),
        KeyBinding::new("delete", PreviewDelete, context),
        KeyBinding::new("alt-left", PreviewCopyLeft, context),
        KeyBinding::new("alt-right", PreviewCopyRight, context),
        KeyBinding::new("escape", CancelFolderAction, context),
        KeyBinding::new(
            "escape",
            CancelFolderAction,
            Some(super::WRITE_CONFIRM_CONTEXT),
        ),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowKey {
    Node(u32),
    More(Listing, usize, u8),
}

impl Row {
    pub(super) fn key(&self) -> RowKey {
        match self {
            Self::Node(node, _) => RowKey::Node(node.id),
            Self::More {
                listing,
                start,
                filter,
                ..
            } => RowKey::More(*listing, *start, *filter),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct FolderCursor {
    pub(super) index: usize,
    pub(super) side: Option<usize>,
}

impl FolderView {
    #[cfg(test)]
    pub(crate) fn list_focus_handle(&self) -> FocusHandle {
        self.list_focus.clone()
    }

    pub(crate) fn focus_list(&self, window: &mut Window, cx: &mut App) {
        self.list_focus.focus(window, cx);
    }

    pub(super) fn selected_node(&self) -> Option<&Arc<Node>> {
        let Row::Node(node, _) = self.rows.get(self.cursor?.index)? else {
            return None;
        };
        Some(node)
    }

    pub(super) fn selected_side(&self) -> Option<usize> {
        self.cursor?.side
    }

    pub(super) fn choose_row(
        &mut self,
        index: usize,
        side: Option<usize>,
        reveal: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.interactive() {
            return false;
        }
        let Some(row) = self.rows.get(index) else {
            return false;
        };
        let side = match row {
            Row::Node(node, _) => {
                self.parked_selection = None;
                side.filter(|&side| side < self.summary.roots.len())
                    .or_else(|| node.first_present())
            }
            Row::More { .. } => side.or_else(|| self.selected_side()),
        };
        let cursor = Some(FolderCursor { index, side });
        if self.cursor != cursor {
            self.cursor = cursor;
            cx.notify();
        }
        if reveal {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
        true
    }

    fn page_size(&self) -> usize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        (height / ROW_HEIGHT).floor().max(1.) as usize
    }

    fn move_rows(&mut self, next: bool, count: usize, cx: &mut Context<Self>) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let index = self.cursor.map_or(0, |cursor| {
            if next {
                cursor.index.saturating_add(count).min(last)
            } else {
                cursor.index.saturating_sub(count)
            }
        });
        self.choose_row(index, self.selected_side(), true, cx);
    }

    fn move_side(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(cursor) = self.cursor else {
            return;
        };
        if self.selected_node().is_none() {
            return;
        }
        let side = cursor.side.map_or(0, |side| {
            if next {
                (side + 1).min(self.summary.roots.len() - 1)
            } else {
                side.saturating_sub(1)
            }
        });
        self.choose_row(cursor.index, Some(side), false, cx);
    }

    pub(super) fn activate_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        let index = self.cursor.map_or(0, |cursor| cursor.index);
        if self.cursor.is_none() {
            self.choose_row(index, None, true, cx);
        }
        match self.rows.get(index).cloned() {
            Some(Row::Node(node, _)) => self.activate(node, window, cx),
            Some(Row::More {
                listing,
                start,
                earlier,
                ..
            }) => self.more(listing, start, earlier, cx),
            None => {}
        }
    }

    pub(super) fn toggle_mark(&mut self, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        let Some(node) = self
            .selected_node()
            .filter(|node| {
                !super::opens_directory(node, self.selected_side())
                    && super::mark_side(node).is_some()
            })
            .cloned()
        else {
            return;
        };
        self.toggle_node_mark(node, cx);
    }

    fn toggle_node_mark(&mut self, node: Arc<Node>, cx: &mut Context<Self>) {
        let marked = Arc::make_mut(&mut self.marked);
        if marked.shift_remove(&node.id).is_none() {
            marked.insert(node.id, node);
        }
        cx.notify();
    }

    pub(super) fn preview_selected_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirmation.is_none() {
            if let Some(side) = self.selected_side() {
                self.preview(side, None, window, cx);
            }
        }
    }

    pub(super) fn preview_pair_copy(
        &mut self,
        right: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.summary.roots.len() == 2 && self.confirmation.is_none() {
            self.preview(usize::from(!right), Some(usize::from(right)), window, cx);
        }
    }

    fn click_row(
        &mut self,
        index: usize,
        expected: RowKey,
        revision: FolderRevision,
        side: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.interactive() || !self.row_matches(index, expected, revision) {
            return false;
        }
        self.focus_list(window, cx);
        self.choose_row(index, side, false, cx)
    }

    fn row_matches(&self, index: usize, key: RowKey, revision: FolderRevision) -> bool {
        self.summary.revision() == revision && self.rows.get(index).map(Row::key) == Some(key)
    }

    fn click_marker(
        &mut self,
        index: usize,
        key: RowKey,
        revision: FolderRevision,
        side: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.interactive() || !self.row_matches(index, key, revision) {
            return;
        }
        let Some(Row::Node(node, _)) = self.rows.get(index).cloned() else {
            return;
        };
        self.focus_list(window, cx);
        if !self.flat
            && node.entries[side]
                .as_ref()
                .is_some_and(|e| e.kind == EntryKind::Directory)
        {
            self.toggle_directory(&node, cx);
        } else if super::mark_side(&node) == Some(side) {
            self.toggle_node_mark(node, cx);
        }
    }

    pub(super) fn listing(
        &self,
        columns: FolderColumns,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sides = self.summary.roots.len();
        let revision = self.summary.revision();
        let rows = self.rows.clone();
        let empty = rows.is_empty();
        let cursor = self.cursor;
        let marked = self.marked.clone();
        let expanded = self.expanded.clone();
        let iso = self.iso;
        let flat = self.flat;
        let style = CellStyle {
            columns,
            flat,
            iso,
            p,
        };
        let weak = cx.entity().downgrade();
        let list_focus = self.list_focus.clone();
        let list = uniform_list("folder-rows", rows.len(), move |range, window, _| {
            let focused = list_focus.is_focused(window);
            range
                .map(|index| {
                    let row = &rows[index];
                    let key = row.key();
                    let selected = cursor.filter(|cursor| cursor.index == index);
                    let base = div()
                        .id(("folder-row", index))
                        .role(Role::Row)
                        .aria_selected(selected.is_some())
                        .when(
                            focused && selected.is_some_and(|c| c.side.is_none()),
                            |row| row.aria_active_descendant(),
                        )
                        .flex()
                        .items_stretch()
                        .w_full()
                        .h(ROW_HEIGHT)
                        .bg(if selected.is_some() {
                            p.accent_bg
                        } else {
                            p.paper
                        });
                    match row {
                        Row::More { depth, earlier, .. } => {
                            let weak = weak.clone();
                            base.items_center()
                                .pl(px(12.) + columns.indent(*depth))
                                .child(if *earlier {
                                    tr!("加载上方条目…", "Load earlier entries…")
                                } else {
                                    tr!("加载更多…", "Load more…")
                                })
                                .text_color(p.teal)
                                .cursor_pointer()
                                .hover(|style| style.bg(p.bg))
                                .on_click(move |_, window, cx| {
                                    let _ = weak.update(cx, |view, cx| {
                                        if view.click_row(index, key, revision, None, window, cx) {
                                            view.activate_cursor(window, cx);
                                        }
                                    });
                                })
                        }
                        Row::Node(node, depth) => {
                            let is_expanded = !flat && expanded.contains_key(&node.id);
                            let is_marked = marked.contains_key(&node.id);
                            let mark_side = super::mark_side(node);
                            let indent = columns.indent(*depth);
                            let label = if flat { &node.path } else { &node.name };
                            let status = row_status(&node.states[..sides]);
                            base.aria_label(format!("{label}, {}", state_badge(status).1))
                                .when(!flat, |row| row.aria_level(*depth + 1))
                                .when(!flat && node.is_dir, |row| row.aria_expanded(is_expanded))
                                .children((0..sides).map(|side| {
                                    let cell_view = weak.clone();
                                    let directory = node.entries[side]
                                        .as_ref()
                                        .is_some_and(|entry| entry.kind == EntryKind::Directory);
                                    let markable = mark_side == Some(side);
                                    let marker = ((directory && !flat) || markable).then(|| {
                                        let marker_view = weak.clone();
                                        row_marker(
                                            directory,
                                            is_expanded,
                                            is_marked,
                                            node.display_path(side),
                                            p,
                                        )
                                        .on_click(
                                            move |event, window, cx| {
                                                cx.stop_propagation();
                                                if event.click_count() > 1 {
                                                    return;
                                                }
                                                let _ = marker_view.update(cx, |view, cx| {
                                                    view.click_marker(
                                                        index, key, revision, side, window, cx,
                                                    );
                                                });
                                            },
                                        )
                                    });
                                    style
                                        .side_cell(
                                            node,
                                            SideCell {
                                                side,
                                                label: side_name(sides, side),
                                                selected: selected.is_some(),
                                                active: selected.is_some_and(|cursor| {
                                                    cursor.side == Some(side)
                                                }),
                                                expanded: is_expanded,
                                                indent,
                                                marker,
                                            },
                                        )
                                        .when(
                                            focused
                                                && selected.is_some_and(|c| c.side == Some(side)),
                                            |cell| cell.aria_active_descendant(),
                                        )
                                        .on_click(move |event, window, cx| {
                                            cx.stop_propagation();
                                            let _ = cell_view.update(cx, |view, cx| {
                                                if view.click_row(
                                                    index,
                                                    key,
                                                    revision,
                                                    Some(side),
                                                    window,
                                                    cx,
                                                ) && event.click_count() == 2
                                                {
                                                    view.activate_cursor(window, cx);
                                                }
                                            });
                                        })
                                }))
                        }
                    }
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();

        div()
            .id("folder-list")
            .role(if flat { Role::Grid } else { Role::TreeGrid })
            .key_context(LIST_CONTEXT)
            .track_focus(&self.list_focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .relative()
            .pr(SCROLL_GUTTER)
            .aria_label(tr!("目录比较列表", "Folder comparison entries"))
            .on_action(cx.listener(|this, _: &RowUp, _, cx| this.move_rows(false, 1, cx)))
            .on_action(cx.listener(|this, _: &RowDown, _, cx| this.move_rows(true, 1, cx)))
            .on_action(
                cx.listener(|this, _: &PageUp, _, cx| this.move_rows(false, this.page_size(), cx)),
            )
            .on_action(
                cx.listener(|this, _: &PageDown, _, cx| this.move_rows(true, this.page_size(), cx)),
            )
            .on_action(cx.listener(|this, _: &FirstRow, _, cx| {
                this.choose_row(0, this.selected_side(), true, cx);
            }))
            .on_action(cx.listener(|this, _: &LastRow, _, cx| {
                if let Some(index) = this.rows.len().checked_sub(1) {
                    this.choose_row(index, this.selected_side(), true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectLeftSide, _, cx| this.move_side(false, cx)))
            .on_action(cx.listener(|this, _: &SelectRightSide, _, cx| this.move_side(true, cx)))
            .on_action(
                cx.listener(|this, _: &OpenRow, window, cx| this.activate_cursor(window, cx)),
            )
            .on_action(cx.listener(|this, _: &MarkRow, _, cx| this.toggle_mark(cx)))
            .on_action(cx.listener(|this, _: &PreviewDelete, window, cx| {
                this.preview_selected_delete(window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviewCopyLeft, window, cx| {
                this.preview_pair_copy(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviewCopyRight, window, cx| {
                this.preview_pair_copy(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CancelFolderAction, window, cx| {
                if !this.dismiss_confirmation(window, cx) {
                    cx.propagate();
                }
            }))
            .when(!empty, |area| {
                area.child(list).vertical_scrollbar(&self.scroll)
            })
            .when(empty, |area| {
                area.child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(icon(IconName::Folder, p.teal))
                        .child(
                            div()
                                .font_semibold()
                                .child(tr!("没有可显示的条目", "No entries to display")),
                        )
                        .when(self.filter != super::FOLDER_ALL_STATES, |body| {
                            body.child(div().text_xs().text_color(p.muted).child(tr!(
                                "调整状态筛选可显示其他条目。",
                                "Adjust the status filters to see other entries."
                            )))
                            .child(
                                super::action(
                                    "folder-show-all-empty",
                                    tr!("显示全部条目", "Show all entries"),
                                    self.interactive(),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx))),
                            )
                        }),
                )
            })
            .when(self.confirmation.is_some(), |area| {
                area.child(div().absolute().inset_0().occlude())
            })
    }

    pub(super) fn list_heading(&self, columns: FolderColumns, p: Palette) -> Div {
        let sides = self.summary.roots.len();
        div()
            .flex()
            .items_stretch()
            .flex_shrink_0()
            .pr(SCROLL_GUTTER)
            .children(self.summary.roots.iter().enumerate().map(|(side, path)| {
                let root = path.clone();
                let name = Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(path)
                    .to_string();
                column_panel(side, p)
                    .id(("folder-root", side))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(56.))
                            .flex()
                            .items_center()
                            .px_3()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(32.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.accent_border.opacity(0.55))
                                    .bg(p.accent_bg)
                                    .child(icon(if self.is_archive_root(side) { IconName::Archive } else { IconName::Folder }, p.teal)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .font_semibold()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .text_color(p.teal)
                                                    .child(side_name(sides, side)),
                                            )
                                            .child(div().min_w_0().truncate().child(name)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .truncate()
                                            .child(path.clone()),
                                    ),
                            ),
                    )
                    .child(
                        columns
                            .content()
                            .h(px(29.))
                            .border_y_1()
                            .border_color(p.line)
                            .bg(p.inset)
                            .text_color(p.muted)
                            .text_xs()
                            .font_semibold()
                            .child(div().flex_1().min_w_0().truncate().pl(MARKER_WIDTH).child(
                                if self.flat {
                                    tr!("名称 / 相对路径", "Name / relative path")
                                } else {
                                    tr!("名称", "Name")
                                },
                            ))
                            .child(
                                fixed_column(columns.status)
                                    .id("folder-status-column")
                                    .text_center()
                                    .aria_label(tr!("状态", "Status"))
                                    .child(if columns.status_label {
                                        tr!("状态", "Status")
                                    } else {
                                        "±"
                                    }),
                            )
                            .children(columns.size.map(|width| {
                                fixed_column(width).text_right().child(tr!("大小", "Size"))
                            }))
                            .children(columns.permissions.map(|width| {
                                fixed_column(width)
                                    .text_right()
                                    .child(tr!("权限", "Permissions"))
                            }))
                            .children(columns.date.map(|width| {
                                fixed_column(width)
                                    .text_right()
                                    .child(tr!("修改时间", "Modified"))
                            })),
                    )
                    .tooltip(move |window, cx| Tooltip::new(root.clone()).build(window, cx))
            }))
    }
}

fn opening_entry(
    row: &ccmp_service::FolderRootListingRow,
    side: usize,
) -> Option<&(String, EntryKind)> {
    if row.states[side] == Some(FileState::Missing) {
        return row.entries.iter().flatten().next();
    }
    row.entries[side].as_ref()
}

fn row_status(states: &[FileState]) -> FileState {
    use FileState::*;
    [Error, TypeConflict, Modified, New, Missing, SameFiltered]
        .into_iter()
        .find(|state| states.contains(state))
        .unwrap_or(Same)
}

fn state_badge(state: FileState) -> (&'static str, &'static str) {
    let index = state.filter_index();
    match state {
        FileState::SameFiltered => ("≈", tr!("筛选后相同", "Same after filters")),
        FileState::Missing => (STATE_SYMBOLS[index], tr!("此侧缺失", "Missing here")),
        _ => (STATE_SYMBOLS[index], state_name(index)),
    }
}

fn difference_ink(state: FileState, p: Palette) -> Option<Rgba> {
    let status = state.filter_index();
    (status != 0).then(|| Rgba::from(state_color(status, p)).blend(p.text.opacity(0.28)))
}

fn row_background(status: usize, directory: bool, selected: bool, p: Palette) -> Rgba {
    let tone = state_color(status, p);
    let dark = p.bg.r < 0.4;
    let base = if status != 0 {
        let opacity = if dark { 0.20 } else { 0.13 };
        p.paper.blend(tone.opacity(opacity).into())
    } else if directory {
        p.paper.blend(p.teal.opacity(0.035))
    } else {
        p.paper
    };
    if selected {
        let opacity = if dark { 0.04 } else { 0.10 };
        base.blend(tone.opacity(opacity).into())
    } else {
        base
    }
}

fn column_panel(side: usize, p: Palette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .when(side != 0, |panel| panel.border_l_1().border_color(p.line))
}

fn fixed_column(width: Pixels) -> Div {
    div().w(width).flex_shrink_0().truncate()
}

fn row_marker(
    directory: bool,
    expanded: bool,
    marked: bool,
    path: &str,
    p: Palette,
) -> Stateful<Div> {
    let (glyph, label) = match (directory, expanded, marked) {
        (true, true, _) => (IconName::ChevronDown, tr!("收起目录", "Collapse folder")),
        (true, false, _) => (IconName::ChevronRight, tr!("展开目录", "Expand folder")),
        (false, _, true) => (IconName::SquareCheck, tr!("取消标记文件", "Unmark file")),
        (false, _, false) => (IconName::Square, tr!("标记文件", "Mark file")),
    };
    div()
        .id("folder-row-marker")
        .size(MARKER_WIDTH)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .cursor_pointer()
        .hover(|style| style.bg(p.accent_bg))
        .map(|marker| {
            if directory {
                marker.role(Role::Button).aria_expanded(expanded)
            } else {
                marker.role(Role::CheckBox).aria_toggled(marked.into())
            }
        })
        .aria_label(format!("{label} · {path}"))
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .child(icon(glyph, if marked { p.teal } else { p.muted }))
}

fn icon(name: IconName, tint: Rgba) -> Icon {
    Icon::new(name).size(px(16.)).text_color(tint)
}

fn file_icon(name: &str) -> IconName {
    let ext = ccmp_service::format_suffix(Path::new(name)).unwrap_or_default();
    let lowercase;
    let ext = if ext.bytes().any(|byte| byte.is_ascii_uppercase()) {
        lowercase = ext.to_ascii_lowercase();
        lowercase.as_str()
    } else {
        ext
    };
    match ext {
        "c" | "h" | "cpp" | "hpp" | "rs" | "py" | "go" | "js" | "jsx" | "ts" | "tsx" | "lua"
        | "cs" | "java" | "sh" | "ps1" | "sql" | "css" | "html" | "json" | "toml" | "yaml"
        | "yml" | "mjs" | "cjs" | "mjsx" | "cjsx" | "vue" | "svelte" | "scss" | "htm" => {
            IconName::FileCode
        }
        "png" | "jpeg" | "jpg" | "webp" | "gif" | "bmp" | "ico" | "svg" | "tiff" | "tif"
        | "avif" => IconName::FileImage,
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "cab" | "iso"
        | "tgz" | "tbz" | "tbz2" | "txz" | "tzst" | "jar" | "apk" | "deb" | "rpm"
        | "cpio" | "lha" | "lzh" | "xar" | "ar" | "z" | "lzma" => {
            IconName::FileArchive
        }
        _ => IconName::File,
    }
}

fn entry_icon(kind: EntryKind, name: &str, expanded: bool, p: Palette) -> (IconName, Rgba) {
    let dark = p.bg.r < 0.4;
    let tint = |light, night| rgb(if dark { night } else { light });
    match kind {
        EntryKind::Directory => (
            if expanded {
                IconName::FolderOpen
            } else {
                IconName::Folder
            },
            tint(0x9d640c, 0xe9bf68),
        ),
        EntryKind::Symlink => (IconName::Link, p.teal),
        EntryKind::Other => (IconName::TriangleAlert, p.muted),
        EntryKind::File => {
            let file = file_icon(name);
            (
                file,
                match file {
                    IconName::FileCode => tint(0x33749d, 0x81b9e0),
                    IconName::FileImage => tint(0x8657a0, 0xcba4db),
                    IconName::FileArchive => tint(0x956237, 0xd5ab7a),
                    _ => p.muted,
                },
            )
        }
    }
}

// The second line is available even when a three-way comparison only has room
// for the status symbol. Keep the name and the status column in fixed positions.
fn cell_caption(
    kind: Option<EntryKind>,
    state: FileState,
    status_label: &'static str,
    compact: bool,
    relative_path: Option<&str>,
) -> Option<SharedString> {
    let kind = kind
        .filter(|kind| *kind != EntryKind::File || state == FileState::TypeConflict)
        .map(entry_kind);
    let status = (compact && state != FileState::Same).then_some(status_label);
    match (kind, status, relative_path) {
        (None, None, None) => None,
        (Some(label), None, None) | (None, Some(label), None) => Some(label.into()),
        (None, None, Some(path)) => Some(path.to_owned().into()),
        _ => {
            let mut caption = String::new();
            for part in [kind, status, relative_path].into_iter().flatten() {
                if !caption.is_empty() {
                    caption.push_str(" · ");
                }
                caption.push_str(part);
            }
            Some(caption.into())
        }
    }
}

#[derive(Clone, Copy)]
struct CellStyle {
    columns: FolderColumns,
    flat: bool,
    iso: bool,
    p: Palette,
}

struct SideCell {
    side: usize,
    label: &'static str,
    selected: bool,
    active: bool,
    expanded: bool,
    indent: Pixels,
    marker: Option<Stateful<Div>>,
}

impl CellStyle {
    fn side_cell(self, node: &Arc<Node>, cell: SideCell) -> Stateful<Div> {
        let SideCell {
            side,
            label,
            selected,
            active,
            expanded,
            indent,
            marker,
        } = cell;
        let Self {
            columns,
            flat,
            iso,
            p,
        } = self;
        let state = node.states[side];
        let status = state.filter_index();
        let (symbol, status_label) = state_badge(state);
        let tone = state_color(status, p);
        let entry = node.entries[side].as_ref();
        let kind = entry
            .or_else(|| node.entries.iter().flatten().next())
            .map_or(EntryKind::Other, |entry| entry.kind);
        let directory = kind == EntryKind::Directory;
        let (glyph, tint) = entry_icon(
            kind,
            node.display_name(side),
            expanded && entry.is_some(),
            p,
        );
        let bg = row_background(status, directory, selected, p);
        let detail_color = if status == 0 {
            p.muted
        } else {
            p.muted.blend(p.text.opacity(0.55))
        };
        let ink = difference_ink(state, p).unwrap_or(p.text);
        let actual_kind = entry.map(|entry| entry.kind);
        let caption = cell_caption(
            actual_kind,
            state,
            status_label,
            !columns.status_label,
            (flat && node.display_path(side).contains('/')).then_some(node.display_path(side)),
        );
        let accessible_name = if flat {
            node.display_path(side)
        } else {
            node.display_name(side)
        };
        let accessible = match actual_kind {
            Some(kind) => format!(
                "{label}, {accessible_name}, {}, {status_label}",
                entry_kind(kind)
            ),
            None => format!("{label}, {accessible_name}, {status_label}"),
        };
        let detail = node.clone();
        let metadata = |width, value: String| {
            fixed_column(width)
                .text_xs()
                .text_right()
                .text_color(detail_color)
                .child(value)
        };
        column_panel(side, p)
            .relative()
            .id(("folder-cell", side))
            .role(Role::GridCell)
            .aria_selected(active)
            .bg(bg)
            .hover(move |style| style.bg(bg.blend(p.teal.opacity(ROW_HOVER_TINT))))
            .aria_label(accessible)
            .child(
                columns
                    .content()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_1()
                            .relative()
                            .h_full()
                            .pl(indent)
                            .when(indent > px(0.), |item| {
                                item.child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, _, window, _| {
                                            let mut x = bounds.left() + px(7.);
                                            while x < bounds.right() {
                                                window.paint_quad(fill(
                                                    Bounds::new(
                                                        point(x, bounds.top()),
                                                        size(px(1.), bounds.size.height),
                                                    ),
                                                    p.line,
                                                ));
                                                x += px(14.);
                                            }
                                        },
                                    )
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .w(indent)
                                    .h_full(),
                                )
                            })
                            .child(marker.map_or_else(
                                || fixed_column(MARKER_WIDTH).into_any_element(),
                                IntoElement::into_any_element,
                            ))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(icon(glyph, if status == 0 { tint } else { ink })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.))
                                            .line_height(px(18.))
                                            .text_color(ink)
                                            .when(
                                                entry.is_some() && (directory || status != 0),
                                                |name| name.font_semibold(),
                                            )
                                            .child(node.display_name(side).to_owned()),
                                    )
                                    .children(caption.map(|caption| {
                                        div()
                                            .truncate()
                                            .text_size(px(10.))
                                            .line_height(px(12.))
                                            .text_color(detail_color)
                                            .child(caption)
                                    })),
                            ),
                    )
                    .child(
                        fixed_column(columns.status)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_0p5()
                            .rounded_sm()
                            .when(status != 0, |badge| {
                                badge.bg(p.paper.blend(tone.opacity(0.07).into()))
                            })
                            .text_color(tone)
                            .px_1()
                            .child(
                                div()
                                    .font_semibold()
                                    .text_xs()
                                    .flex_shrink_0()
                                    .child(symbol),
                            )
                            .children(columns.status_label.then(|| {
                                div()
                                    .min_w_0()
                                    .text_size(px(10.))
                                    .truncate()
                                    .child(status_label)
                            })),
                    )
                    .children(columns.size.map(|width| {
                        metadata(
                            width,
                            entry
                                .filter(|_| !directory)
                                .map_or_else(|| "—".into(), |entry| size_label(entry.size)),
                        )
                    }))
                    .children(columns.permissions.map(|width| {
                        metadata(
                            width,
                            entry.map_or_else(
                                || "—".into(),
                                |entry| permissions_label(entry.mode, entry.kind),
                            ),
                        )
                    }))
                    .children(columns.date.map(|width| {
                        metadata(
                            width,
                            entry.map_or_else(
                                || "—".into(),
                                |entry| time_label(entry.mtime_ms, iso),
                            ),
                        )
                    })),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(p.line.opacity(0.55)),
            )
            .children((status != 0).then(|| {
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(tone.opacity(0.93))
            }))
            .children(active.then(|| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .border_2()
                    .border_color(p.teal)
            }))
            .tooltip(move |window, cx| {
                let path = detail.display_path(side);
                let mut text = if let Some(entry) = &detail.entries[side] {
                    let kind = entry_kind(entry.kind);
                    let date = time_label(entry.mtime_ms, iso);
                    let mode = permissions_label(entry.mode, entry.kind);
                    if entry.kind == EntryKind::Directory {
                        format!("{label} · {path}\n{kind} · {status_label}\n{date} · {mode}")
                    } else {
                        let size = entry.size;
                        format!(
                            "{label} · {path}\n{kind} · {status_label}\n{size} B · {date} · {mode}"
                        )
                    }
                } else {
                    format!("{label} · {path}\n{status_label}")
                };
                if let Some(error) = &detail.error {
                    text.push('\n');
                    text.push_str(error);
                }
                Tooltip::new(text).build(window, cx)
            })
    }
}

fn size_label(size: u64) -> String {
    if size < 1024 {
        return format!("{size} B");
    }
    for (divisor, unit) in [
        (1 << 40, "TiB"),
        (1 << 30, "GiB"),
        (1 << 20, "MiB"),
        (1 << 10, "KiB"),
    ] {
        if size >= divisor {
            return format!("{:.1} {unit}", size as f64 / divisor as f64);
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::{
        EntryKind, FileState, FolderColumns, cell_caption, opening_entry, px, state_badge,
    };
    use ccmp_config::native::NativeLanguage;

    #[test]
    fn folder_icons_use_the_filename_suffix() {
        use super::{file_icon, IconName};
        for name in [".PNG", "图像.JpG"] {
            assert!(matches!(file_icon(name), IconName::FileImage), "{name}");
        }
        for name in ["归档.TGZ", ".APK", "source.tar.xz"] {
            assert!(matches!(file_icon(name), IconName::FileArchive), "{name}");
        }
        assert!(matches!(file_icon(".Rs"), IconName::FileCode));
        for name in ["png", "zip", "rs", "photo.png.", ".profile"] {
            assert!(matches!(file_icon(name), IconName::File), "{name}");
        }
    }

    #[test]
    fn row_markers_expose_their_path_role_and_current_state() {
        use gpui_kit::{Element, Role, accesskit::Node};
        for active in [false, true] {
            for directory in [false, true] {
                let marker = super::row_marker(
                    directory,
                    active,
                    active,
                    "src/中文",
                    super::Palette::new(false),
                );
                let role = if directory {
                    Role::Button
                } else {
                    Role::CheckBox
                };
                assert_eq!(marker.a11y_role(), Some(role));
                let mut node = Node::new(role);
                marker.write_a11y_info(&mut node);
                assert!(node.label().unwrap().ends_with("src/中文"));
                assert_eq!(node.is_expanded(), directory.then_some(active));
                assert_eq!(node.toggled(), (!directory).then_some(active.into()));
            }
        }
    }

    #[test]
    fn folder_names_remain_legible_on_selected_and_hovered_status_rows() {
        use super::{Palette, ROW_HOVER_TINT, Rgba, difference_ink, row_background};
        use FileState::*;
        fn luminance(color: Rgba) -> f32 {
            let linear = |c: f32| {
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        }
        let mut minimum = f32::INFINITY;
        for dark in [false, true] {
            let p = Palette::new(dark);
            for state in [
                Same,
                SameFiltered,
                Modified,
                New,
                Missing,
                Error,
                TypeConflict,
            ] {
                let ink = luminance(difference_ink(state, p).unwrap_or(p.text));
                for directory in [false, true] {
                    for selected in [false, true] {
                        let bg = row_background(state.filter_index(), directory, selected, p);
                        for background in [bg, bg.blend(p.teal.opacity(ROW_HOVER_TINT))] {
                            let surface = luminance(background);
                            let ratio = (ink.max(surface) + 0.05) / (ink.min(surface) + 0.05);
                            assert!(
                                ratio >= 4.5,
                                "dark={dark} {state:?} selected={selected} contrast={ratio}"
                            );
                            minimum = minimum.min(ratio);
                        }
                    }
                }
            }
        }
        println!("Minimum folder name contrast: {minimum:.2}:1");
    }

    #[test]
    fn opening_rows_preserve_each_actual_spelling_and_only_name_confirmed_absences() {
        let mut row = ccmp_service::FolderRootListingRow {
            entries: [
                Some(("ReadMe".into(), EntryKind::File)),
                Some(("README".into(), EntryKind::Directory)),
                None,
            ],
            states: [
                Some(FileState::TypeConflict),
                Some(FileState::TypeConflict),
                None,
            ],
        };
        assert_eq!(opening_entry(&row, 0), row.entries[0].as_ref());
        assert_eq!(opening_entry(&row, 1), row.entries[1].as_ref());
        assert!(opening_entry(&row, 2).is_none());
        row.states[2] = Some(FileState::Missing);
        assert_eq!(opening_entry(&row, 2), row.entries[0].as_ref());
    }

    #[test]
    fn row_captions_distinguish_actual_types_missing_sides_and_flat_paths() {
        use EntryKind::*;
        use FileState::*;
        for (language, folder, file, link, conflict, missing) in [
            (
                NativeLanguage::English,
                "Folder",
                "File",
                "Link",
                "Type conflict",
                "Missing here",
            ),
            (
                NativeLanguage::Chinese,
                "目录",
                "文件",
                "链接",
                "类型冲突",
                "此侧缺失",
            ),
        ] {
            crate::i18n::set_language(language);
            assert_eq!(state_badge(Missing), ("−", missing));
            assert_eq!(state_badge(TypeConflict), ("≠", conflict));
            assert_eq!(state_badge(SameFiltered).0, "≈");
            assert_ne!(state_badge(SameFiltered).1, state_badge(Same).1);
            let compact = !FolderColumns::new(px(960.), 3, false).status_label;
            assert!(compact);
            for (kind, word) in [(Directory, folder), (File, file)] {
                assert_eq!(
                    cell_caption(Some(kind), TypeConflict, conflict, compact, None).as_deref(),
                    Some(format!("{word} · {conflict}").as_str())
                );
                assert_eq!(
                    cell_caption(Some(kind), TypeConflict, conflict, false, None).as_deref(),
                    Some(word)
                );
            }
            assert_eq!(
                cell_caption(None, Missing, missing, compact, None).as_deref(),
                Some(missing)
            );
            assert_eq!(cell_caption(None, Missing, missing, false, None), None);
            assert_eq!(cell_caption(Some(File), Same, "=", compact, None), None);
            assert_eq!(
                cell_caption(Some(File), Same, "=", compact, Some("src/main.rs")).as_deref(),
                Some("src/main.rs")
            );
            assert_eq!(
                cell_caption(Some(Symlink), Same, "=", false, Some("src/link")).as_deref(),
                Some(format!("{link} · src/link").as_str())
            );
        }
        crate::i18n::set_language(NativeLanguage::English);
    }
}

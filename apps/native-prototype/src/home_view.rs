use gpui_kit::{
    assets::IconName,
    component::{Icon, StyledExt, button::ButtonVariants},
    prelude::FluentBuilder,
    *,
};

use super::super::{FolderOpeningList, path_name};
use super::{Family, OpenMode, PathPicker, THREE, Workbench};
use crate::ui::{Palette, action};

fn mode_icon(mode: OpenMode) -> IconName {
    match mode {
        OpenMode::Auto | OpenMode::Saved => IconName::FileDiff,
        OpenMode::AutoFiles | OpenMode::Text => IconName::FileText,
        OpenMode::Merge => IconName::Columns3,
        OpenMode::Hex => IconName::Hash,
        OpenMode::Image => IconName::Image,
        OpenMode::Folder => IconName::Folder,
        OpenMode::Repository => IconName::GitBranch,
    }
}

impl Workbench {
    pub(in crate::workbench) fn home(
        &self,
        listing: Option<&FolderOpeningList>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_change = self.can_edit_home();
        let can_pick = can_change && !self.home.busy();
        let width = window.viewport_size().width;
        let wide = width >= px(620.);
        let recent_columns = if width >= px(880.) {
            3
        } else if width >= px(600.) {
            2
        } else {
            1
        };
        let chosen = self.home.slots.iter().flatten().count();
        let opened = self.reusable_home_tab(cx);
        let mode = (chosen >= 2)
            .then(|| self.home.resolved_mode().ok())
            .flatten();
        let status = if let Some(error) = &self.home.error {
            error.clone()
        } else if self.home.busy() {
            tr!("正在检查输入…", "Checking inputs…").into()
        } else if let Some(opening) = &self.opening {
            opening.status().into()
        } else if opened.is_some() && chosen == 2 && !self.home.pair_only() {
            if let Some(family @ (Family::Directories | Family::Archives)) = self.home.family() {
                super::family_required(family)
            } else if mode == Some(OpenMode::Folder) {
                tr!(
                    "可在空位再加一个目录或归档。",
                    "Add another folder or archive in the empty slot."
                )
                .into()
            } else {
                tr!(
                    "可在空位再加一个文件。三方合并时，中间为结果。",
                    "Add another file in the empty slot. The middle file is the three-way merge result."
                ).into()
            }
        } else if chosen != 0 {
            match (self.home.family(), chosen) {
                (Some(family @ (Family::Directories | Family::Archives)), 1) => {
                    super::family_required(family)
                }
                (Some(Family::Directories), _) => {
                    trf!("{chosen} 项目录对比", "{chosen} folder inputs")
                }
                (Some(Family::Archives), _) => {
                    trf!("{chosen} 项归档对比", "{chosen} archive inputs")
                }
                (Some(Family::Trees), 1) => {
                    tr!("再选择目录或归档。", "Choose another folder or archive.").into()
                }
                (Some(Family::Files), 1) => tr!("再选择一个文件。", "Choose another file.").into(),
                (Some(Family::Images), 1) => {
                    tr!("再选择一张图片。", "Choose another image.").into()
                }
                (Some(Family::Trees), _) => trf!("{chosen} 项目录对比", "{chosen} folder inputs"),
                (Some(Family::Files), 3) => tr!(
                    "三方合并 · 中间为结果",
                    "Three-way merge · result in the middle"
                )
                .into(),
                (Some(Family::Images), _) => tr!("两张图片", "Two images").into(),
                _ => tr!("两项文件对比", "Two file inputs").into(),
            }
        } else {
            String::new()
        };
        div().size_full().flex().justify_center().bg(p.bg).child(
            div()
                .id("home-composer")
                .w_full()
                .max_w(px(1184.))
                .h_full()
                .overflow_y_scroll()
                .px(if width >= px(620.) { px(32.) } else { px(16.) })
                .pt(if width >= px(620.) { px(32.) } else { px(20.) })
                .pb_6()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .size(px(60.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_lg()
                                .border_1()
                                .border_color(p.accent_border)
                                .bg(p.accent_bg)
                                .text_color(p.teal)
                                .child(Icon::new(IconName::FileDiff).size(px(30.))),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(if width >= px(880.) {
                                            px(32.)
                                        } else {
                                            px(26.)
                                        })
                                        .font_semibold()
                                        .child(tr!("开始比较", "Start a comparison")),
                                )
                                .child(div().text_color(p.muted).child(tr!(
                                    "从任意一格开始，选择或拖入两至三项，自动比较。",
                                    "Choose or drop two or three inputs, starting in any slot. Comparison opens automatically."
                                ))),
                        ),
                )
                .child(
                    div()
                        .id("home-dropzone")
                        .border_1()
                        .border_color(p.accent_border.opacity(0.65))
                        .rounded_lg()
                        .bg(p.paper)
                        .drag_over::<ExternalPaths>(move |style, _, _, _| {
                            style.bg(p.accent_bg).border_color(p.teal)
                        })
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .child(
                            div().flex().flex_wrap().gap_1().children(
                                [OpenMode::Auto, OpenMode::Text, OpenMode::Folder, OpenMode::Image, OpenMode::Hex]
                                    .into_iter().enumerate().map(|(index, mode)| {
                                        let selected = self.home.mode == mode;
                                        action(("home-mode", index), mode.label(), can_pick && self.opening.is_none())
                                            .ghost()
                                            .toggled(selected)
                                            .when(selected, |button| button.custom(p.selected(cx)))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.choose_home_mode(mode, window, cx);
                                            }))
                                    })
                            )
                        )
                        .child(
                            div()
                                .flex()
                                .when(!wide, |inputs| inputs.flex_col())
                                .gap_3()
                                .children(THREE.into_iter().map(|index| {
                                    self.home_slot(
                                        index,
                                        can_pick,
                                        can_change,
                                        opened.is_some(),
                                        p,
                                        cx,
                                    )
                                })),
                        )
                        .when(chosen > 0 || !status.is_empty(), |card| card.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(if self.home.error.is_some() {
                                            p.removed
                                        } else {
                                            p.muted
                                        })
                                        .child(status),
                                )
                                .children(opened.map(|id| {
                                    action("home-resume", tr!("返回比较", "Back to comparison"), can_pick)
                                        .icon(IconName::ArrowRight)
                                        .secondary()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if this.can_edit_home() && this.reusable_home_tab(cx) == Some(id) {
                                                this.select(Some(id), window, cx);
                                            }
                                        }))
                                }))
                                .children((opened.is_none() && mode.is_some()
                                    && can_pick && self.opening.is_none()).then(|| {
                                    action("home-retry", tr!("重试", "Retry"), true)
                                        .icon(IconName::RefreshCw)
                                        .secondary()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if this.can_edit_home() && !this.home.busy() && this.opening.is_none() {
                                                this.home.error = None;
                                                this.open_home_selection(window, cx);
                                            }
                                        }))
                                }))
                                .children((chosen > 0 || self.home.busy()).then(|| {
                                    action("home-clear", tr!("清空", "Clear"), can_change)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.change_home_selection(None, window, cx);
                                        }))
                                })),
                        )),
                )
                .children(listing.map(|list| list.render(p, true)))
                .when(!self.recent.is_empty(), |home| {
                    home.child(self.home_recent(p, recent_columns, cx))
                }),
        )
    }

    fn home_slot(
        &self,
        index: usize,
        can_pick: bool,
        can_change: bool,
        returning: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let choice = self.home.slot(index);
        let super::PickerTypes {
            folders,
            files,
            archives,
            images,
        } = self.home.picker_types(Some(index));
        let selected = choice.is_some();
        let available = choice.is_none() && returning;
        let empty_hint = if !files {
            tr!("拖入目录", "Drop a folder")
        } else if archives && !folders {
            tr!("拖入归档", "Drop an archive")
        } else if archives {
            tr!("拖入目录或归档", "Drop a folder or archive")
        } else if folders {
            tr!("拖入文件或目录", "Drop a file or folder")
        } else if images {
            tr!("拖入图片", "Drop an image")
        } else {
            tr!("拖入文件", "Drop a file")
        };
        let role = if self.home.mode == OpenMode::Merge
            || (self.home.slots.iter().all(Option::is_some)
                && self.home.family() == Some(Family::Files))
        {
            [
                tr!("本地", "Local"),
                tr!("结果", "Result"),
                tr!("远端", "Remote"),
            ][index]
        } else {
            [
                tr!("左侧", "Left"),
                tr!("中间", "Middle"),
                tr!("右侧", "Right"),
            ][index]
        };
        let file_label = if archives {
            tr!("归档…", "Archive…")
        } else if images {
            tr!("图片…", "Image…")
        } else {
            tr!("文件…", "File…")
        };
        let row = div()
            .id(("home-slot", index))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_1()
            .p_3()
            .min_h(px(108.))
            .rounded_md()
            .border_1()
            .border_color(if selected || available {
                p.accent_border
            } else {
                p.line
            })
            .bg(if available { p.accent_bg } else { p.inset })
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.bg(p.accent_bg).border_color(p.teal)
            })
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                this.assign_home(Some(index), paths.paths().to_vec(), window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_semibold()
                    .child(div().flex_1().child(role))
                    .children(selected.then(|| {
                        action(("clear-input", index), "×", can_change)
                            .ghost()
                            .compact()
                            .tooltip(tr!("移除输入", "Remove input"))
                            .accessibility_label(trf!("{role}：移除输入", "{role}: Remove input"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.change_home_selection(Some(index), window, cx);
                            }))
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(if let Some(choice) = choice {
                        let (icon, label) = choice.kind.visual();
                        div()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(Icon::new(icon).size(px(16.)).text_color(p.teal))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_semibold()
                                            .child(path_name(&choice.path)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .flex_shrink_0()
                                            .child(label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(choice.path.display().to_string()),
                            )
                    } else {
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(34.))
                            .child(Icon::new(IconName::Plus).size(px(16.)).text_color(p.teal))
                            .child(empty_hint)
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .children(folders.then(|| {
                        action(("pick-folder", index), tr!("目录…", "Folder…"), can_pick)
                            .icon(IconName::Folder)
                            .secondary()
                            .accessibility_label(trf!("{role}：目录…", "{role}: Folder…"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pick_home(PathPicker::Folders(Some(index)), window, cx)
                            }))
                    }))
                    .children(files.then(|| {
                        action(("pick-file", index), file_label, can_pick)
                            .icon(if archives {
                                IconName::Archive
                            } else if images {
                                IconName::Image
                            } else {
                                IconName::File
                            })
                            .secondary()
                            .accessibility_label(trf!(
                                "{role}：{file_label}",
                                "{role}: {file_label}"
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pick_home(PathPicker::Files(Some(index)), window, cx)
                            }))
                    })),
            );
        #[cfg(test)]
        let row = {
            let positions = self.home.bounds.clone();
            row.relative().child(
                canvas(
                    move |bounds, _, _| {
                        let mut slots = positions.get();
                        slots[index] = Some(bounds);
                        positions.set(slots);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
        };
        row
    }

    fn home_recent(&self, p: Palette, columns: usize, cx: &mut Context<Self>) -> Div {
        let count = self.recent.len().min(6);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .pt_2()
            .text_color(p.text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_semibold()
                            .child(tr!("最近比较", "Recent comparisons")),
                    )
                    .child(
                        action(
                            "clear-recent",
                            tr!("清除记录", "Clear history"),
                            self.opening.is_none() && !self.picker,
                        )
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.clear_recent(window, cx))),
                    ),
            )
            .children((0..count).step_by(columns).map(|start| {
                div()
                    .flex()
                    .gap_2()
                    .children((start..start + columns).map(|index| {
                        div().flex_1().min_w_0().children(
                            self.recent
                                .get(index)
                                .filter(|_| index < count)
                                .map(|request| {
                                    let request = request.clone();
                                    let title = request
                                        .paths
                                        .iter()
                                        .map(|path| path_name(path))
                                        .collect::<Vec<_>>()
                                        .join(" ↔ ");
                                    let paths = request
                                        .paths
                                        .iter()
                                        .map(|path| path.to_string_lossy())
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    action(("recent", index), title, self.can_open_recent())
                                        .icon(mode_icon(request.mode))
                                        .tooltip(format!("{}\n{paths}", request.mode.label()))
                                        .secondary()
                                        .h(px(30.))
                                        .w_full()
                                        .justify_start()
                                        .truncate()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_recent(request.clone(), window, cx)
                                        }))
                                }),
                        )
                    }))
            }))
    }
}

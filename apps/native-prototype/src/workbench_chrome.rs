use ccmp_config::native::NativeTheme;
use gpui_kit::{
    assets::IconName,
    component::{Icon, StyledExt, button::ButtonVariants},
    prelude::FluentBuilder,
    *,
};

use super::{OpenMode, Opening, Tab, TabView, Workbench, pair_format::PairFormat};
use crate::ui::{Palette, action, toolbar_icon};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct TabLayout {
    id: usize,
    index: usize,
    viewport: Bounds<Pixels>,
    item: Bounds<Pixels>,
}

impl TabLayout {
    fn hidden(self, offset: Pixels) -> bool {
        let tolerance = px(0.5);
        self.viewport.size.width >= self.item.size.width
            && (self.item.left() + offset < self.viewport.left() - tolerance
                || self.item.right() + offset > self.viewport.right() + tolerance)
    }
}

impl Tab {
    fn icon(&self, cx: &App) -> IconName {
        match &self.view {
            TabView::Text(view) if view.read(cx).merge.is_some() => IconName::Columns3,
            TabView::Text(_) => IconName::FileText,
            TabView::Hex(_) => IconName::Hash,
            TabView::Image(_) => IconName::Image,
            TabView::Folder(_) => IconName::Folder,
            TabView::Repository(_) => IconName::GitBranch,
        }
    }
}

impl Workbench {
    fn chrome_control(&self, control: impl IntoElement, _slot: usize) -> impl IntoElement {
        #[cfg(test)]
        return crate::ui::measure_control(control, self.chrome_bounds[_slot].clone());
        #[cfg(not(test))]
        control
    }

    pub(super) fn appbar(
        &self,
        active: Option<&Tab>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_export = self.can_launch_from_menu()
            && active.is_some_and(|tab| !tab.switching && tab.can_export(cx));
        let (theme_icon, theme_tip, next_theme) = match self.settings.data.theme {
            NativeTheme::System => (
                IconName::Monitor,
                tr!(
                    "主题：跟随系统，点击切换浅色",
                    "Theme: System · Switch to light"
                ),
                NativeTheme::Light,
            ),
            NativeTheme::Light => (
                IconName::Sun,
                tr!("主题：浅色，点击切换深色", "Theme: Light · Switch to dark"),
                NativeTheme::Dark,
            ),
            NativeTheme::Dark => (
                IconName::Moon,
                tr!("主题：深色，点击跟随系统", "Theme: Dark · Follow system"),
                NativeTheme::System,
            ),
        };
        let progress = if self.saving_close.is_some() {
            Some(tr!("正在保存…", "Saving…"))
        } else {
            self.opening.as_ref().map(Opening::status)
        };
        let show_brand = window.viewport_size().width >= px(560.);
        div()
            .h(px(44.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .bg(p.paper)
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .mr_1()
                    .font_semibold()
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(p.accent_bg)
                            .child(
                                Icon::new(IconName::Columns2)
                                    .size(px(15.))
                                    .text_color(p.teal),
                            ),
                    )
                    .when(show_brand, |brand| brand.child("CodeComparison")),
            )
            .child(self.chrome_control(self.compare_menu(cx), 6))
            .child(self.chrome_control(self.recent_menu(cx), 7))
            .children(
                active
                    .filter(|tab| self.can_resume_home_pair(tab, cx))
                    .map(|tab| {
                        let id = tab.id;
                        let button = toolbar_icon(
                            "add-input",
                            tr!("添加输入", "Add input"),
                            IconName::Plus,
                            self.can_launch_from_menu() && !tab.switching,
                        )
                        .when(window.viewport_size().width >= px(680.), |button| {
                            button.label(tr!("添加输入", "Add input"))
                        })
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.resume_home_pair(id, window, cx);
                            },
                        ));
                        #[cfg(test)]
                        return crate::ui::measure_control(button, self.add_input_bounds.clone());
                        #[cfg(not(test))]
                        button
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(p.muted)
                    .children(progress),
            )
            .when(
                self.opening.as_ref().is_some_and(Opening::can_cancel),
                |bar| {
                    bar.child(
                        self.chrome_control(
                            action("cancel-open", tr!("取消打开", "Cancel open"), true)
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_opening(cx))),
                            5,
                        ),
                    )
                },
            )
            .child(
                self.chrome_control(
                    toolbar_icon(
                        "save-cmp",
                        tr!("保存比较…", "Save comparison…"),
                        IconName::Save,
                        can_export,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.save_comparison(window, cx))),
                    0,
                ),
            )
            .child(
                self.chrome_control(
                    toolbar_icon(
                        "workbench-theme",
                        theme_tip,
                        theme_icon,
                        !self.settings.has_overlay(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_theme(next_theme, window, cx)
                    })),
                    1,
                ),
            )
            .child(
                self.chrome_control(
                    toolbar_icon(
                        "preferences",
                        tr!("偏好设置", "Preferences"),
                        IconName::Settings,
                        true,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.open_preferences(window, cx))),
                    2,
                ),
            )
            .child(
                self.chrome_control(
                    toolbar_icon(
                        "help",
                        tr!("帮助 (F1)", "Help (F1)"),
                        IconName::CircleQuestionMark,
                        true,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.open_help(window, cx))),
                    3,
                ),
            )
    }

    pub(super) fn tab_strip(
        &self,
        active: Option<&Tab>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let show_context_labels = window.viewport_size().width >= px(820.);
        let can_launch = self.can_launch_from_menu();
        let tab_width = (window.viewport_size().width - px(152.)).clamp(px(112.), px(240.));
        let context_button = |id, label, tip, icon, enabled| {
            if show_context_labels {
                action(id, label, enabled).icon(icon).ghost().tooltip(tip)
            } else {
                toolbar_icon(id, tip, icon, enabled)
            }
        };
        let folder_origin = active.and_then(|tab| self.folder_origin(tab));
        let selected = active.and_then(|tab| {
            self.tabs
                .iter()
                .position(|other| other.id == tab.id)
                .map(|index| (tab.id, index))
        });
        let layout = self.tab_layout.clone();
        let scroll = self.tab_scroll.clone();
        let owner = cx.weak_entity();
        div()
            .id("tab-strip")
            .h(px(34.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .bg(p.inset)
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .on_children_prepainted(move |_, window, _| {
                        let measured = selected.and_then(|(id, index)| {
                            Some(TabLayout {
                                id,
                                index,
                                viewport: scroll.bounds(),
                                item: scroll.bounds_for_item(index)?,
                            })
                        });
                        let previous = layout.replace(measured);
                        let Some(measured) = measured
                            .filter(|m| Some(*m) != previous && m.hidden(scroll.offset().x))
                        else {
                            return;
                        };
                        // GPUI resolves a reveal request before it records the viewport.
                        // Correct it after a layout change without snapping back during wheel scroll.
                        let owner = owner.clone();
                        window.on_next_frame(move |_, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if this.active == Some(measured.id)
                                    && this
                                        .tabs
                                        .get(measured.index)
                                        .is_some_and(|tab| tab.id == measured.id)
                                    && this.tab_layout.get() == Some(measured)
                                    && measured.hidden(this.tab_scroll.offset().x)
                                {
                                    this.tab_scroll.scroll_to_item(measured.index);
                                    cx.notify();
                                }
                            });
                        });
                    })
                    .id("tabs")
                    .h_full()
                    .flex()
                    .min_w_0()
                    .flex_shrink_1()
                    .items_end()
                    .gap_0p5()
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_scroll)
                    .children(self.tabs.iter().map(|tab| {
                        let id = tab.id;
                        let active = self.active == Some(id);
                        let dirty = tab.dirty(cx);
                        let title = tab.label(cx);
                        let close_label = trf!("关闭标签：{title}", "Close tab: {title}");
                        let accessible = if dirty {
                            trf!("{title}，有未保存的更改", "{title}, unsaved changes")
                        } else {
                            title.clone()
                        };
                        div()
                            .h(px(30.))
                            .max_w(tab_width)
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .pr_0p5()
                            .rounded_tl(px(6.))
                            .rounded_tr(px(6.))
                            .border_1()
                            .border_color(if active { p.line } else { p.inset })
                            .bg(if active { p.paper } else { p.inset })
                            .text_color(if active { p.text } else { p.muted })
                            .when(!active, |row| row.hover(|row| row.bg(p.bg)))
                            .child(
                                action(("select-tab", id), title, true)
                                    .ghost()
                                    .icon(tab.icon(cx))
                                    .min_w_0()
                                    .flex_shrink_1()
                                    .truncate()
                                    .accessibility_label(accessible.clone())
                                    .tooltip(accessible)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select(Some(id), window, cx)
                                    })),
                            )
                            .when(dirty, |row| {
                                row.child(
                                    div()
                                        .size(px(6.))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(p.teal)
                                        .mr_1(),
                                )
                            })
                            .child(
                                action(("close-tab", id), "×", !tab.busy(cx))
                                    .ghost()
                                    .compact()
                                    .tooltip(close_label.clone())
                                    .accessibility_label(close_label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.request_close(id, window, cx)
                                    })),
                            )
                    })),
            )
            .child(
                self.chrome_control(
                    toolbar_icon(
                        "home",
                        tr!("新比较标签页", "New comparison tab"),
                        IconName::Plus,
                        can_launch,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_comparison(OpenMode::Auto, None, window, cx)
                    })),
                    4,
                ),
            )
            .child(div().flex_1().min_w_0())
            .children(active.filter(|_| folder_origin.is_some()).map(|tab| {
                let id = tab.id;
                context_button(
                    "back-to-folder",
                    tr!("返回目录", "Back to folder"),
                    tr!("返回源目录 (Alt+Home)", "Back to source folder (Alt+Home)"),
                    IconName::FolderOpen,
                    can_launch,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.back_to_folder(id, window, cx);
                }))
            }))
            .children(active.filter(|tab| tab.offers_back_to_files()).map(|_| {
                context_button(
                    "back-to-files",
                    tr!("返回文件", "Back to files"),
                    tr!(
                        "返回最近使用的文件比较 (Alt+Shift+Home)",
                        "Return to the last file comparison (Alt+Shift+Home)"
                    ),
                    IconName::ArrowLeft,
                    can_launch,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.back_to_files(window, cx);
                }))
            }))
            .children(
                active
                    .and_then(|tab| Some((tab, tab.format_destination(cx)?)))
                    .map(|(tab, format)| {
                        let id = tab.id;
                        let label = if tab.switching {
                            tr!("正在切换格式…", "Switching format…")
                        } else {
                            format.label()
                        };
                        context_button(
                            "pair-format-switch",
                            label,
                            label,
                            match format {
                                PairFormat::Text => IconName::FileText,
                                PairFormat::Hex => IconName::Hash,
                            },
                            can_launch && !tab.busy(cx),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.switch_pair_format(id, format, window, cx)
                            },
                        ))
                    }),
            )
    }
}

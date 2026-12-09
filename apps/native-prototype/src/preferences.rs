use std::{sync::Arc, time::Duration};

use ccmp_config::native::{
    ComparePreferences, FolderPreferences, NativeLanguage, NativeSettings, NativeTheme,
    RecentComparison, SettingsFile, TextPreferences, WindowPlacement,
};
use ccmp_service::{
    FolderScanOptions, parse_exclusion_patterns,
    text_tools::{self, FilterListFormat, FilterValidationError},
};
use gpui_kit::{
    base::FocusTrapElement as _,
    component::{
        ActiveTheme, StyledExt, Theme, ThemeMode,
        button::ButtonVariants,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
    },
    prelude::FluentBuilder,
    *,
};

use super::{DialogReturnFocus, OpenRequest, TabView, Workbench};
use crate::ui::{Palette, action};

pub(crate) enum PreferencesChanged {
    Text(TextPreferences),
    Compare(ComparePreferences),
    Folder(FolderPreferences),
}

pub(crate) fn scan_options(prefs: &FolderPreferences) -> FolderScanOptions {
    FolderScanOptions {
        ignore_case: prefs.ignore_case,
        ignore_symlinks: prefs.ignore_symlinks,
        shallow: prefs.shallow,
        time_resolution_ms: prefs.time_resolution_ms.min(i64::MAX as u64) as i64,
        excludes: prefs.excludes.clone(),
        ..Default::default()
    }
}

pub(crate) struct SettingsState {
    pub(crate) data: NativeSettings,
    store: Option<Arc<SettingsFile>>,
    generation: u64,
    scheduled: Option<Task<()>>,
    error: Option<SettingsError>,
    overlay: Option<Overlay>,
}

impl SettingsState {
    pub(crate) fn load(file: Option<SettingsFile>) -> Self {
        let (data, error) = match file.as_ref().map(SettingsFile::read) {
            Some(Ok(data)) => (data, None),
            Some(Err(error)) => (NativeSettings::default(), Some(SettingsError::Read(error))),
            None => (NativeSettings::default(), None),
        };
        Self {
            data,
            store: file.map(Arc::new),
            generation: 0,
            scheduled: None,
            error,
            overlay: None,
        }
    }

    pub(crate) fn bounds(&self, cx: &App) -> WindowBounds {
        let default = || WindowBounds::centered(size(px(1200.), px(740.)), cx);
        let Some(saved) = self.data.window.filter(|saved| saved.is_valid()) else {
            return default();
        };
        let displays = cx.displays();
        let title = point(px(saved.x + 36.), px(saved.y + 16.));
        let original_display = displays
            .iter()
            .find(|display| display.bounds().contains(&title));
        let bounds = if let Some(display) = original_display.or_else(|| displays.first()) {
            let display = display.visible_bounds();
            let extent = size(
                px(saved.width).min(display.size.width),
                px(saved.height).min(display.size.height),
            );
            let origin = if original_display.is_some() {
                point(
                    px(saved.x).clamp(display.left(), display.right() - extent.width),
                    px(saved.y).clamp(display.top(), display.bottom() - extent.height),
                )
            } else {
                point(
                    display.left() + (display.size.width - extent.width) / 2.,
                    display.top() + (display.size.height - extent.height) / 2.,
                )
            };
            Bounds::new(origin, extent)
        } else {
            Bounds::new(
                point(px(saved.x), px(saved.y)),
                size(px(saved.width), px(saved.height)),
            )
        };
        if saved.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }
    }

    pub(super) fn has_overlay(&self) -> bool {
        self.overlay.is_some()
    }

    pub(super) fn overlay_focus(&self) -> Option<&FocusHandle> {
        Some(match self.overlay.as_ref()? {
            Overlay::Preferences(panel) => &panel.focus,
            Overlay::Help { focus, .. } => focus,
        })
    }

    pub(super) fn apply_theme(&self, window: &mut Window, cx: &mut App) {
        let desired = match self.data.theme {
            NativeTheme::System => ThemeMode::from(window.appearance()),
            NativeTheme::Light => ThemeMode::Light,
            NativeTheme::Dark => ThemeMode::Dark,
        };
        if cx.theme().mode != desired {
            Theme::change(desired, Some(window), cx);
        }
        let tint = self
            .data
            .text
            .active_line
            .then(|| Hsla::from(Palette::current(cx).teal).opacity(0.10));
        if cx.theme().highlight_theme.style.editor_active_line != tint {
            Theme::update(cx, |theme| {
                Arc::make_mut(&mut theme.highlight_theme)
                    .style
                    .editor_active_line = tint
            });
        }
    }

    fn capture_bounds(&mut self, window: &Window) -> bool {
        let current = window.window_bounds();
        if matches!(current, WindowBounds::Fullscreen(_)) {
            return false;
        }
        let bounds = current.get_bounds();
        let placement = WindowPlacement {
            x: bounds.origin.x.as_f32(),
            y: bounds.origin.y.as_f32(),
            width: bounds.size.width.as_f32(),
            height: bounds.size.height.as_f32(),
            maximized: matches!(current, WindowBounds::Maximized(_)),
        };
        if !placement.is_valid() || self.data.window == Some(placement) {
            return false;
        }
        self.data.window = Some(placement);
        true
    }
}

enum SettingsError {
    Read(String),
    Write(String),
}

impl SettingsError {
    fn message(&self) -> String {
        match self {
            Self::Read(error) => trf!(
                "无法读取偏好：{error}",
                "Could not read preferences: {error}"
            ),
            Self::Write(error) => trf!(
                "无法保存偏好：{error}",
                "Could not save preferences: {error}"
            ),
        }
    }
}

enum Overlay {
    Preferences(PreferencesPanel),
    Help {
        focus: FocusHandle,
        return_focus: DialogReturnFocus,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Text,
    Compare,
    Folder,
}

struct PreferencesPanel {
    focus: FocusHandle,
    return_focus: DialogReturnFocus,
    page: Page,
    filters: Entity<TextareaState>,
    filter_focus: FocusHandle,
    _apply_filters_on_blur: Subscription,
    excludes: Entity<InputState>,
    _apply_excludes: Subscription,
    validating_filters: bool,
    close_after_filter: bool,
    error: Option<FilterValidationError>,
}

impl Workbench {
    pub(super) fn observe_preferences(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        self.settings.apply_theme(window, cx);
        vec![
            cx.observe_window_appearance(window, |this, window, cx| {
                this.settings.apply_theme(window, cx)
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.settings.capture_bounds(window) {
                    this.schedule_settings(window, cx);
                }
            }),
        ]
    }

    pub(super) fn schedule_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.settings.store.clone() else {
            return;
        };
        self.settings.generation += 1;
        let generation = self.settings.generation;
        let snapshot = self.settings.data.clone();
        let delay = cx.background_executor().timer(Duration::from_millis(220));
        self.settings.scheduled = Some(cx.spawn_in(window, async move |this, cx| {
            delay.await;
            let result = cx
                .background_spawn(async move { store.write(generation, &snapshot) })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.settings.generation == generation {
                    this.settings.error = result.err().map(SettingsError::Write);
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn flush_settings(&mut self, window: &Window) {
        if self.settings.capture_bounds(window) {
            self.settings.generation += 1;
        }
        self.settings.scheduled = None;
        if self.settings.generation > 0 {
            if let Some(store) = &self.settings.store {
                self.settings.error = store
                    .write(self.settings.generation, &self.settings.data)
                    .err()
                    .map(SettingsError::Write);
            }
        }
    }

    pub(super) fn remember_recent(
        &mut self,
        entry: RecentComparison,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.settings.data.recent.clone();
        self.settings.data.remember(entry);
        if previous != self.settings.data.recent {
            self.recent = self
                .settings
                .data
                .recent
                .iter()
                .map(OpenRequest::from_recent)
                .collect();
            self.schedule_settings(window, cx);
        }
    }

    pub(super) fn clear_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recent.clear();
        self.settings.data.recent.clear();
        self.schedule_settings(window, cx);
        cx.notify();
    }

    pub(super) fn set_theme(
        &mut self,
        theme: NativeTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.data.theme != theme {
            self.settings.data.theme = theme;
            self.settings.apply_theme(window, cx);
            self.schedule_settings(window, cx);
            cx.notify();
        }
    }

    pub(super) fn set_language(
        &mut self,
        language: NativeLanguage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.data.language == language {
            return;
        }
        self.settings.data.language = language;
        crate::i18n::set_language(language);
        for tab in &self.tabs {
            if let Some(view) = tab.text() {
                view.update(cx, |view, cx| {
                    view.relabel_search_inputs(window, cx);
                    view.relabel_text_command_inputs(window, cx);
                    cx.notify();
                });
            }
            match &tab.view {
                TabView::Text(_) => {}
                TabView::Folder(view) => view.update(cx, |view, cx| {
                    view.relabel_inputs(window, cx);
                    cx.notify();
                }),
                TabView::Repository(view) => view.update(cx, |view, cx| {
                    view.relabel_inputs(window, cx);
                    cx.notify();
                }),
                TabView::Image(view) => view.update(cx, |_, cx| cx.notify()),
                TabView::Hex(view) => view.update(cx, |_, cx| cx.notify()),
            }
        }
        self.schedule_settings(window, cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(super) fn apply_preferences(
        &mut self,
        change: &PreferencesChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match change {
            PreferencesChanged::Text(text) if self.settings.data.text != *text => {
                let change_line = self.settings.data.text.active_line != text.active_line;
                self.settings.data.text = *text;
                if change_line {
                    self.settings.apply_theme(window, cx);
                }
                for tab in &self.tabs {
                    if let Some(view) = tab.text() {
                        view.update(cx, |view, cx| view.apply_display(*text, window, cx));
                    }
                }
            }
            PreferencesChanged::Compare(compare) if self.settings.data.compare != *compare => {
                self.settings.data.compare = compare.clone();
                for tab in &self.tabs {
                    if let Some(view) = tab.text() {
                        view.update(cx, |view, cx| view.apply_compare(compare, window, cx));
                    }
                }
            }
            PreferencesChanged::Folder(folder) => {
                self.apply_folder_preferences(folder, true, window, cx);
                return;
            }
            _ => return,
        }
        self.schedule_settings(window, cx);
        cx.notify();
    }

    pub(super) fn apply_folder_preferences(
        &mut self,
        folder: &FolderPreferences,
        refresh_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.data.folder == *folder {
            return;
        }
        let previous_excludes = &self.settings.data.folder.excludes;
        if previous_excludes != &folder.excludes
            && let Some(Overlay::Preferences(panel)) = &self.settings.overlay
        {
            // Another control may have applied rules as this panel opened.
            // Advance the untouched field without replacing a draft.
            panel.excludes.update(cx, |input, cx| {
                if input.marked_text_range(window, cx).is_none()
                    && input.value().as_str() == previous_excludes.join(", ")
                {
                    input.set_value(folder.excludes.join(", "), window, cx);
                }
            });
        }
        self.settings.data.folder.clone_from(folder);
        self.restart_opening_folder_if_rules_changed(cx);
        for tab in &self.tabs {
            if let TabView::Folder(view) = &tab.view {
                let rescan = refresh_active && self.active == Some(tab.id);
                view.update(cx, |view, cx| {
                    view.apply_preferences(folder, rescan, window, cx)
                });
            }
        }
        self.schedule_settings(window, cx);
        cx.notify();
    }

    pub(super) fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_close.is_some() || self.settings.has_overlay() {
            return;
        }
        let return_focus = self.capture_dialog_focus(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let filter_text = self.settings.data.compare.filters.join("\n");
        let filters = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 5)
                .default_value(filter_text)
        });
        let filter_focus = cx.focus_handle();
        let filter_input = filters.clone();
        let apply_filters_on_blur =
            cx.on_focus_out(&filter_focus, window, move |view, _, window, cx| {
                if matches!(&view.settings.overlay, Some(Overlay::Preferences(panel)) if panel.filters == filter_input)
                {
                    view.apply_filter_draft(FilterListFormat::Lines, false, window, cx);
                }
            });
        let exclusions = self.settings.data.folder.excludes.join(", ");
        let excludes = cx.new(|cx| InputState::new(window, cx).default_value(exclusions));
        let apply_excludes = cx.subscribe_in(
            &excludes,
            window,
            |view, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
                    && matches!(&view.settings.overlay, Some(Overlay::Preferences(panel)) if &panel.excludes == input)
                {
                    view.apply_exclusion_draft(window, cx);
                }
            },
        );
        self.settings.overlay = Some(Overlay::Preferences(PreferencesPanel {
            focus,
            return_focus,
            page: Page::Text,
            validating_filters: false,
            close_after_filter: false,
            error: None,
            filters,
            filter_focus,
            _apply_filters_on_blur: apply_filters_on_blur,
            excludes,
            _apply_excludes: apply_excludes,
        }));
        cx.notify();
    }

    pub(super) fn open_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_close.is_some() {
            return;
        }
        if matches!(&self.settings.overlay, Some(Overlay::Help { .. })) {
            self.close_overlay(window, cx);
            return;
        }
        if self.settings.has_overlay() {
            return;
        }
        let return_focus = self.capture_dialog_focus(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.settings.overlay = Some(Overlay::Help {
            focus,
            return_focus,
        });
        cx.notify();
    }

    pub(super) fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dismiss_close_prompt(window, cx) {
            return true;
        }
        let Some(overlay) = self.settings.overlay.take() else {
            return false;
        };
        let return_focus = match overlay {
            Overlay::Preferences(panel) => panel.return_focus,
            Overlay::Help { return_focus, .. } => return_focus,
        };
        self.restore_dialog_focus(&return_focus, window, cx);
        cx.notify();
        true
    }

    fn finish_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_exclusion_draft(window, cx);
        if !self.apply_filter_draft(FilterListFormat::Lines, true, window, cx) {
            self.close_overlay(window, cx);
        }
    }

    fn change_text(
        &mut self,
        change: impl FnOnce(&mut TextPreferences),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut text = self.settings.data.text;
        change(&mut text);
        self.apply_preferences(&PreferencesChanged::Text(text), window, cx);
    }

    fn change_compare(
        &mut self,
        change: impl FnOnce(&mut ComparePreferences),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut compare = self.settings.data.compare.clone();
        change(&mut compare);
        self.apply_preferences(&PreferencesChanged::Compare(compare), window, cx);
    }

    fn change_folder(
        &mut self,
        change: impl FnOnce(&mut FolderPreferences),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut folder = self.settings.data.folder.clone();
        change(&mut folder);
        self.apply_preferences(&PreferencesChanged::Folder(folder), window, cx);
    }

    fn apply_exclusion_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Preferences(panel)) = &self.settings.overlay else {
            return;
        };
        let draft = panel.excludes.update(cx, |input, cx| {
            input
                .marked_text_range(window, cx)
                .is_none()
                .then(|| input.value())
        });
        if let Some(draft) = draft
            && draft.as_str() != self.settings.data.folder.excludes.join(", ")
        {
            let excludes = parse_exclusion_patterns(draft.as_str());
            self.change_folder(|folder| folder.excludes = excludes, window, cx);
        }
    }

    /// Returns true when validation will decide whether a requested close can proceed.
    fn apply_filter_draft(
        &mut self,
        format: FilterListFormat,
        close_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Overlay::Preferences(panel)) = &mut self.settings.overlay else {
            return false;
        };
        if panel.validating_filters {
            panel.close_after_filter |= close_after;
            return true;
        }
        let input = panel.filters.clone();
        let draft = input.update(cx, |input, cx| {
            input
                .marked_text_range(window, cx)
                .is_none()
                .then(|| input.value())
        });
        let Some(draft) = draft else {
            return false;
        };
        let previous = &self.settings.data.compare.filters;
        if format == FilterListFormat::Lines && draft.as_str() == previous.join("\n") {
            if panel.error.take().is_some() {
                cx.notify();
            }
            return false;
        }
        let previous = previous.clone();
        panel.validating_filters = true;
        panel.close_after_filter = close_after;
        panel.error = None;
        let checked = draft.clone();
        let work =
            cx.background_spawn(async move { text_tools::validated_filters(&checked, format) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(Overlay::Preferences(panel)) = &mut this.settings.overlay else {
                    return;
                };
                if panel.filters != input {
                    return;
                }
                panel.validating_filters = false;
                let close_after = std::mem::take(&mut panel.close_after_filter);
                if input.read(cx).value() != draft || this.settings.data.compare.filters != previous
                {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(filters) => {
                        if format == FilterListFormat::Commas {
                            input.update(cx, |input, cx| {
                                input.set_value(filters.join("\n"), window, cx)
                            });
                        }
                        this.change_compare(|prefs| prefs.filters = filters, window, cx);
                        if close_after {
                            this.close_overlay(window, cx);
                        }
                    }
                    Err(error) => {
                        if close_after {
                            panel.page = Page::Compare;
                        }
                        panel.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    fn reset_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_language(NativeLanguage::System, window, cx);
        self.set_theme(NativeTheme::System, window, cx);
        self.apply_preferences(
            &PreferencesChanged::Text(TextPreferences::default()),
            window,
            cx,
        );
        self.apply_preferences(
            &PreferencesChanged::Compare(ComparePreferences::default()),
            window,
            cx,
        );
        self.apply_preferences(
            &PreferencesChanged::Folder(FolderPreferences::default()),
            window,
            cx,
        );
        if let Some(Overlay::Preferences(panel)) = &mut self.settings.overlay {
            panel.close_after_filter = false;
            panel
                .filters
                .update(cx, |input, cx| input.set_value("", window, cx));
            panel
                .excludes
                .update(cx, |input, cx| input.set_value("", window, cx));
            panel.error = None;
        }
        cx.notify();
    }

    pub(super) fn render_overlay(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let close = self.confirm_close.as_ref();
        let (title, focus, body) = if let Some(prompt) = close {
            (
                tr!("未保存的修改", "Unsaved changes"),
                &prompt.focus,
                self.render_close_prompt(prompt, p, cx),
            )
        } else {
            match self.settings.overlay.as_ref()? {
                Overlay::Preferences(panel) => (
                    tr!("偏好设置", "Preferences"),
                    &panel.focus,
                    self.render_preferences(panel, p, cx),
                ),
                Overlay::Help { focus, .. } => {
                    (tr!("帮助与关于", "Help and about"), focus, help_body(p))
                }
            }
        };
        let overlay = div()
            .id("workbench-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .bg(Hsla::from(p.text).opacity(0.14))
            .p_3()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(670.))
                    .max_h_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .bg(p.paper)
                    .rounded_md()
                    .border_1()
                    .border_color(p.line)
                    .shadow_md()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .py_2()
                            .border_b_1()
                            .border_color(p.line)
                            .flex_shrink_0()
                            .child(div().font_semibold().flex_1().child(title))
                            .when(close.is_none(), |header| {
                                header.child(
                                    action("overlay-close", tr!("关闭", "Close"), true)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_overlay(window, cx);
                                        })),
                                )
                            }),
                    )
                    .child(body),
            );
        Some(
            overlay
                .role(if close.is_some() {
                    Role::AlertDialog
                } else {
                    Role::Dialog
                })
                .aria_label(title)
                .focus_trap("workbench-dialog-focus", focus)
                .into_any_element(),
        )
    }

    fn render_preferences(
        &self,
        panel: &PreferencesPanel,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let body = match panel.page {
            Page::Text => self.render_text_preferences(p, cx),
            Page::Compare => self.render_compare_preferences(panel, p, cx),
            Page::Folder => self.render_folder_preferences(panel, p, cx),
        };
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .gap_1()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(p.line)
                    .flex_shrink_0()
                    .children(
                        [
                            (Page::Text, tr!("显示", "Display")),
                            (Page::Compare, tr!("比较", "Comparison")),
                            (Page::Folder, tr!("目录", "Folder")),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (page, label))| {
                            choice(("prefs-section", i), label, panel.page == page).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(Overlay::Preferences(panel)) =
                                        &mut this.settings.overlay
                                    {
                                        panel.page = page;
                                        cx.notify();
                                    }
                                }),
                            )
                        }),
                    ),
            )
            .child(
                div()
                    .id("prefs-scroll")
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(body),
            )
            .children(self.settings.error.as_ref().map(|error| {
                div()
                    .px_4()
                    .text_xs()
                    .text_color(p.removed)
                    .child(error.message())
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(p.line)
                    .flex_shrink_0()
                    .child(
                        action("prefs-reset", tr!("恢复默认", "Reset to defaults"), true)
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_preferences(window, cx)
                            })),
                    )
                    .child(
                        action("prefs-done", tr!("完成", "Done"), true)
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_preferences(window, cx);
                            })),
                    ),
            )
    }

    fn render_text_preferences(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let view = self.settings.data.text;
        let toggles: [(&'static str, bool, fn(&mut TextPreferences)); 7] = [
            (tr!("折行", "Wrap lines"), view.wrap, |view| {
                view.wrap = !view.wrap
            }),
            (tr!("行号", "Line numbers"), view.line_numbers, |view| {
                view.line_numbers = !view.line_numbers
            }),
            (tr!("当前行", "Active line"), view.active_line, |view| {
                view.active_line = !view.active_line
            }),
            (tr!("空白字符", "Whitespace"), view.whitespace, |view| {
                view.whitespace = !view.whitespace
            }),
            (
                tr!("语法着色", "Syntax highlighting"),
                view.syntax_highlight,
                |view| view.syntax_highlight = !view.syntax_highlight,
            ),
            (
                tr!("行内差异", "Inline changes"),
                view.inline_changes,
                |view| view.inline_changes = !view.inline_changes,
            ),
            (
                tr!("差异概览", "Change overview"),
                view.overview,
                |view| view.overview = !view.overview,
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                row(tr!("语言", "Language"), p).children(
                    [
                        (NativeLanguage::System, tr!("跟随系统", "Follow system")),
                        (NativeLanguage::Chinese, "简体中文"),
                        (NativeLanguage::English, "English"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (language, label))| {
                        choice(
                            ("prefs-language", i),
                            label,
                            self.settings.data.language == language,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.set_language(language, window, cx),
                        ))
                    }),
                ),
            )
            .child(
                row(tr!("主题", "Theme"), p).children(
                    [
                        (NativeTheme::System, tr!("跟随系统", "Follow system")),
                        (NativeTheme::Light, tr!("浅色", "Light")),
                        (NativeTheme::Dark, tr!("深色", "Dark")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (theme, label))| {
                        choice(("prefs-theme", i), label, self.settings.data.theme == theme)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_theme(theme, window, cx)
                            }))
                    }),
                ),
            )
            .child(
                row(tr!("编辑器", "Editor"), p).children(toggles.into_iter().enumerate().map(
                    |(i, (label, selected, change))| {
                        choice(("prefs-editor", i), label, selected).on_click(cx.listener(
                            move |this, _, window, cx| this.change_text(change, window, cx),
                        ))
                    },
                )),
            )
            .child(
                row(tr!("字号", "Font size"), p)
                    .child(
                        action("font-minus", "−", view.font_size > 10)
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.change_text(
                                    |view| {
                                        view.font_size = view.font_size.saturating_sub(1).max(10)
                                    },
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        div()
                            .font_semibold()
                            .child(format!("{} px", view.font_size)),
                    )
                    .child(
                        action("font-plus", "+", view.font_size < 28)
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.change_text(
                                    |view| view.font_size = (view.font_size + 1).min(28),
                                    window,
                                    cx,
                                )
                            })),
                    ),
            )
            .child(row(tr!("制表宽度", "Tab width"), p).children(
                [2u8, 4, 8].into_iter().enumerate().map(|(i, width)| {
                    choice(("prefs-tab", i), width.to_string(), view.tab_width == width).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.change_text(|view| view.tab_width = width, window, cx)
                        }),
                    )
                }),
            ))
    }

    fn render_compare_preferences(
        &self,
        panel: &PreferencesPanel,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let compare = &self.settings.data.compare;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                row(tr!("比较规则", "Comparison rules"), p)
                    .child(
                        choice(
                            "prefs-eol",
                            tr!("严格区分换行符", "Compare line endings exactly"),
                            compare.strict_eol,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.change_compare(
                                |compare| compare.strict_eol = !compare.strict_eol,
                                window,
                                cx,
                            )
                        })),
                    )
                    .child(
                        choice(
                            "prefs-blanks",
                            tr!("忽略空行", "Ignore blank lines"),
                            compare.ignore_blank,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.change_compare(
                                |compare| compare.ignore_blank = !compare.ignore_blank,
                                window,
                                cx,
                            )
                        })),
                    ),
            )
            .child(
                div()
                    // Keep both Apply modes inside the focus group so choosing
                    // the comma import doesn't first submit the draft as lines.
                    .track_focus(&panel.filter_focus)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_xs().text_color(p.muted).child(tr!(
                        "文本过滤 · 每行一条正则表达式",
                        "Text filters · One regular expression per line"
                    )))
                    .child(
                        Textarea::new(&panel.filters)
                            .aria_label(tr!("文本过滤规则", "Text filters"))
                            .disabled(panel.validating_filters),
                    )
                    .children(panel.error.as_ref().map(|error| {
                        div()
                            .text_xs()
                            .text_color(p.removed)
                            .child(crate::text_commands::filter_error_message(error))
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap_1()
                            .child(
                                action(
                                    "prefs-filters-apply-commas",
                                    tr!("按逗号应用", "Apply comma-separated"),
                                    !panel.validating_filters,
                                )
                                .ghost()
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.apply_filter_draft(
                                            FilterListFormat::Commas,
                                            false,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            )
                            .child(
                                action(
                                    "prefs-filters-apply",
                                    tr!("应用过滤", "Apply filters"),
                                    !panel.validating_filters,
                                )
                                .ghost()
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.apply_filter_draft(
                                            FilterListFormat::Lines,
                                            false,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            ),
                    ),
            )
    }

    fn render_folder_preferences(
        &self,
        panel: &PreferencesPanel,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let folder = &self.settings.data.folder;
        let toggles: [(&'static str, bool, fn(&mut FolderPreferences)); 5] = [
            (
                tr!("忽略大小写", "Ignore case"),
                folder.ignore_case,
                |folder| folder.ignore_case = !folder.ignore_case,
            ),
            (
                tr!("忽略符号链接", "Ignore symbolic links"),
                folder.ignore_symlinks,
                |folder| folder.ignore_symlinks = !folder.ignore_symlinks,
            ),
            (
                tr!("只比较元数据", "Compare metadata only"),
                folder.shallow,
                |folder| folder.shallow = !folder.shallow,
            ),
            (tr!("ISO 时间", "ISO dates"), folder.iso_dates, |folder| {
                folder.iso_dates = !folder.iso_dates
            }),
            (
                tr!("权限列", "Permissions column"),
                folder.show_permissions,
                |folder| folder.show_permissions = !folder.show_permissions,
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                row(tr!("目录设置", "Folder settings"), p).children(
                    toggles
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, selected, change))| {
                            choice(("prefs-folder", i), label, selected).on_click(cx.listener(
                                move |this, _, window, cx| this.change_folder(change, window, cx),
                            ))
                        }),
                ),
            )
            .child(row(tr!("时间容差", "Timestamp tolerance"), p).children(
                [1, 100, 1000, 2000].into_iter().enumerate().map(|(i, ms)| {
                    choice(
                        ("prefs-resolution", i),
                        format!("{ms} ms"),
                        folder.time_resolution_ms == ms,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change_folder(|folder| folder.time_resolution_ms = ms, window, cx)
                    }))
                }),
            ))
            .child(div().text_xs().text_color(p.muted).child(tr!(
                "排除规则 · 例如 build/、*.{log,tmp}",
                "Exclusion patterns · e.g. build/, *.{log,tmp}"
            )))
            .child(Input::new(&panel.excludes).aria_label(tr!("排除模式", "Exclusion patterns")))
            .child(
                div().flex().justify_end().child(
                    action(
                        "prefs-excludes-apply",
                        tr!("应用排除规则", "Apply exclusions"),
                        true,
                    )
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_exclusion_draft(window, cx)
                    })),
                ),
            )
            .child(div().text_xs().text_color(p.muted).child(tr!(
                "当前目录自动按新规则扫描，其余目录在刷新时采用新规则。",
                "The active folder comparison rescans with new rules. Other tabs apply them on refresh."
            )))
    }
}

fn choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
) -> gpui_kit::component::button::Button {
    let button = action(id, label, true);
    if on { button.primary() } else { button.ghost() }
}

fn row(label: &'static str, p: Palette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(div().w(px(76.)).text_xs().text_color(p.muted).child(label))
}

fn help_body(p: Palette) -> Div {
    let primary = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let keys = [
        (
            format!("{primary}+N / {primary}+W"),
            tr!("新建比较 / 关闭标签", "New comparison / Close tab"),
        ),
        ("Ctrl+Tab".into(), tr!("切换标签", "Switch tabs")),
        (
            "Alt+Home".into(),
            tr!(
                "返回打开文件的目录比较",
                "Back to the source folder comparison"
            ),
        ),
        (
            format!("{primary}+S"),
            tr!(
                "保存当前比较的所有修改",
                "Save all changes in this comparison"
            ),
        ),
        (
            format!("{primary}+F / {primary}+Shift+F"),
            tr!("查找当前栏 / 所有栏", "Find in active pane / All panes"),
        ),
        (
            if cfg!(target_os = "macos") {
                "⌘+⌥+F"
            } else {
                "Ctrl+H"
            }
            .into(),
            tr!("在当前栏查找并替换", "Find and replace in the active pane"),
        ),
        (
            format!("F3 / Shift+F3 · {primary}+G / {primary}+Shift+G"),
            tr!("下一个 / 上一个匹配", "Next / previous match"),
        ),
        (
            format!("{primary}+D / {primary}+Shift+L"),
            tr!(
                "编辑器：加入下一处 / 选中全部相同文本",
                "Editor: Add next / select all occurrences"
            ),
        ),
        (
            if cfg!(target_os = "macos") {
                "⌘+U / ⌘+Shift+U"
            } else {
                "Ctrl+U / Alt+U"
            }
            .into(),
            tr!(
                "撤销 / 重做光标与选区变化",
                "Undo / redo caret and selection moves"
            ),
        ),
        (
            if cfg!(target_os = "macos") {
                "Alt+Shift+M"
            } else {
                "Ctrl+M"
            }
            .into(),
            tr!(
                "切换当前栏的 Tab 缩进或焦点导航",
                "Toggle Tab indentation or focus navigation in this pane"
            ),
        ),
        (
            "Esc, Tab / Esc, Shift+Tab".into(),
            tr!(
                "从编辑器移到下一个或上一个控件",
                "Move from the editor to the next or previous control"
            ),
        ),
        (format!("{primary}+Alt+G"), tr!("转到行", "Go to line")),
        (
            "Shift+F10".into(),
            tr!("编辑器：打开编辑菜单", "Editor: Open edit menu"),
        ),
        (
            "Page Up / Page Down".into(),
            tr!(
                "编辑器：按屏移动；加 Shift 扩选",
                "Editor: Move by a page; add Shift to extend"
            ),
        ),
        (
            format!("{primary}+I"),
            tr!("扩大到外层语法结构", "Select the enclosing syntax"),
        ),
        (
            format!("{primary}+Alt+\\"),
            tr!(
                "按语法调整选中行的缩进",
                "Reindent selected lines using syntax"
            ),
        ),
        (
            if cfg!(target_os = "macos") {
                "Ctrl+← / → · Shift"
            } else {
                "Alt+← / → · Shift"
            }
            .into(),
            tr!(
                "编辑器：跳到语法边界；加 Shift 扩展选区",
                "Editor: Move by syntax; add Shift to extend"
            ),
        ),
        (
            if cfg!(target_os = "macos") {
                "Ctrl+L"
            } else {
                "Alt+L"
            }
            .into(),
            tr!("选中整行", "Select entire lines"),
        ),
        (
            "Alt+Shift+↑ / Alt+Shift+↓".into(),
            tr!("向上 / 向下复制所选行", "Duplicate lines up / down"),
        ),
        (
            format!("{primary}+Shift+K / {primary}+Enter"),
            tr!(
                "删除所选行 / 在下方插入空行",
                "Delete lines / Insert a blank line below"
            ),
        ),
        (
            "Alt+↑ / Alt+↓".into(),
            tr!(
                "移动所选行；无法移动时跳转差异",
                "Move selected lines; otherwise jump to a change"
            ),
        ),
        (
            format!("{primary}+E / {primary}+D"),
            tr!(
                "上一个差异 / 下一个差异（编辑器外）",
                "Previous change / next change (outside the editor)"
            ),
        ),
        (
            format!(
                "{primary}+/ / {}",
                if cfg!(target_os = "macos") {
                    "Ctrl+Shift+A"
                } else {
                    "Alt+A"
                }
            ),
            tr!(
                "切换注释 / 切换块注释",
                "Toggle comment / toggle block comment"
            ),
        ),
        (
            format!("{primary}+Shift+\\"),
            tr!("跳到匹配括号", "Go to matching bracket"),
        ),
        (
            "Alt+← / Alt+→".into(),
            tr!(
                "文本：向左 / 向右复制整份（编辑器外）",
                "Text: copy entire file left / right (outside the editor)"
            ),
        ),
        (
            "Alt+\\ / Alt+Delete".into(),
            tr!(
                "交换左右 / 移入回收站",
                "Swap left and right / Move to Recycle Bin"
            ),
        ),
        (
            format!("{primary}+Shift+M"),
            tr!("三方自动合并", "Automatic three-way merge"),
        ),
        (
            "↑ / ↓ · Home / End · Enter".into(),
            tr!(
                "差异列表：选择差异，按 Enter 返回编辑器",
                "Changes list: select a change, then press Enter to edit"
            ),
        ),
        (
            "↑ / ↓ · Home / End".into(),
            tr!(
                "十六进制：移动到上一行、下一行、首行或末行",
                "Hex: move up, down, to the first or last row"
            ),
        ),
        (
            "Page Up / Page Down · Alt+↑ / Alt+↓".into(),
            tr!(
                "十六进制：翻页或跳到上一处／下一处差异",
                "Hex: change pages or jump between differences"
            ),
        ),
        (
            "↑ / ↓ · Home / End".into(),
            tr!(
                "目录、版本库：移动到上一行、下一行、首行或末行",
                "Folders and repositories: move up, down, to the first or last row"
            ),
        ),
        (
            "Page Up / Page Down · Enter".into(),
            tr!(
                "版本库：按页选行，按 Enter 比较选中文件",
                "Repository: move by a page, press Enter to compare the selected file"
            ),
        ),
        (
            "← / → · Enter".into(),
            tr!(
                "目录：选择侧列；展开、比较或加载下一页",
                "Folder: select a side; expand, compare, or load more"
            ),
        ),
        (
            "Space / Delete".into(),
            tr!(
                "目录：标记文件 / 预览删除所选侧",
                "Folder: mark a file / preview deletion on the selected side"
            ),
        ),
        (
            "Alt+← / Alt+→".into(),
            tr!(
                "双侧目录：预览向左 / 向右复制",
                "Two folders: preview copy left / right"
            ),
        ),
        ("Esc".into(), tr!("关闭当前面板", "Close current panel")),
    ];
    let macos_edit_keys = cfg!(target_os = "macos")
        .then(|| {
            [
                (
                    "Ctrl+A / Ctrl+E · Ctrl+V".into(),
                    tr!(
                        "移到逻辑行首 / 行尾 / 向下翻页",
                        "Move to logical line start / end / page down"
                    ),
                ),
                (
                    "Ctrl+K / Ctrl+O / Ctrl+T".into(),
                    tr!(
                        "删至行尾 / 在光标处分行 / 交换光标两侧字符",
                        "Delete to line end / Split at caret / Transpose characters"
                    ),
                ),
            ]
        })
        .into_iter()
        .flatten();
    div().min_h_0().child(
        div()
            .id("help-scroll")
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_semibold().child(trf!(
                "CodeComparison 原生版 {}",
                "CodeComparison Native {}",
                env!("CARGO_PKG_VERSION")
            )))
            .child(div().text_xs().text_color(p.muted).child(tr!(
                "使用 Rust 和 GPUI 构建的文件、目录比较工具，支持三方合并。",
                "A file and folder comparison tool with three-way merge, built with Rust and GPUI."
            )))
            .child(div().text_xs().text_color(p.muted).child(tr!(
                "采用 MIT 或 Apache-2.0 许可证。Meld 3.99 仅作为操作行为参考。",
                "Licensed under MIT OR Apache-2.0. Meld 3.99 was used as a behavioural reference."
            )))
            .child(
                div().flex().child(
                    action(
                        "copy-syntax-licenses",
                        tr!("复制语法组件许可证", "Copy syntax component licenses"),
                        true,
                    )
                    .ghost()
                    .on_click(|_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            crate::SYNTAX_NOTICES.to_owned(),
                        ));
                    }),
                ),
            )
            .child(
                div()
                    .pt_2()
                    .font_semibold()
                    .child(tr!("快捷键", "Keyboard shortcuts")),
            )
            .children(
                keys.into_iter()
                    .chain(macos_edit_keys)
                    .map(|(keys, description)| {
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_2()
                            .py_1()
                            .border_b_1()
                            .border_color(p.line)
                            .child(
                                div()
                                    .w(px(195.))
                                    .text_xs()
                                    .text_color(p.teal)
                                    .font_family("Consolas")
                                    .child(keys),
                            )
                            .child(div().min_w_0().child(description))
                    }),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        FilterListFormat, FilterValidationError, Overlay, Page, SettingsFile, SettingsState,
        TabView,
    };
    use crate::{
        Side,
        workbench::{OpenMode, OpenRequest, tests::Harness},
    };
    use gpui_kit::{EntityInputHandler, Focusable, TestAppContext};
    use std::fs;

    #[gpui_test_core::test]
    fn dialogs_restore_the_original_control_or_focus_the_new_tab(cx: &mut TestAppContext) {
        let h = Harness::new(cx);
        h.render(cx);
        let handle = h.update(cx, |_, window, _| window.window_handle());
        cx.simulate_keystrokes(handle, "tab");
        h.render(cx);
        let opener = h.update(cx, |view, window, cx| {
            let focus = window.focused(cx).expect("home control is focused");
            assert_ne!(focus, view.focus);
            assert!(view.focus.contains(&focus, window));
            focus
        });

        for help in [true, false] {
            if help {
                cx.simulate_keystrokes(handle, "f1");
            } else {
                h.update(cx, |view, window, cx| view.open_preferences(window, cx));
            }
            h.render(cx);
            cx.simulate_keystrokes(handle, "tab escape");
            h.render(cx);
            h.update(cx, |view, window, _| {
                assert!(!view.settings.has_overlay());
                assert!(
                    opener.is_focused(window),
                    "restore the opener (help={help})"
                );
            });
        }

        cx.simulate_keystrokes(handle, "f1");
        h.render(cx);
        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.txt", "right.txt"].map(|name| temp.path().join(name));
        fs::write(&paths[0], "left\n").unwrap();
        fs::write(&paths[1], "right\n").unwrap();
        let current = h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));
        h.update(cx, |view, _, _| assert!(view.settings.has_overlay()));
        cx.simulate_keystrokes(handle, "escape");
        h.render(cx);
        h.render(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.active, Some(current));
            assert!(!view.settings.has_overlay());
            assert!(!opener.is_focused(window));
            let workspace = view.tabs.last().unwrap().text().unwrap().read(cx);
            let editor = workspace.pane(workspace.active).editor.read(cx);
            assert!(editor.focus_handle(cx).is_focused(window));
        });
    }

    #[gpui_test_core::test]
    fn preferences_and_help_keep_keyboard_focus_in_the_dialog(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let [left, right] = ["左.txt", "右.txt"].map(|name| temp.path().join(name));
        fs::write(&left, "甲\r\n").unwrap();
        fs::write(&right, "乙\n").unwrap();
        let h = Harness::new(cx);
        let request = OpenRequest::new(vec![left.clone(), right.clone()], OpenMode::Text);
        h.open(cx, request.clone());
        let tab = h.open(cx, request);
        let (window_handle, workspace, focus) = h.update(cx, |view, window, cx| {
            let workspace = view.tabs.last().unwrap().text().unwrap().clone();
            let focus = workspace.update(cx, |view, cx| {
                view.activate_pane(Side::Left, cx);
                let editor = &view.pane(Side::Left).editor;
                editor.update(cx, |editor, cx| {
                    editor.set_selected_range("甲".len().."甲".len(), cx);
                    editor.insert("🧪", window, cx);
                    editor.focus_handle(cx)
                })
            });
            focus.focus(window, cx);
            (window.window_handle(), workspace, focus)
        });
        h.render(cx);

        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        for help in [false, true] {
            if help {
                cx.simulate_keystrokes(window_handle, "f1");
            } else {
                h.update(cx, |view, window, cx| view.open_preferences(window, cx));
            }
            h.render(cx);
            let assert_focus = |cx: &mut TestAppContext| {
                h.update(cx, |view, window, cx| {
                    let focus = match (&view.settings.overlay, help) {
                        (Some(Overlay::Help { focus, .. }), true) => focus,
                        (Some(Overlay::Preferences(panel)), false) => &panel.focus,
                        _ => panic!("expected the original dialog to stay open"),
                    };
                    assert!(
                        focus.contains_focused(window, cx),
                        "keyboard focus escaped the dialog (help={help})"
                    );
                    assert_eq!(view.active, Some(tab));
                    assert_eq!(view.tabs.len(), 2);
                    window.focused(cx).unwrap()
                })
            };
            let initial = assert_focus(cx);
            let mut reached_control = false;
            for key in ["shift-tab", "tab"]
                .into_iter()
                .chain(["tab"; 32])
                .chain(["shift-tab"; 3])
            {
                cx.simulate_keystrokes(window_handle, key);
                h.render(cx);
                reached_control |= assert_focus(cx) != initial;
            }
            assert!(reached_control, "dialog controls could not receive focus");
            cx.simulate_keystrokes(
                window_handle,
                &format!("{modifier}-s {modifier}-n ctrl-tab {modifier}-w alt-right"),
            );
            h.render(cx);
            assert_focus(cx);
            assert_eq!(fs::read(&left).unwrap(), "甲\r\n".as_bytes());
            assert_eq!(fs::read(&right).unwrap(), "乙\n".as_bytes());
            h.update(cx, |_, _, cx| {
                let view = workspace.read(cx);
                assert_eq!(
                    view.pane(Side::Left).editor.read(cx).text().to_string(),
                    "甲🧪\n"
                );
                assert_eq!(
                    view.pane(Side::Right).editor.read(cx).text().to_string(),
                    "乙\n"
                );
            });

            cx.simulate_keystrokes(window_handle, "escape");
            h.render(cx);
            h.render(cx);
            h.update(cx, |view, window, _| {
                assert!(!view.settings.has_overlay());
                assert!(focus.is_focused(window));
            });
        }
        cx.simulate_keystrokes(window_handle, &format!("{modifier}-s"));
        h.render(cx);
        assert_eq!(fs::read(&left).unwrap(), "甲🧪\r\n".as_bytes());
    }

    #[gpui_test_core::test]
    fn folder_preferences_apply_exclusions_on_enter_and_focus_loss(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("native-settings.json");
        let roots = ["left", "right"].map(|name| temp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
            for name in ["keep.txt", "trace.log", "cache.tmp"] {
                fs::write(root.join(name), name).unwrap();
            }
        }
        let settings = SettingsState::load(Some(SettingsFile::new(profile.clone())));
        let h = Harness::with_settings(cx, settings);
        let tab_id = h.open(cx, OpenRequest::new(roots.to_vec(), OpenMode::Folder));
        let folder = h.update(cx, |view, window, cx| {
            window.activate_window();
            view.open_preferences(window, cx);
            let Some(Overlay::Preferences(panel)) = &mut view.settings.overlay else {
                panic!("expected preferences");
            };
            panel.page = Page::Folder;
            cx.notify();
            let tab = view.tabs.iter().find(|tab| tab.id == tab_id).unwrap();
            let TabView::Folder(folder) = &tab.view else {
                panic!("expected a folder comparison");
            };
            folder.clone()
        });
        h.render(cx);
        let initial = h.update(cx, |view, _, cx| {
            let revision = folder.read(cx).revision();
            assert_eq!(view.folders.flat(revision, 0, false).unwrap().total, 3);
            revision
        });
        let focus_draft = |cx: &mut TestAppContext, pattern: &str| {
            let handle = h.update(cx, |view, window, cx| {
                let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                    panic!("expected preferences");
                };
                panel.excludes.update(cx, |input, cx| {
                    input.set_value(pattern, window, cx);
                    input.focus_handle(cx).focus(window, cx);
                });
                window.window_handle()
            });
            h.render(cx);
            handle
        };
        let blur = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                    panic!("expected preferences");
                };
                assert!(panel.excludes.read(cx).focus_handle(cx).is_focused(window));
                panel.focus.focus(window, cx);
            });
            h.render(cx);
        };
        let assert_applied = |cx: &mut TestAppContext, rule: &str, scans, rows| {
            h.update(cx, |view, _, cx| {
                let revision = folder.read(cx).revision();
                assert_eq!(revision.session_id, initial.session_id);
                assert_eq!(revision.scan_revision, initial.scan_revision + scans);
                assert_eq!(view.settings.data.folder.excludes, [rule]);
                assert_eq!(view.folders.flat(revision, 0, false).unwrap().total, rows);
            });
        };

        let handle = focus_draft(cx, "*.log");
        cx.simulate_keystrokes(handle, "enter");
        h.render(cx);
        assert_applied(cx, "*.log", 1, 2);
        blur(cx);
        assert_applied(cx, "*.log", 1, 2);

        focus_draft(cx, "*.{log,tmp}");
        blur(cx);
        assert_applied(cx, "*.{log,tmp}", 2, 1);

        // Done applies a pending draft even without another focus transition.
        h.update(cx, |view, window, cx| {
            let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                panic!("expected preferences");
            };
            panel
                .excludes
                .update(cx, |input, cx| input.set_value("*.tmp", window, cx));
            view.finish_preferences(window, cx);
            assert!(!view.settings.has_overlay());
        });
        h.render(cx);
        assert_applied(cx, "*.tmp", 3, 2);

        h.update(cx, |view, window, cx| {
            view.open_preferences(window, cx);
            let Some(Overlay::Preferences(panel)) = &mut view.settings.overlay else {
                panic!("expected preferences");
            };
            panel.page = Page::Folder;
        });
        h.render(cx);
        focus_draft(cx, "*.tmp");
        h.update(cx, |view, window, cx| {
            let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                panic!("expected preferences");
            };
            panel.excludes.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(Some(0..5), "*.log", Some(5..5), window, cx);
                assert!(input.marked_text_range(window, cx).is_some());
            });
            view.finish_preferences(window, cx);
            assert!(!view.settings.has_overlay());
            view.flush_settings(window);
        });
        h.render(cx);
        assert_applied(cx, "*.tmp", 3, 2);
        assert_eq!(
            SettingsFile::new(profile).read().unwrap().folder.excludes,
            ["*.tmp"]
        );
    }

    #[gpui_test_core::test]
    fn text_filter_drafts_apply_on_blur_and_done_without_losing_active_rules(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("native-settings.json");
        let paths = ["left.txt", "right.txt"].map(|name| temp.path().join(name));
        fs::write(&paths[0], "key=a\n# left\nkeep\n").unwrap();
        fs::write(&paths[1], "key=aa\n# right\nkeep\n").unwrap();
        let settings = SettingsState::load(Some(SettingsFile::new(profile.clone())));
        let h = Harness::with_settings(cx, settings);
        h.open(cx, OpenRequest::new(paths.to_vec(), OpenMode::Text));

        let open_preferences = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                window.activate_window();
                view.open_preferences(window, cx);
                let Some(Overlay::Preferences(panel)) = &mut view.settings.overlay else {
                    panic!("expected preferences");
                };
                panel.page = Page::Compare;
                cx.notify();
            });
            h.render(cx);
        };
        let focus_draft = |cx: &mut TestAppContext, draft: &str| {
            let handle = h.update(cx, |view, window, cx| {
                let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                    panic!("expected preferences");
                };
                panel.filters.update(cx, |input, cx| {
                    input.set_value(draft.to_owned(), window, cx);
                    input.focus_handle(cx).focus(window, cx);
                });
                window.window_handle()
            });
            h.render(cx);
            handle
        };
        let blur = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                    panic!("expected preferences");
                };
                assert!(panel.filters.read(cx).focus_handle(cx).is_focused(window));
                panel.focus.focus(window, cx);
            });
            h.render(cx);
        };
        let assert_rules = |cx: &mut TestAppContext, rules: &[&str]| {
            h.update(cx, |view, _, cx| {
                assert_eq!(view.settings.data.compare.filters, rules);
                let editor = view.tabs[0].text().unwrap().read(cx);
                assert_eq!(editor.compare_preferences().filters, rules);
            });
        };
        let assert_error = |cx: &mut TestAppContext, draft: &str| {
            h.update(cx, |view, _, cx| {
                let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                    panic!("an invalid filter must leave Preferences open");
                };
                assert!(matches!(
                    panel.error,
                    Some(FilterValidationError::InvalidRule { index: 2, .. })
                ));
                assert_eq!(panel.filters.read(cx).value().as_str(), draft);
            });
        };
        let done = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| view.finish_preferences(window, cx));
            h.render(cx);
        };

        let rules = [r"^key=a{1,2}$", r"^\s*#.*$"];
        open_preferences(cx);
        let handle = focus_draft(cx, rules[0]);
        cx.simulate_keystrokes(handle, "end enter");
        h.render(cx);
        h.update(cx, |view, _, cx| {
            let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                panic!("Enter must keep Preferences open");
            };
            assert_eq!(
                panel.filters.read(cx).value().as_str(),
                format!("{}\n", rules[0])
            );
        });
        assert_rules(cx, &[]);

        focus_draft(cx, &rules.join("\n"));
        blur(cx);
        assert_rules(cx, &rules);

        let invalid = "^valid$\n[";
        focus_draft(cx, invalid);
        blur(cx);
        assert_error(cx, invalid);
        assert_rules(cx, &rules);
        done(cx);
        assert_error(cx, invalid);
        assert_rules(cx, &rules);

        let next = [r"^key=.+$", r"^#.*$"];
        focus_draft(cx, &next.join("\n"));
        done(cx);
        assert_rules(cx, &next);
        h.update(cx, |view, _, _| assert!(!view.settings.has_overlay()));

        open_preferences(cx);
        let handle = focus_draft(cx, "^keep$");
        cx.simulate_keystrokes(handle, "escape");
        h.render(cx);
        assert_rules(cx, &next);
        h.update(cx, |view, window, _| {
            assert!(!view.settings.has_overlay());
            view.flush_settings(window);
        });
        assert_eq!(
            SettingsFile::new(profile).read().unwrap().compare.filters,
            next
        );
    }

    #[gpui_test_core::test]
    fn imported_text_filters_reach_open_tabs_and_survive_restart(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("native-settings.json");
        let paths = ["left.txt", "right1.txt", "right2.txt"].map(|name| temp.path().join(name));
        for path in &paths {
            fs::write(path, "stamp=42\nworking\n").unwrap();
        }
        let settings = || SettingsState::load(Some(SettingsFile::new(profile.clone())));
        let h = Harness::with_settings(cx, settings());
        for right in &paths[1..] {
            h.open(
                cx,
                OpenRequest::new(vec![paths[0].clone(), right.clone()], OpenMode::Text),
            );
        }
        let rules = [r"^stamp=[0-9]+$", r"^\s*#"];
        let submit = |cx: &mut TestAppContext, text: String| {
            h.update(cx, |view, window, cx| {
                let Some(Overlay::Preferences(panel)) = &mut view.settings.overlay else {
                    panic!("expected preferences");
                };
                panel.page = Page::Compare;
                panel
                    .filters
                    .update(cx, |input, cx| input.set_value(text, window, cx));
                view.apply_filter_draft(FilterListFormat::Commas, false, window, cx);
            });
            h.render(cx);
        };
        h.update(cx, |view, window, cx| view.open_preferences(window, cx));
        submit(cx, rules.join(", "));
        h.update(cx, |view, _, cx| {
            assert_eq!(view.settings.data.compare.filters, rules);
            assert_eq!(view.tabs.len(), 2);
            for tab in &view.tabs {
                assert_eq!(
                    tab.text().unwrap().read(cx).compare_preferences().filters,
                    rules
                );
            }
            let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                unreachable!()
            };
            assert_eq!(panel.filters.read(cx).value().to_string(), rules.join("\n"));
        });

        let invalid = "^valid$, [";
        submit(cx, invalid.into());
        h.update(cx, |view, window, cx| {
            let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                unreachable!()
            };
            assert!(matches!(
                panel.error,
                Some(FilterValidationError::InvalidRule { index: 2, .. })
            ));
            assert_eq!(panel.filters.read(cx).value().to_string(), invalid);
            assert_eq!(view.settings.data.compare.filters, rules);
            view.flush_settings(window);
        });
        assert_eq!(
            SettingsFile::new(profile.clone())
                .read()
                .unwrap()
                .compare
                .filters,
            rules
        );

        let restarted = Harness::with_settings(cx, settings());
        restarted.update(cx, |view, window, cx| {
            view.open_preferences(window, cx);
            let Some(Overlay::Preferences(panel)) = &view.settings.overlay else {
                unreachable!()
            };
            assert_eq!(panel.filters.read(cx).value().to_string(), rules.join("\n"));
        });
    }
}

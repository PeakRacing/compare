use std::sync::Arc;

use ccmp_config::native::TextPreferences;
use ccmp_service::{DocMeta, Eol, MergeOperation, MergeSide};
use gpui_kit::{
    assets::IconName,
    base::input::{
        AddCursorAbove, AddCursorBelow, Backspace, Copy, Cut, Delete, DeleteToNextWordEnd,
        DeleteToPreviousWordStart, Indent, MoveDown, MoveHome, MoveToNextWord, MoveToPreviousWord,
        MoveUp, Outdent, Paste, SelectToNextWordEnd, SelectToPreviousWordStart,
        SelectToStartOfLine,
    },
    base::{FocusTrapElement as _, POPUP_PRIORITY},
    component::{
        ActiveTheme, Disableable, Icon, Sizable, Size, StyledExt,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        input::{
            Editor, Enter, Escape as EditorEscape, IndentInline, OutdentInline, Redo,
            Replace as ReplaceSearch, Search, SelectAll, Undo,
        },
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};

use super::{
    Busy, ComparisonRevision, DECODERS, Notice, Replace, Side, Workspace,
    aligned_view::Rows,
    delta,
    file_commands::FileBinding,
    geometry,
    line_commands::{ClipboardCommand, LineCommand},
    line_motion::{LineMotion, LogicalLineMotion},
    merge_workspace::merge_label,
    page_motion::PageMotion,
    projected_input::ProjectedInput,
    search_workspace::SearchScope,
    selection_history::{RedoSelection, TabFocus, ToggleTabFocus, UndoSelection},
    structure::markdown_edit::{Key as MarkdownKey, MarkdownBackspace},
    workbench::preferences::PreferencesChanged,
};

#[derive(Clone, Copy)]
pub(super) enum DisplayCommand {
    Wrap,
    LineNumbers,
    ActiveLine,
    Whitespace,
    AlignChanges,
    SmallerFont,
    LargerFont,
}

impl DisplayCommand {
    fn label(self) -> &'static str {
        match self {
            Self::Wrap => tr!("自动折行", "Wrap long lines"),
            Self::LineNumbers => tr!("显示行号", "Show line numbers"),
            Self::ActiveLine => tr!("高亮当前行", "Highlight the current line"),
            Self::Whitespace => tr!("显示空白字符", "Show whitespace"),
            Self::AlignChanges => tr!("对齐差异行", "Align change rows"),
            Self::SmallerFont => tr!("减小字号", "Smaller font"),
            Self::LargerFont => tr!("增大字号", "Larger font"),
        }
    }

    fn checked(self, display: TextPreferences) -> bool {
        match self {
            Self::Wrap => display.wrap,
            Self::LineNumbers => display.line_numbers,
            Self::ActiveLine => display.active_line,
            Self::Whitespace => display.whitespace,
            Self::AlignChanges => display.align_changes,
            Self::SmallerFont | Self::LargerFont => false,
        }
    }

    fn enabled(self, display: TextPreferences) -> bool {
        match self {
            Self::SmallerFont => display.font_size > 10,
            Self::LargerFont => display.font_size < 28,
            _ => true,
        }
    }

    fn apply(self, display: &mut TextPreferences) {
        match self {
            Self::Wrap => display.wrap = !display.wrap,
            Self::LineNumbers => display.line_numbers = !display.line_numbers,
            Self::ActiveLine => display.active_line = !display.active_line,
            Self::Whitespace => display.whitespace = !display.whitespace,
            Self::AlignChanges => display.align_changes = !display.align_changes,
            Self::SmallerFont => display.font_size -= 1,
            Self::LargerFont => display.font_size += 1,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CompareCommand {
    IgnoreBlank,
    IgnoreLineEndings,
    Filters,
    AddSyncPoint,
    ClearSyncPoints,
    Patch,
}

impl CompareCommand {
    fn label(self) -> &'static str {
        match self {
            Self::IgnoreBlank => tr!("忽略空行", "Ignore blank lines"),
            Self::IgnoreLineEndings => tr!("忽略换行符类型", "Ignore line ending style"),
            Self::Filters => tr!("文本过滤…", "Text filters…"),
            Self::AddSyncPoint => tr!("添加同步点", "Add sync point"),
            Self::ClearSyncPoints => tr!("清除同步点", "Clear sync points"),
            Self::Patch => tr!("统一补丁…", "Unified patch…"),
        }
    }

    fn enabled(self, view: &Workspace) -> bool {
        if !view.visible || view.busy.is_some() || view.pane(view.active).doc.is_none() {
            return false;
        }
        match self {
            Self::IgnoreLineEndings => true,
            Self::IgnoreBlank | Self::Filters => view.merge.is_none(),
            Self::AddSyncPoint => view.diff.is_some(),
            Self::ClearSyncPoints => !view.rules.points.is_empty(),
            Self::Patch => view.revision().is_some(),
        }
    }

    fn checked(self, view: &Workspace) -> bool {
        match self {
            Self::IgnoreBlank => view.rules.ignore_blank,
            Self::IgnoreLineEndings => !view.strict_eol,
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum PaneCommand {
    Save,
    SaveAs,
    Reload,
    ToggleLock,
    CopyPath,
    Open,
    Reveal,
    Trash,
    Decode(usize),
    LineEnding(Eol),
}

pub(super) fn encoding_display_name(label: &str) -> &str {
    match label {
        "EUC-CN" => "GB2312",
        "GB2312" => "GBK",
        label => label,
    }
}

impl PaneCommand {
    fn label(self, recovering: bool, readonly: bool) -> &'static str {
        match self {
            Self::Save => tr!("保存此文件", "Save this file"),
            Self::SaveAs if recovering => tr!("恢复为 UTF-8 副本…", "Recover to UTF-8 copy…"),
            Self::SaveAs => tr!("另存为…", "Save as…"),
            Self::Reload => tr!("从磁盘重新载入", "Reload from disk"),
            Self::ToggleLock if readonly => tr!("解除只读", "Make editable"),
            Self::ToggleLock => tr!("设为只读", "Make read-only"),
            Self::CopyPath => tr!("复制文件路径", "Copy file path"),
            Self::Open => tr!("打开原文件", "Open original"),
            Self::Reveal => tr!("打开所在位置", "Show in folder"),
            Self::Trash => tr!("移入回收站…", "Move to Recycle Bin…"),
            Self::Decode(0) => tr!("自动识别编码", "Automatic encoding"),
            Self::Decode(index) => {
                encoding_display_name(DECODERS.get(index).copied().unwrap_or(""))
            }
            Self::LineEnding(Eol::Lf) => "LF",
            Self::LineEnding(Eol::CrLf) => "CRLF",
            Self::LineEnding(Eol::Cr) => "CR",
        }
    }

    fn needs_file_binding(self) -> bool {
        matches!(
            self,
            Self::Reload | Self::CopyPath | Self::Open | Self::Reveal | Self::Trash
                | Self::Decode(_) | Self::LineEnding(_)
        )
    }
}

#[derive(Clone, Copy)]
enum PaneMenu {
    File {
        save_visible: bool,
        save_as_visible: bool,
        full: bool,
    },
    Encoding,
    Endings,
}

gpui_kit::actions!(
    ccmp_native,
    [
        Recompare,
        NextOccurrenceOrChange,
        SelectAllOccurrences,
        CloseTools,
        OpenEditorMenu
    ]
);

#[derive(Clone, Copy, PartialEq, Eq, Action)]
#[action(namespace = ccmp_native, no_json)]
pub(super) enum ComparisonShortcut {
    Save,
    PreviousChange,
    NextChange,
    FindAll,
    PreviousMatch,
    NextMatch,
    AutoMerge,
    GotoLine,
    SwapPanes,
    CopyFileLeft,
    CopyFileRight,
    TrashFile,
}

pub(super) fn bind_keys(cx: &mut App) {
    use ComparisonShortcut::*;
    super::structure::newline::install(cx);
    super::text_commands::bind_change_list_keys(cx);
    super::line_commands::bind_keys(cx);
    super::selection_history::bind_keys(cx);
    super::page_motion::bind_keys(cx);
    let [save, find, replace, all, previous, next, auto] = if cfg!(target_os = "macos") {
        [
            "cmd-s",
            "cmd-f",
            "cmd-alt-f",
            "cmd-shift-f",
            "cmd-e",
            "cmd-d",
            "cmd-shift-m",
        ]
    } else {
        [
            "ctrl-s",
            "ctrl-f",
            "ctrl-h",
            "ctrl-shift-f",
            "ctrl-e",
            "ctrl-d",
            "ctrl-shift-m",
        ]
    };
    let [select_all, find_next, find_previous, goto] = if cfg!(target_os = "macos") {
        ["cmd-shift-l", "cmd-g", "cmd-shift-g", "cmd-alt-g"]
    } else {
        ["ctrl-shift-l", "ctrl-g", "ctrl-shift-g", "ctrl-alt-g"]
    };
    const VIEW: Option<&str> = Some("NativeComparison");
    const TEXT: Option<&str> = Some("NativeComparison || WorkbenchText");
    cx.bind_keys([
        KeyBinding::new(save, Save, TEXT),
        KeyBinding::new("f5", Recompare, VIEW),
        KeyBinding::new(find, Search, TEXT),
        KeyBinding::new(replace, ReplaceSearch, VIEW),
        KeyBinding::new(all, FindAll, TEXT),
        KeyBinding::new("f3", NextMatch, TEXT),
        KeyBinding::new("shift-f3", PreviousMatch, TEXT),
        KeyBinding::new(find_next, NextMatch, VIEW),
        KeyBinding::new(find_previous, PreviousMatch, VIEW),
        KeyBinding::new("escape", CloseTools, VIEW),
        KeyBinding::new("shift-f10", OpenEditorMenu, VIEW),
        KeyBinding::new("alt-up", PreviousChange, TEXT),
        KeyBinding::new(previous, PreviousChange, TEXT),
        KeyBinding::new("alt-down", NextChange, TEXT),
        KeyBinding::new(next, NextChange, Some("WorkbenchText")),
        KeyBinding::new(next, NextOccurrenceOrChange, VIEW),
        KeyBinding::new(select_all, SelectAllOccurrences, VIEW),
        KeyBinding::new(auto, AutoMerge, TEXT),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-i"
            } else {
                "ctrl-i"
            },
            GotoLine,
            TEXT,
        ),
        KeyBinding::new(goto, GotoLine, VIEW),
        KeyBinding::new("alt-\\", SwapPanes, TEXT),
        KeyBinding::new("alt-left", CopyFileLeft, TEXT),
        KeyBinding::new("alt-right", CopyFileRight, TEXT),
        KeyBinding::new("alt-delete", TrashFile, TEXT),
    ]);
    // Scope the syntax bindings to the editor. Outside it the comparison
    // bindings above remain available.
    super::structure::bind_keys(cx);
    super::structure::markdown_edit::bind_keys(cx);
    if cfg!(target_os = "macos") {
        bind_macos_editor_keys(cx);
    }
    if cfg!(target_os = "linux") {
        bind_linux_editor_keys(cx);
    }
}

pub(super) fn bind_macos_editor_keys(cx: &mut App) {
    use gpui_kit::base::input::{
        MoveLeft, MoveRight, MoveToEnd, MoveToStart, SelectToEnd, SelectToStart,
    };
    const CONTEXT: &str = "NativeComparison > (Input && mode == editor)";
    let editor = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("ctrl-b", MoveLeft, editor),
        KeyBinding::new("ctrl-f", MoveRight, editor),
        KeyBinding::new("ctrl-p", MoveUp, editor),
        KeyBinding::new("ctrl-n", MoveDown, editor),
        KeyBinding::new("ctrl-a", LogicalLineMotion::Start, editor),
        KeyBinding::new("ctrl-e", LogicalLineMotion::End, editor),
        KeyBinding::new("ctrl-shift-e", LogicalLineMotion::ExtendEnd, editor),
        KeyBinding::new("ctrl-d", Delete, editor),
        KeyBinding::new("ctrl-h", Backspace, editor),
        KeyBinding::new("ctrl-alt-h", DeleteToPreviousWordStart, editor),
        KeyBinding::new("ctrl-v", PageMotion::Down, editor),
        KeyBinding::new("cmd-home", MoveToStart, editor),
        KeyBinding::new("cmd-shift-home", SelectToStart, editor),
        KeyBinding::new("cmd-end", MoveToEnd, editor),
        KeyBinding::new("cmd-shift-end", SelectToEnd, editor),
    ]);

    // Copy the existing Shift+arrow bindings through the public keymap. This
    // preserves the native editor's selection, wrap and multiple-caret behavior.
    let editor_context = std::rc::Rc::new(KeyBindingContextPredicate::parse(CONTEXT).unwrap());
    let input_context = KeyBindingContextPredicate::parse("Input").unwrap();
    let keymap = cx.key_bindings();
    let arrows: Vec<_> = [
        ("ctrl-shift-b", "shift-left"),
        ("ctrl-shift-f", "shift-right"),
        ("ctrl-shift-p", "shift-up"),
        ("ctrl-shift-n", "shift-down"),
    ]
    .into_iter()
    .filter_map(|(alias, arrow)| {
        let arrow = Keystroke::parse(arrow).ok()?;
        let keymap = keymap.borrow();
        let binding = keymap.bindings().find(|binding| {
            binding.match_keystrokes(std::slice::from_ref(&arrow)) == Some(false)
                && binding.predicate().as_deref() == Some(&input_context)
        })?;
        KeyBinding::load(
            alias,
            binding.action().boxed_clone(),
            Some(editor_context.clone()),
            false,
            binding.action_input(),
            cx,
        )
        .ok()
    })
    .collect();
    cx.bind_keys(arrows);
}

pub(super) fn bind_linux_editor_keys(cx: &mut App) {
    let editor = Some("NativeComparison > (Input && mode == editor)");
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-z", Redo, editor),
        KeyBinding::new("ctrl-alt-up", AddCursorAbove, editor),
        KeyBinding::new("ctrl-alt-down", AddCursorBelow, editor),
    ]);
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub bg: Rgba,
    pub paper: Rgba,
    pub inset: Rgba,
    pub line: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub teal: Rgba,
    pub accent_bg: Rgba,
    pub accent_border: Rgba,
    on_accent: Rgba,
    pub added: Rgba,
    pub removed: Rgba,
    added_ink: Rgba,
    removed_ink: Rgba,
    pub changed: Rgba,
    pub conflict: Rgba,
}

impl Palette {
    pub(super) fn inline_fill(self, side: Side) -> Hsla {
        match side {
            Side::Left => Hsla::from(self.removed).opacity(0.50),
            _ => Hsla::from(self.added).opacity(0.55),
        }
    }

    pub(super) fn inline_ink(self, side: Side) -> Hsla {
        match side {
            Side::Left => self.removed_ink.into(),
            _ => self.added_ink.into(),
        }
    }

    pub(crate) fn current(cx: &App) -> Self {
        Self::new(cx.theme().mode.is_dark())
    }

    pub(crate) fn new(dark: bool) -> Self {
        let c = |light, dark_value| rgb(if dark { dark_value } else { light });
        Self {
            bg: c(0xf4f4ed, 0x151b1d),
            paper: c(0xfffef8, 0x202a2c),
            inset: c(0xeaece5, 0x192123),
            line: c(0xcbd4cc, 0x364447),
            text: c(0x25342f, 0xdde7e6),
            muted: c(0x52645c, 0xa1b4b2),
            teal: c(0x12685c, 0x65c7b6),
            accent_bg: c(0xdceee7, 0x243e3a),
            accent_border: c(0x438678, 0x548a80),
            on_accent: c(0xfffef8, 0x122522),
            added_ink: c(0x003918, 0xd0ffdc),
            removed_ink: c(0x570019, 0xffdae1),
            added: c(0x227749, 0x6ece8f),
            removed: c(0xa34350, 0xff929f),
            changed: c(0x8e5f15, 0xe9bb62),
            conflict: c(0x984574, 0xef9ed3),
        }
    }

    pub(crate) fn primary(self, cx: &App) -> ButtonCustomVariant {
        ButtonCustomVariant::new(cx)
            .color(self.teal.into())
            .foreground(self.on_accent.into())
            .hover(self.teal.blend(self.on_accent.opacity(0.12)).into())
            .active(self.teal.blend(self.on_accent.opacity(0.20)).into())
    }

    pub(crate) fn selected(self, cx: &App) -> ButtonCustomVariant {
        ButtonCustomVariant::new(cx)
            .color(self.accent_bg.into())
            .foreground(self.teal.into())
            .hover(self.accent_bg.blend(self.teal.opacity(0.08)).into())
            .active(self.accent_bg.blend(self.teal.opacity(0.16)).into())
    }

    pub(super) fn change(self, kind: &str) -> Hsla {
        match kind {
            "insert" => self.added,
            "delete" => self.removed,
            "conflict" => self.conflict,
            _ => self.changed,
        }
        .into()
    }
}

const GUTTER: f32 = 56.;
const MERGE_GUTTER: f32 = 34.;

pub(super) fn arrow_left(edge: Option<Side>, from: Side) -> Pixels {
    px(if edge.is_some() {
        (MERGE_GUTTER - geometry::ARROW_SIZE) / 2.
    } else if from == Side::Left {
        3.
    } else {
        GUTTER - geometry::ARROW_SIZE - 3.
    })
}

fn gutter_frame_current(
    layout: geometry::GutterLayout,
    projected: Option<&super::aligned_view::GutterProjection>,
    editors: [&gpui_kit::component::input::EditorState; 2],
    window: &Window,
) -> bool {
    match layout {
        geometry::GutterLayout::Native { .. } => layout.is_current(editors, window),
        geometry::GutterLayout::Projected(viewports) => {
            projected.is_some_and(|projection| projection.is_current(viewports, editors, window))
        }
    }
}

pub(crate) fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Button {
    Button::new(id)
        .label(label)
        .with_size(Size::Small)
        .disabled(!enabled)
}

pub(super) fn toolbar_icon(
    id: &'static str,
    label: &'static str,
    icon: IconName,
    enabled: bool,
) -> Button {
    Button::new(id)
        .with_size(Size::Small)
        .icon(icon)
        .accessibility_label(label)
        .tooltip(label)
        .disabled(!enabled)
        .ghost()
}

#[cfg(test)]
pub(super) fn measure_control(control: impl IntoElement, bounds: super::OverviewBounds) -> Div {
    div().relative().child(control).child(
        canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {})
            .absolute()
            .inset_0(),
    )
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct LayoutProbe {
    pub toolbar: super::OverviewBounds,
    pub toolbar_end: super::OverviewBounds,
    pub change_actions: super::OverviewBounds,
    pub copy_change: [super::OverviewBounds; 2],
    pub text_tool: super::OverviewBounds,
    pub goto_tool: super::OverviewBounds,
    pub pane_search: [super::OverviewBounds; 3],
    pub navigation_toggle: super::OverviewBounds,
    pub navigation: super::OverviewBounds,
    pub first_change: super::OverviewBounds,
    pub merge_log_close: super::OverviewBounds,
    pub swap: super::OverviewBounds,
    pub pane_header: [super::OverviewBounds; 3],
    pub pane_save: [super::OverviewBounds; 3],
    pub pane_save_as: [super::OverviewBounds; 3],
    pub pane_reload: [super::OverviewBounds; 3],
    pub recovery_copy: [super::OverviewBounds; 3],
    pub recovery_reload: [super::OverviewBounds; 3],
    pub discard_confirm: super::OverviewBounds,
    pub dismiss_notice: super::OverviewBounds,
    pub filter_apply_commas: super::OverviewBounds,
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Resizing and changing the theme can alter layout without an edit
        // notification. Sample the real coordinates after the next paint.
        self.queue_frame(window, cx);
        self.prepare_navigation(cx);
        let aligned = self.seed_projected_scroll(cx);
        if aligned.is_some() && self.mapped_selection.is_some() {
            self.finish_mapped_selection(window, cx);
        }
        self.discard_unfocused_editor_menu(window, cx);
        let dark = cx.theme().mode.is_dark();
        let palette = Palette::new(dark);
        let merging = self.merge.is_some();
        let show_legend = window.viewport_size().width >= px(820.);
        let status = match self.busy {
            Some(Busy::Picker) => tr!("选择文件…", "Choose file…").into(),
            Some(Busy::Reading) => tr!("正在读取文件…", "Reading file…").into(),
            Some(Busy::ChangingFormat) => {
                tr!("正在读取磁盘字节…", "Reading bytes from disk…").into()
            }
            Some(Busy::Saving) => tr!("正在安全保存…", "Saving…").into(),
            Some(Busy::Merging) => tr!("正在生成合并结果…", "Merging…").into(),
            Some(Busy::Replacing) => tr!("正在计算替换…", "Preparing replacement…").into(),
            Some(Busy::EditingLines) => tr!("正在处理行…", "Preparing line edit…").into(),
            Some(Busy::Deleting) => tr!("正在移入回收站…", "Moving to Recycle Bin…").into(),
            None if self.calculating => {
                tr!("正在比较当前版本…", "Comparing current versions…").into()
            }
            None if self.structure.computing() => tr!("正在分析语法…", "Analyzing syntax…").into(),
            None if merging => {
                let count = self.change_count();
                let merge = self.merge.as_ref().unwrap();
                if merge.diff.is_none() {
                    tr!("等待比较…", "Waiting for comparison…").into()
                } else if count == 0 {
                    tr!("没有差异", "No differences").into()
                } else {
                    let position = self
                        .selected
                        .map_or_else(|| count.to_string(), |i| format!("{} / {count}", i + 1));
                    trf!(
                        "{position} 段 · {} 处冲突",
                        "Changes {position} · Conflicts {}",
                        merge.conflict_indices.len()
                    )
                }
            }
            None => match &self.diff {
                Some((_, diff)) if diff.chunks.is_empty() => {
                    tr!("没有差异", "No differences").into()
                }
                Some((_, diff)) => {
                    let count = diff.chunks.len();
                    let position = self
                        .selected
                        .map_or_else(|| count.to_string(), |i| format!("{} / {count}", i + 1));
                    trf!(
                        "{position} 段  ·  +{} / −{} 行",
                        "Changes {position} · +{} / −{} lines",
                        diff.added,
                        diff.removed
                    )
                }
                None => tr!("选择左右两个文本文件", "Choose two text files").into(),
            },
        };

        let pointer_owner = cx.weak_entity();
        let drag_owner = pointer_owner.clone();
        div()
            .id("native-comparison")
            .key_context("NativeComparison")
            .when(aligned.is_none(), |root| {
                root.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            crate::mapped_pointer::register(pointer_owner.clone(), window);
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                if this.file_confirmation().is_some() {
                    return;
                }
                this.cancel_text_drag(cx);
                this.finish_mapped_selection(window, cx);
                this.activate_pane(this.command_side(window, cx), cx);
                this.reset_occurrences(None);
            }))
            .map(|root| {
                #[cfg(windows)]
                let root = {
                    use gpui_kit::base::{
                        actions::{SelectLeft, SelectRight},
                        input::{MoveLeft, MoveRight},
                    };
                    root.capture_action(cx.listener(|this, _: &MoveLeft, window, cx| {
                        if this.visual_arrow(false, false, window, cx).is_some() {
                            cx.stop_propagation();
                        } else {
                            cx.propagate();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &MoveRight, window, cx| {
                        if this.visual_arrow(true, false, window, cx).is_some() {
                            cx.stop_propagation();
                        } else {
                            cx.propagate();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &SelectLeft, window, cx| {
                        if this.visual_arrow(false, true, window, cx).is_some() {
                            cx.stop_propagation();
                        } else {
                            cx.propagate();
                        }
                    }))
                    .capture_action(cx.listener(
                        |this, _: &SelectRight, window, cx| {
                            if this.visual_arrow(true, true, window, cx).is_some() {
                                cx.stop_propagation();
                            } else {
                                cx.propagate();
                            }
                        },
                    ))
                };
                root
            })
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                // GPUI already resolves Ctrl/Cmd+Enter as a secondary Enter.
                // The position field handles Enter directly, before editor commands.
                let handled = if this.submit_focused_goto(window, cx) {
                    true
                } else if enter.secondary && !enter.shift {
                    this.line_command(super::line_commands::LineCommand::BlankBelow, window, cx)
                } else {
                    (!enter.shift
                        && !enter.secondary
                        && this.markdown_edit(MarkdownKey::Enter, window, cx))
                        || this.prepare_newline(window, cx)
                };
                if handled {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &MarkdownBackspace, window, cx| {
                if !this.markdown_edit(MarkdownKey::Backspace, window, cx) {
                    cx.propagate();
                }
            }))
            .capture_action(cx.listener(|this, _: &Backspace, window, cx| {
                if this.delete_character(false, window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(cx.listener(|this, _: &Delete, window, cx| {
                if this.delete_character(true, window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(
                cx.listener(|this, _: &DeleteToPreviousWordStart, window, cx| {
                    if this.line_command(LineCommand::DeleteGroupBefore, window, cx) {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .capture_action(cx.listener(|this, _: &DeleteToNextWordEnd, window, cx| {
                if this.line_command(LineCommand::DeleteGroupAfter, window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveToPreviousWord, window, cx| {
                this.capture_group_motion(false, false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveHome, window, cx| {
                this.capture_line_motion(LineMotion::Home, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &SelectToStartOfLine, window, cx| {
                this.capture_line_motion(LineMotion::ExtendHome, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.capture_line_motion(LineMotion::Up, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.capture_line_motion(LineMotion::Down, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveToNextWord, window, cx| {
                this.capture_group_motion(true, false, window, cx);
            }))
            .capture_action(
                cx.listener(|this, _: &SelectToPreviousWordStart, window, cx| {
                    this.capture_group_motion(false, true, window, cx);
                }),
            )
            .capture_action(cx.listener(|this, _: &SelectToNextWordEnd, window, cx| {
                this.capture_group_motion(true, true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &AddCursorAbove, window, cx| {
                if this
                    .add_projected_vertical_cursor(false, window, cx)
                    .is_some()
                {
                    cx.stop_propagation();
                    return;
                }
                this.mark_extra_cursors(true, window, cx);
                cx.propagate();
            }))
            .capture_action(cx.listener(|this, _: &AddCursorBelow, window, cx| {
                if this
                    .add_projected_vertical_cursor(true, window, cx)
                    .is_some()
                {
                    cx.stop_propagation();
                    return;
                }
                this.mark_extra_cursors(true, window, cx);
                cx.propagate();
            }))
            .capture_action(cx.listener(|this, _: &EditorEscape, window, cx| {
                if this.escape_editor(window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(cx.listener(|this, _: &Copy, window, cx| {
                this.capture_clipboard(ClipboardCommand::Copy, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Cut, window, cx| {
                this.capture_clipboard(ClipboardCommand::Cut, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                this.capture_clipboard(ClipboardCommand::Paste, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &SelectAll, window, cx| {
                this.mark_extra_cursors(false, window, cx);
                cx.propagate();
            }))
            .capture_action(cx.listener(|this, _: &Undo, window, cx| {
                this.capture_text_history(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Redo, window, cx| {
                this.capture_text_history(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.move_tab_focus(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Indent, window, cx| {
                if this.line_command(LineCommand::IndentMore, window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(cx.listener(|this, _: &Outdent, window, cx| {
                if this.line_command(LineCommand::IndentLess, window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.move_tab_focus(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &UndoSelection, window, cx| {
                this.selection_undo_redo(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &RedoSelection, window, cx| {
                this.selection_undo_redo(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTabFocus, window, cx| {
                this.toggle_tab_focus(window, cx);
            }))
            .on_action(
                cx.listener(|this, command: &super::structure::Command, window, cx| {
                    this.structure_command(*command, window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, command: &super::line_commands::LineCommand, window, cx| {
                    if !this.line_command(*command, window, cx) {
                        cx.propagate();
                    }
                },
            ))
            .on_action(
                cx.listener(|this, shortcut: &ComparisonShortcut, window, cx| {
                    this.run_comparison_shortcut(*shortcut, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &NextOccurrenceOrChange, window, cx| {
                this.next_occurrence_or_change(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAllOccurrences, window, cx| {
                this.select_all_occurrences(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Search, window, cx| {
                if this.file_confirmation().is_none() {
                    this.find(false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReplaceSearch, window, cx| {
                if this.file_confirmation().is_none() {
                    this.find(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTools, window, cx| {
                if !this.cancel_text_drag(cx) && !this.close_text_tools(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenEditorMenu, window, cx| {
                if !this.open_editor_menu_at_caret(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Recompare, window, cx| {
                this.recompare(window, cx);
            }))
            .on_action(cx.listener(|this, command: &PageMotion, window, cx| {
                this.page_motion(*command, window, cx);
            }))
            .on_action(cx.listener(|this, motion: &LogicalLineMotion, window, cx| {
                this.logical_line_motion(*motion, window, cx);
            }))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family("Segoe UI")
            .bg(palette.bg)
            .text_color(palette.text)
            .text_sm()
            .child(self.workspace_toolbar(palette, window, cx))
            .children(merging.then(|| self.merge_toolbar(palette, cx)))
            .children(self.render_filters(palette, cx))
            .children(self.render_floating_text_tools(palette, window, cx))
            .children(
                self.notice
                    .clone()
                    .filter(|_| self.file_confirmation().is_none())
                    .map(|notice| self.render_notice(notice, palette, cx)),
            )
            .children(self.render_save_report(palette, cx))
            .child(self.comparison_area(merging, aligned.as_ref(), palette, window, cx))
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        crate::line_commands::register_text_drag(drag_owner.clone(), window, cx);
                    },
                )
                .absolute()
                .size_0(),
            )
            .children(self.render_merge_log(palette, cx))
            .child(
                div()
                    .h(px(29.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .bg(palette.inset)
                    .border_t_1()
                    .border_color(palette.line)
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .children(self.sides().iter().filter_map(|&side| {
                                let pane = self.pane(side);
                                let doc = pane.doc.as_ref()?;
                                let (line, column) = pane.caret;
                                Some(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(if side == self.active {
                                            palette.teal
                                        } else {
                                            palette.muted
                                        })
                                        .child(format!(
                                            "{} · L{line}:{column} · {} · {}",
                                            self.side_label(side),
                                            encoding_display_name(&doc.encoding),
                                            if doc.mixed_eol {
                                                tr!("混合换行", "Mixed EOL").into()
                                            } else {
                                                doc.eol.to_ascii_uppercase()
                                            }
                                        )),
                                )
                            })),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_semibold()
                            .text_color(if self.calculating || self.busy.is_some() {
                                palette.teal
                            } else {
                                palette.text
                            })
                            .child(status),
                    )
                    .children(
                        matches!(self.pane(self.active).tab_focus, TabFocus::Navigate).then(|| {
                            div()
                                .flex_shrink_0()
                                .text_color(palette.teal)
                                .child(tr!("Tab 切换焦点", "Tab moves focus"))
                        }),
                    )
                    .children(show_legend.then(|| {
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(palette.removed)
                                    .child(tr!("− 缺失", "− Removed")),
                            )
                            .child(
                                div()
                                    .text_color(palette.changed)
                                    .child(tr!("≠ 修改", "≠ Changed")),
                            )
                            .child(
                                div()
                                    .text_color(palette.added)
                                    .child(tr!("+ 新增", "+ Added")),
                            )
                            .children(merging.then(|| {
                                div()
                                    .text_color(palette.conflict)
                                    .child(tr!("! 冲突", "! Conflict"))
                            }))
                    })),
            )
            .children(self.render_patch(palette, cx))
            .child(self.scroll_feedback())
            .children(self.render_editor_menu())
            .children(self.render_file_confirmation(palette, cx))
    }
}

impl Workspace {
    fn render_floating_text_tools(
        &self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let goto = self.render_goto(p, cx);
        let find = self.render_search(SearchScope::All, p, cx);
        if goto.is_none() && find.is_none() {
            return None;
        }
        let available = window.viewport_size().width;
        let margin = px(12.).min(available / 20.);
        let usable = available - margin * 2.;
        let (goto_width, find_width) = (px(338.), px(456.));
        let gap = px(8.);
        let stacked = usable < goto_width + find_width + gap;
        let card = |id: &'static str, label: &'static str, width: Pixels, content: Div| {
            div()
                .id(id)
                .role(Role::Dialog)
                .aria_label(label)
                .occlude()
                .tab_group()
                .w(width.min(usable))
                .flex_shrink_0()
                .bg(p.paper)
                .rounded_lg()
                .border_1()
                .border_color(p.line)
                .shadow_md()
                .px_3()
                .py_2()
                .child(content)
        };
        let goto = goto.map(|content| {
            let popup = card(
                "floating-goto",
                tr!("转到行", "Go to line"),
                goto_width,
                content,
            );
            #[cfg(test)]
            let popup = measure_control(popup, self.test_layout.goto_tool.clone());
            popup
        });
        let find = find.map(|content| {
            let popup = card(
                "floating-find-all",
                tr!("在所有栏查找", "Find in all panes"),
                find_width,
                content,
            );
            #[cfg(test)]
            let popup = measure_control(popup, self.test_layout.text_tool.clone());
            popup
        });
        // Keep the floating cards out of the editor's viewport measurements.
        Some(
            div().relative().w_full().h(px(0.)).flex_shrink_0().child(
                deferred(
                    div()
                        .absolute()
                        .right(margin)
                        .top(px(6.))
                        .flex()
                        .items_start()
                        .gap(gap)
                        .when(stacked, |group| group.flex_col().items_end())
                        .children(goto)
                        .children(find),
                )
                .with_priority(POPUP_PRIORITY - 1),
            ),
        )
    }

    fn workspace_toolbar(
        &self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let toolbar_side = self.command_side(window, cx);
        let pane = self.pane(toolbar_side);
        let save_as = pane.doc.as_ref().map(|d| d.doc_id);
        let editing = pane.doc.is_some();
        let ready = self.busy.is_none();
        let writable = editing && ready && !pane.readonly();
        let width = window.viewport_size().width;
        let narrow = width < px(760.);
        let label_search = width >= px(1120.);
        let merging = self.merge.is_some();
        let count = self.change_count();
        let changes = count != 0;
        let find_all = self.find_all_open();
        let find_here = self.search_open(SearchScope::Pane(toolbar_side));
        let group = || div().flex().items_center().flex_shrink_0().gap_1();
        let separated = || {
            group().when(!narrow, |group| {
                group.pl_2().border_l_1().border_color(p.line)
            })
        };

        let navigation_open = self.navigation_open();
        let toggle = toolbar_icon(
            "nav-toggle",
            tr!("差异列表", "Differences"),
            IconName::FileDiff,
            editing || navigation_open,
        )
        .when(!narrow, |b| b.label(tr!("差异列表", "Differences")))
        .toggled(navigation_open)
        .when(navigation_open, |b| b.custom(p.selected(cx)))
        .on_click(cx.listener(|this, _, window, cx| this.toggle_navigation(window, cx)));
        #[cfg(test)]
        let toggle = measure_control(toggle, self.test_layout.navigation_toggle.clone());

        let more = self.more_menu(editing && ready, cx);
        #[cfg(test)]
        let more = measure_control(more, self.test_layout.toolbar_end.clone());

        let toolbar = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_3()
            .py_1()
            .bg(p.inset)
            .border_b_1()
            .border_color(p.line)
            .child(
                group()
                    .child(
                        toolbar_icon(
                            "save-all",
                            tr!("全部保存", "Save all"),
                            IconName::Save,
                            ready && self.has_unsaved(cx),
                        )
                        .when(!narrow, |b| b.label(tr!("全部保存", "Save all")))
                        .custom(p.primary(cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_all(window, cx);
                        })),
                    )
                    .child(
                        toolbar_icon(
                            "save-as",
                            if pane.desynced {
                                tr!("恢复为 UTF-8 副本…", "Recover to UTF-8 copy…")
                            } else {
                                tr!("另存为…", "Save as…")
                            },
                            IconName::FileOutput,
                            ready && editing,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if let Some(id) = save_as
                                    && this.command_side(window, cx) == toolbar_side
                                {
                                    this.run_pane_command(
                                        toolbar_side,
                                        id,
                                        PaneCommand::SaveAs,
                                        window,
                                        cx,
                                    );
                                }
                            },
                        )),
                    )
                    .child(
                        toolbar_icon("undo", tr!("撤销", "Undo"), IconName::Undo2, writable)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_action(&Undo, window, cx)
                            })),
                    )
                    .child(
                        toolbar_icon("redo", tr!("重做", "Redo"), IconName::Redo2, writable)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_action(&Redo, window, cx)
                            })),
                    ),
            )
            .child(
                separated()
                    .child(
                        toolbar_icon(
                            "find",
                            tr!("在当前栏查找", "Find in current pane"),
                            IconName::Search,
                            editing,
                        )
                        .when(label_search, |b| b.label(tr!("查找", "Find")))
                        .toggled(find_here)
                        .when(find_here, |b| b.custom(p.selected(cx)))
                        .on_click(cx.listener(|this, _, window, cx| this.find(false, window, cx))),
                    )
                    .child(
                        toolbar_icon(
                            "find-all",
                            tr!("在所有栏查找", "Find in all panes"),
                            IconName::SearchCode,
                            editing,
                        )
                        .when(label_search, |b| b.label(tr!("全栏查找", "Find all")))
                        .toggled(find_all)
                        .when(find_all, |b| b.custom(p.selected(cx)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_search(SearchScope::All, false, window, cx)
                        })),
                    ),
            )
            .child(
                separated()
                    .child(toggle)
                    .child(
                        toolbar_icon(
                            "prev",
                            tr!("上一处差异", "Previous difference"),
                            IconName::ChevronUp,
                            changes,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.navigate(false, window, cx)),
                        ),
                    )
                    .child(
                        toolbar_icon(
                            "next",
                            tr!("下一处差异", "Next difference"),
                            IconName::ChevronDown,
                            changes,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.navigate(true, window, cx)),
                        ),
                    )
                    .children((width >= px(820.)).then(|| {
                        div()
                            .min_w(px(46.))
                            .px_1()
                            .text_xs()
                            .text_color(p.muted)
                            .text_center()
                            .child(if self.calculating {
                                "…".into()
                            } else {
                                format!("{} / {count}", self.selected.map_or(0, |i| i + 1))
                            })
                    }))
                    .child(
                        toolbar_icon(
                            "scroll",
                            tr!("同步滚动", "Sync scrolling"),
                            IconName::Columns2,
                            true,
                        )
                        .toggled(self.sync_scroll())
                        .when(self.sync_scroll(), |b| b.custom(p.selected(cx)))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_scroll_sync(cx))),
                    ),
            )
            .child(
                separated()
                    .child(self.copy_button(
                        Side::Left,
                        if merging {
                            tr!("采用本地", "Use local")
                        } else {
                            tr!("将差异段复制到右侧", "Copy change to right")
                        },
                        "copy-right",
                        IconName::ArrowRight,
                        cx,
                    ))
                    .child(self.copy_button(
                        Side::Right,
                        if merging {
                            tr!("采用远端", "Use remote")
                        } else {
                            tr!("将差异段复制到左侧", "Copy change to left")
                        },
                        "copy-left",
                        IconName::ArrowLeft,
                        cx,
                    ))
                    .when(!merging, |group| {
                        group
                            .child(self.delete_change_button(cx))
                            .child(self.change_actions_menu(changes, cx))
                    })
                    .child(
                        toolbar_icon(
                            "recompare",
                            tr!("重新比较当前编辑内容 (F5)", "Compare current edits (F5)"),
                            IconName::RefreshCw,
                            self.can_recompare(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.recompare(window, cx))),
                    ),
            )
            .child(
                group()
                    .ml_auto()
                    .child(self.compare_options_menu(cx))
                    .child(self.display_menu(cx))
                    .child(more),
            );
        #[cfg(test)]
        let toolbar = measure_control(toolbar, self.test_layout.toolbar.clone());
        toolbar
    }

    fn auxiliary_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.search_input_focused(window, cx) || self.commands.input_has_focus(window, cx)
    }

    pub(super) fn run_comparison_shortcut(
        &mut self,
        shortcut: ComparisonShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ComparisonShortcut::*;

        if !self.visible {
            cx.propagate();
            return;
        }
        if self.commands.patch_focus().is_some() || self.file_confirmation().is_some() {
            return;
        }
        match shortcut {
            Save => {
                self.save_all(window, cx);
            }
            PreviousChange => self.navigate(false, window, cx),
            NextChange => self.navigate(true, window, cx),
            FindAll => self.open_search(SearchScope::All, false, window, cx),
            PreviousMatch => self.next_match(false, window, cx),
            NextMatch => self.next_match(true, window, cx),
            AutoMerge => self.start_merge(MergeOperation::Auto, None, window, cx),
            GotoLine => self.open_goto(window, cx),
            SwapPanes => self.swap_panes(window, cx),
            CopyFileLeft | CopyFileRight => {
                if self.focused_editor(window, cx).is_none()
                    && !self.auxiliary_input_focused(window, cx)
                {
                    let from = if shortcut == CopyFileLeft {
                        Side::Right
                    } else {
                        Side::Left
                    };
                    self.copy_file(from, window, cx);
                } else {
                    cx.propagate();
                }
            }
            TrashFile => {
                // Option+Delete is forward group deletion on macOS, even
                // when the editor is already at the end of the document.
                if !self.auxiliary_input_focused(window, cx)
                    && (!cfg!(target_os = "macos") || self.focused_editor(window, cx).is_none())
                {
                    self.request_trash(window, cx);
                }
            }
        }
    }

    pub(super) fn run_compare_command(
        &mut self,
        command: CompareCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !command.enabled(self) {
            return;
        }
        match command {
            CompareCommand::IgnoreBlank | CompareCommand::IgnoreLineEndings => {
                let mut preferences = self.compare_preferences();
                if matches!(command, CompareCommand::IgnoreBlank) {
                    preferences.ignore_blank = !preferences.ignore_blank;
                } else {
                    preferences.strict_eol = !preferences.strict_eol;
                }
                self.apply_compare(&preferences, window, cx);
                cx.emit(PreferencesChanged::Compare(preferences));
            }
            CompareCommand::Filters => self.open_filters(window, cx),
            CompareCommand::AddSyncPoint => self.add_sync_point(window, cx),
            CompareCommand::ClearSyncPoints => {
                self.rules.points = std::sync::Arc::from([]);
                self.rules_changed(window, cx);
            }
            CompareCommand::Patch => self.open_current_patch(window, cx),
        }
    }

    fn compare_options_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        let label = tr!("比较选项", "Compare options");
        let menu = action("compare-options", tr!("规则", "Rules"), self.busy.is_none())
            .ghost()
            .tooltip(label)
            .dropdown_caret(true)
            .accessibility_label(label)
            .accessibility_id("text-compare-options")
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(view) = owner.upgrade() else {
                    return menu;
                };
                let view = view.read(cx);
                let item = |command: CompareCommand| {
                    let owner = owner.clone();
                    PopupMenuItem::new(command.label())
                        .checked(command.checked(view))
                        .disabled(!command.enabled(view))
                        .on_click(move |_, window, cx| {
                            let owner = owner.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = owner.update(cx, |view, cx| {
                                    view.run_compare_command(command, window, cx)
                                });
                            });
                        })
                };
                for command in [
                    CompareCommand::IgnoreBlank,
                    CompareCommand::IgnoreLineEndings,
                    CompareCommand::Filters,
                ] {
                    menu = menu.item(item(command));
                }
                menu.separator()
                    .item(item(CompareCommand::AddSyncPoint))
                    .item(item(CompareCommand::ClearSyncPoints))
                    .item(item(CompareCommand::Patch))
            });
        #[cfg(test)]
        let menu = measure_control(menu, self.test_menu_bounds[0].clone());
        menu
    }

    pub(super) fn run_display_command(
        &mut self,
        command: DisplayCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible || !command.enabled(self.display) {
            return;
        }
        let mut display = self.display;
        command.apply(&mut display);
        self.apply_display(display, window, cx);
        cx.emit(PreferencesChanged::Text(display));
    }

    fn display_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        let label = tr!("显示选项", "Display options");
        let menu = action("display-options", tr!("显示", "Display"), true)
            .ghost()
            .tooltip(label)
            .dropdown_caret(true)
            .accessibility_label(label)
            .accessibility_id("text-display-options")
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(view) = owner.upgrade() else {
                    return menu;
                };
                let display = view.read(cx).display;
                let item = |command: DisplayCommand| {
                    let owner = owner.clone();
                    PopupMenuItem::new(command.label())
                        .checked(command.checked(display))
                        .disabled(!command.enabled(display))
                        .on_click(move |_, window, cx| {
                            let owner = owner.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = owner.update(cx, |view, cx| {
                                    view.run_display_command(command, window, cx)
                                });
                            });
                        })
                };
                for command in [
                    DisplayCommand::Wrap,
                    DisplayCommand::LineNumbers,
                    DisplayCommand::ActiveLine,
                    DisplayCommand::Whitespace,
                    DisplayCommand::AlignChanges,
                ] {
                    menu = menu.item(item(command));
                }
                menu.separator()
                    .item(PopupMenuItem::label(trf!(
                        "字号 · {} px",
                        "Font size · {} px",
                        display.font_size
                    )))
                    .item(item(DisplayCommand::SmallerFont))
                    .item(item(DisplayCommand::LargerFont))
            });
        #[cfg(test)]
        let menu = measure_control(menu, self.test_menu_bounds[1].clone());
        menu
    }

    fn comparison_area(
        &self,
        merging: bool,
        aligned: Option<&Arc<Rows>>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = window.viewport_size().width;
        let drawer = width <= px(1200.);
        let gutter = if merging { MERGE_GUTTER } else { GUTTER };
        let navigation_open = self.navigation_open();
        let navigation_width = if !drawer && navigation_open {
            super::text_commands::NAVIGATION_WIDTH
        } else {
            0.
        };
        let pane_width = (width - px(navigation_width + gutter * if merging { 2. } else { 1. }))
            / if merging { 3. } else { 2. };
        let divider = || div().w(px(gutter)).flex_shrink_0().bg(p.inset);
        let pane_search_open = self
            .sides()
            .iter()
            .any(|&side| self.search_open(SearchScope::Pane(side)));
        let columns = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .border_b_1()
                    .border_color(p.line)
                    .flex_shrink_0()
                    .child(self.header(Side::Left, pane_width, p, cx))
                    .child(if merging {
                        divider()
                    } else {
                        divider()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(self.swap_button(cx))
                    })
                    .children(merging.then(|| self.header(Side::Result, pane_width, p, cx)))
                    .children(merging.then(divider))
                    .child(self.header(Side::Right, pane_width, p, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.editor(Side::Left, aligned, p, cx))
                    .child(self.render_gutter(merging.then_some(Side::Left), aligned, p, cx))
                    .children(merging.then(|| self.editor(Side::Result, aligned, p, cx)))
                    .children(
                        merging.then(|| self.render_gutter(Some(Side::Right), aligned, p, cx)),
                    )
                    .child(self.editor(Side::Right, aligned, p, cx)),
            )
            .children(pane_search_open.then(|| {
                // A shared footer keeps the editor viewports and the gutters aligned.
                div()
                    .flex()
                    .items_stretch()
                    .flex_shrink_0()
                    .min_h_0()
                    .max_h(relative(0.5))
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(p.line)
                    .bg(p.inset)
                    .child(self.render_pane_search(Side::Left, p, cx))
                    .child(divider())
                    .children(merging.then(|| self.render_pane_search(Side::Result, p, cx)))
                    .children(merging.then(divider))
                    .child(self.render_pane_search(Side::Right, p, cx))
            }));
        let area = div().relative().flex().flex_1().min_h_0().overflow_hidden();
        let navigation = navigation_open.then(|| self.render_navigation(p, drawer, cx));
        if drawer {
            area.child(columns).children(navigation)
        } else {
            area.children(navigation).child(columns)
        }
    }

    fn render_pane_search(&self, side: Side, p: Palette, cx: &mut Context<Self>) -> Div {
        let cell = div().flex().flex_col().flex_1().min_w_0().min_h_0();
        let Some(content) = self.render_search(SearchScope::Pane(side), p, cx) else {
            return cell;
        };
        let popup = div()
            .id(("pane-search", side.index()))
            .role(Role::Group)
            .aria_label(trf!("在{}查找", "Find in {}", self.side_label(side)))
            .tab_group()
            .flex_auto()
            .min_h_0()
            .overflow_y_scroll()
            .bg(p.paper)
            .px_2()
            .py_1()
            .child(content);
        #[cfg(test)]
        let cell = {
            let bounds = self.test_layout.pane_search[side.index()].clone();
            cell.relative().child(
                canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            )
        };
        cell.child(popup)
    }

    fn swap_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let button = toolbar_icon(
            "swap-panes",
            tr!("交换左右栏 (Alt+\\)", "Swap sides (Alt+\\)"),
            IconName::ArrowLeftRight,
            self.busy.is_none() && self.revision().is_some(),
        )
        .secondary()
        .on_click(cx.listener(|this, _, window, cx| this.swap_panes(window, cx)));
        #[cfg(test)]
        let button = measure_control(button, self.test_layout.swap.clone());
        button
    }

    fn merge_toolbar(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let merge = self.merge.as_ref().expect("merge workspace");
        let writable = self.busy.is_none() && !self.pane(Side::Result).readonly();
        let commands = [
            MergeOperation::Auto,
            MergeOperation::Pull(MergeSide::Local),
            MergeOperation::Pull(MergeSide::Remote),
            MergeOperation::Resolve(MergeSide::Local),
            MergeOperation::Resolve(MergeSide::Remote),
        ];
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(p.line)
            .flex_shrink_0()
            .children(commands.into_iter().enumerate().map(|(i, op)| {
                action(("merge-command", i), merge_label(op), writable)
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_merge(op, None, window, cx)
                    }))
            }))
            .child(
                action(
                    "next-conflict",
                    tr!("↓ 下一冲突", "↓ Next conflict"),
                    !merge.conflict_indices.is_empty(),
                )
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| this.next_conflict(window, cx))),
            )
            .child(div().flex_1())
            .child(
                action("merge-log", tr!("合并日志", "Merge log"), true)
                    .ghost()
                    .toggled(merge.show_log)
                    .when(merge.show_log, |button| button.custom(p.selected(cx)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(merge) = &mut this.merge {
                            merge.show_log = !merge.show_log;
                        }
                        cx.notify();
                    })),
            )
    }

    fn render_merge_log(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let merge = self.merge.as_ref().filter(|merge| merge.show_log)?;
        let close = action("close-merge-log", tr!("关闭", "Close"), true)
            .ghost()
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(merge) = &mut this.merge {
                    merge.show_log = false;
                }
                cx.notify();
            }));
        #[cfg(test)]
        let close = measure_control(close, self.test_layout.merge_log_close.clone());
        Some(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .border_t_1()
                .border_color(p.line)
                .bg(p.inset)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .child(div().flex_1().text_xs().text_color(p.muted).child(trf!(
                            "合并日志 · {} 条",
                            "Merge log · {}",
                            merge.log.len()
                        )))
                        .child(
                            action("copy-merge-log", tr!("复制", "Copy"), !merge.log.is_empty())
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| this.copy_merge_log(cx))),
                        )
                        .child(
                            action(
                                "clear-merge-log",
                                tr!("清空", "Clear"),
                                !merge.log.is_empty(),
                            )
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.clear_merge_log(cx))),
                        )
                        .child(close),
                )
                .child(
                    div()
                        .id("merge-log-content")
                        .max_h(px(108.))
                        .overflow_y_scroll()
                        .text_xs()
                        .px_3()
                        .py_2()
                        .children(merge.log.is_empty().then(|| {
                            div()
                                .text_color(p.muted)
                                .child(tr!("尚无合并操作。", "No merge operations yet."))
                        }))
                        .children(merge.log.iter().rev().map(|(error, message)| {
                            div()
                                .text_color(if *error { p.removed } else { p.text })
                                .child(message.clone())
                        })),
                ),
        )
    }

    pub(super) fn side_label(&self, side: Side) -> &'static str {
        match (self.merge.is_some(), side) {
            (true, Side::Left) => tr!("本地", "Local"),
            (true, Side::Right) => tr!("远端", "Remote"),
            (_, Side::Result) => tr!("结果", "Result"),
            (false, Side::Left) => tr!("左侧", "Left"),
            (false, Side::Right) => tr!("右侧", "Right"),
        }
    }

    fn header(&self, side: Side, width: Pixels, p: Palette, cx: &mut Context<Self>) -> Div {
        let pane = self.pane(side);
        let doc = pane.doc.as_ref();
        let name = self.labels[side.index()].clone().unwrap_or_else(|| {
            doc.map_or_else(
                || tr!("未选择文件", "No file selected").into(),
                |doc| doc.name.clone(),
            )
        });
        let details = doc.map_or_else(
            || tr!("文本文件", "Text file").into(),
            |doc| {
                trf!(
                    "{} 行{}{}{}",
                    "{} lines{}{}{}",
                    doc.line_count,
                    if super::display_workspace::fast_view(doc) {
                        tr!(" · 大文件模式", " · Fast view")
                    } else {
                        ""
                    },
                    if doc.lossy {
                        tr!(" · 解码有损", " · Lossy decode")
                    } else {
                        ""
                    },
                    if doc.dirty || pane.desynced {
                        tr!(" · 未保存", " · Unsaved")
                    } else {
                        ""
                    },
                )
            },
        );
        let enabled = self.busy.is_none();
        let save_visible = width >= px(224.);
        let full = width >= px(290.);
        let save_as_visible = width >= px(352.);
        let caption = div()
            .id(("pane-name", side.index()))
            .flex_1()
            .min_w_0()
            .truncate()
            .font_semibold()
            .child(name)
            .when_some(doc, |caption, doc| {
                let path: SharedString = doc.path.clone().into();
                caption.tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
            });
        // Same-named files are common when comparing versions of a project.
        let parent = doc.and_then(|doc| {
            let duplicate = self.sides().iter().any(|other| {
                *other != side
                    && self
                        .pane(*other)
                        .doc
                        .as_ref()
                        .is_some_and(|other| other.name == doc.name)
            });
            if !doc.has_backing_file || !duplicate {
                return None;
            }
            let parent = std::path::Path::new(&doc.path).parent()?;
            Some(parent.to_string_lossy().into_owned())
        });
        let header = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .px_2()
            .py_1()
            .bg(p.paper)
            .border_t_2()
            .border_color(if self.active == side { p.teal } else { p.line })
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(p.line)
                            .bg(if side == Side::Result {
                                p.accent_bg
                            } else {
                                p.inset
                            })
                            .text_color(if side == Side::Result {
                                p.teal
                            } else {
                                p.muted
                            })
                            .text_xs()
                            .font_semibold()
                            .child(self.side_label(side)),
                    )
                    .child(caption)
                    .children(pane.dirty(cx).then(|| {
                        div()
                            .text_color(p.changed)
                            .text_xs()
                            .flex_shrink_0()
                            .child("●")
                    }))
                    .child(
                        Button::new(("pick", side.index()))
                            .with_size(Size::Small)
                            .icon(IconName::FolderOpen)
                            .disabled(!enabled)
                            .accessibility_label(trf!(
                                "打开{}文件…",
                                "Open {} file…",
                                self.side_label(side)
                            ))
                            .tooltip(tr!("选择文件…", "Choose file…"))
                            .ghost()
                            .on_click(
                                cx.listener(move |this, _, window, cx| this.pick(side, window, cx)),
                            ),
                    )
                    .children(doc.map(|doc| {
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .children(save_visible.then(|| {
                                self.pane_action(
                                    side,
                                    doc,
                                    PaneCommand::Save,
                                    IconName::Save,
                                    p,
                                    cx,
                                )
                            }))
                            .children(save_as_visible.then(|| {
                                self.pane_action(
                                    side,
                                    doc,
                                    PaneCommand::SaveAs,
                                    IconName::FileOutput,
                                    p,
                                    cx,
                                )
                            }))
                            .children(full.then(|| {
                                self.pane_action(
                                    side,
                                    doc,
                                    PaneCommand::Reload,
                                    IconName::RefreshCw,
                                    p,
                                    cx,
                                )
                            }))
                            .children(full.then(|| {
                                self.pane_action(
                                    side,
                                    doc,
                                    PaneCommand::ToggleLock,
                                    if pane.readonly() {
                                        IconName::LockKeyhole
                                    } else {
                                        IconName::LockKeyholeOpen
                                    },
                                    p,
                                    cx,
                                )
                            }))
                            .child(self.pane_menu(
                                side,
                                doc,
                                PaneMenu::File {
                                    save_visible,
                                    save_as_visible,
                                    full,
                                },
                                cx,
                            ))
                    })),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .children(doc.map(|doc| self.pane_menu(side, doc, PaneMenu::Encoding, cx)))
                    .children(doc.map(|doc| self.pane_menu(side, doc, PaneMenu::Endings, cx)))
                    .children((!full && pane.readonly()).then(|| {
                        div()
                            .text_xs()
                            .flex_shrink_0()
                            .text_color(p.teal)
                            .child(tr!("只读", "Read-only"))
                    }))
                    .child(
                        div()
                            .id(("pane-details", side.index()))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(p.muted)
                            .child(parent.unwrap_or_else(|| details.clone()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(details.clone()).build(window, cx)
                            }),
                    ),
            );
        #[cfg(test)]
        let header = measure_control(header, self.test_layout.pane_header[side.index()].clone())
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col();
        header
    }

    fn pane_action(
        &self,
        side: Side,
        doc: &DocMeta,
        command: PaneCommand,
        icon: IconName,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = doc.doc_id;
        let pane = self.pane(side);
        let label = command.label(pane.desynced, pane.readonly());
        let key = match command {
            PaneCommand::Save => "pane-save",
            PaneCommand::SaveAs => "pane-save-as",
            PaneCommand::Reload => "pane-reload",
            PaneCommand::ToggleLock => "pane-lock",
            _ => unreachable!("unsupported header button"),
        };
        let locked = matches!(command, PaneCommand::ToggleLock) && pane.readonly();
        let button = Button::new((key, side.index()))
            .with_size(Size::Small)
            .icon(icon)
            .ghost()
            .disabled(!self.can_run_pane_command(side, id, command, cx))
            .accessibility_label(trf!("{}：{label}", "{}: {label}", self.side_label(side)))
            .tooltip(label)
            .toggled(locked)
            .when(locked, |button| button.custom(p.selected(cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_pane_command(side, id, command, window, cx)
            }));
        #[cfg(test)]
        let button = match command {
            PaneCommand::Save => {
                measure_control(button, self.test_layout.pane_save[side.index()].clone())
            }
            PaneCommand::SaveAs => {
                measure_control(button, self.test_layout.pane_save_as[side.index()].clone())
            }
            PaneCommand::Reload => {
                measure_control(button, self.test_layout.pane_reload[side.index()].clone())
            }
            _ => div().child(button),
        };
        button
    }

    fn can_run_pane_command(&self, side: Side, id: u64, command: PaneCommand, cx: &App) -> bool {
        let pane = self.pane(side);
        self.visible
            && self.file_confirmation().is_none()
            && (self.busy.is_none()
                || matches!(
                    (self.busy, command),
                    (Some(Busy::EditingLines), PaneCommand::ToggleLock)
                ))
            && pane.doc.as_ref().is_some_and(|doc| {
                doc.doc_id == id
                    && match command {
                        PaneCommand::Save => !pane.readonly() && pane.dirty(cx),
                        PaneCommand::SaveAs => true,
                        PaneCommand::Reload => self.can_reload(side),
                        PaneCommand::ToggleLock => !doc.protected && !pane.desynced,
                        PaneCommand::CopyPath => true,
                        PaneCommand::Open | PaneCommand::Reveal => doc.has_backing_file,
                        PaneCommand::Trash => doc.has_backing_file && !pane.readonly(),
                        PaneCommand::Decode(index) => {
                            index < DECODERS.len() && self.can_choose_decoder(side)
                        }
                        PaneCommand::LineEnding(eol) => {
                            !pane.readonly() && (doc.mixed_eol || doc.eol != eol.as_str())
                        }
                    }
            })
    }

    pub(super) fn run_pane_command(
        &mut self,
        side: Side,
        id: u64,
        command: PaneCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_run_pane_command(side, id, command, cx) {
            return;
        }
        match command {
            PaneCommand::Save => self.save(side, false, false, window, cx),
            PaneCommand::SaveAs => self.save(side, true, false, window, cx),
            PaneCommand::Reload => self.request_replace(Replace::Reload(side, None), window, cx),
            PaneCommand::ToggleLock => self.toggle_lock(side, window, cx),
            PaneCommand::CopyPath => self.copy_file_path(side, cx),
            PaneCommand::Open | PaneCommand::Reveal => {
                self.external_file(side, matches!(command, PaneCommand::Reveal), window, cx)
            }
            PaneCommand::Trash => self.request_pane_trash(side, window, cx),
            PaneCommand::Decode(index) => self.choose_decoder(side, index, window, cx),
            PaneCommand::LineEnding(eol) => self.set_line_endings(side, eol, window, cx),
        }
    }

    fn pane_menu(
        &self,
        side: Side,
        doc: &DocMeta,
        kind: PaneMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = doc.doc_id;
        let (key, label, title, enabled) = match kind {
            PaneMenu::File { .. } => (
                "pane-file-menu",
                String::new(),
                tr!("文件操作", "File actions"),
                self.busy.is_none(),
            ),
            PaneMenu::Encoding => (
                "encoding",
                encoding_display_name(&doc.encoding).to_owned(),
                tr!("按所选编码重新载入", "Reopen using a different encoding"),
                self.can_choose_decoder(side),
            ),
            PaneMenu::Endings => (
                "line-ending",
                if doc.mixed_eol {
                    tr!("混合", "Mixed").into()
                } else {
                    doc.eol.to_ascii_uppercase()
                },
                tr!("转换换行格式", "Change line endings"),
                self.busy.is_none() && !self.pane(side).readonly(),
            ),
        };
        let owner = cx.entity().downgrade();
        let file = matches!(kind, PaneMenu::File { .. });
        let trigger = action((key, side.index()), label, enabled)
            .when(file, |b| b.icon(IconName::Ellipsis))
            .when(!file, |b| b.compact().dropdown_caret(true))
            .tooltip(title)
            .accessibility_label(trf!("{}：{title}", "{}: {title}", self.side_label(side)));
        let menu = match kind {
            PaneMenu::File { .. } => trigger.ghost(),
            PaneMenu::Encoding | PaneMenu::Endings => trigger.secondary(),
        }
        .dropdown_menu(move |mut menu, _, cx| {
            let Some(view) = owner.upgrade() else {
                return menu;
            };
            let view = view.read(cx);
            let add = |command: PaneCommand| {
                let owner = owner.clone();
                let pane = view.pane(side);
                let binding = command
                    .needs_file_binding()
                    .then(|| pane.doc.as_ref().map(FileBinding::from))
                    .flatten();
                let checked = match command {
                    PaneCommand::Decode(index) => pane.decoder == index,
                    PaneCommand::LineEnding(eol) => pane
                        .doc
                        .as_ref()
                        .is_some_and(|doc| !doc.mixed_eol && doc.eol == eol.as_str()),
                    _ => false,
                };
                PopupMenuItem::new(command.label(pane.desynced, pane.readonly()))
                    .disabled(!view.can_run_pane_command(side, id, command, cx))
                    .checked(checked)
                    .on_click(move |_, window, cx| {
                        let owner = owner.clone();
                        let binding = binding.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                if let Some(binding) = binding
                                    && !view
                                        .pane(side)
                                        .doc
                                        .as_ref()
                                        .is_some_and(|doc| binding.matches(doc))
                                {
                                    return;
                                }
                                view.run_pane_command(side, id, command, window, cx)
                            });
                        });
                    })
            };
            match kind {
                PaneMenu::File {
                    save_visible,
                    save_as_visible,
                    full,
                } => {
                    if !save_visible {
                        menu = menu.item(add(PaneCommand::Save));
                    }
                    if !save_as_visible {
                        menu = menu.item(add(PaneCommand::SaveAs));
                    }
                    if !full {
                        menu = menu
                            .item(add(PaneCommand::Reload))
                            .item(add(PaneCommand::ToggleLock));
                    }
                    if !save_as_visible || !full {
                        menu = menu.separator();
                    }
                    menu = menu
                        .item(add(PaneCommand::CopyPath))
                        .item(add(PaneCommand::Open))
                        .item(add(PaneCommand::Reveal))
                        .separator()
                        .item(add(PaneCommand::Trash));
                }
                PaneMenu::Encoding => {
                    for index in 0..DECODERS.len() {
                        menu = menu.item(add(PaneCommand::Decode(index)));
                    }
                }
                PaneMenu::Endings => {
                    for eol in [Eol::Lf, Eol::CrLf, Eol::Cr] {
                        menu = menu.item(add(PaneCommand::LineEnding(eol)));
                    }
                }
            }
            menu
        });
        #[cfg(test)]
        let menu = match kind {
            PaneMenu::File { .. } => {
                measure_control(menu, self.test_pane_menus[side.index()][2].clone())
            }
            PaneMenu::Encoding => {
                measure_control(menu, self.test_pane_menus[side.index()][0].clone())
            }
            PaneMenu::Endings => {
                measure_control(menu, self.test_pane_menus[side.index()][1].clone())
            }
        };
        menu
    }

    fn escape_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        let editor = self.pane(side).editor.clone();
        if geometry::composing(&editor, window, cx) || editor.read(cx).touch_selection().is_some() {
            return false;
        }
        self.arm_tab_focus(side, cx);
        if self.search_open(SearchScope::Pane(side)) {
            return self.close_search(window, cx);
        }
        if self.pane(side).cursors.may_have_more {
            // The native action removes secondary selections and keeps the active range.
            self.mark_extra_cursors(false, window, cx);
            self.reset_occurrences(Some(side));
            return false;
        }
        let state = editor.read(cx);
        if state.selected_range().is_empty() {
            return false;
        }
        let head = state.cursor();
        self.reset_occurrences(Some(side));
        editor.update(cx, |editor, cx| editor.set_selected_range(head..head, cx));
        true
    }

    fn mark_extra_cursors(&mut self, multi: bool, window: &Window, cx: &mut Context<Self>) {
        if let Some(side) = self.focused_editor(window, cx) {
            self.panes[side.index()].cursors.mark(multi);
            if self.wants_text_projection() {
                self.alignment.invalidate_frames();
                cx.notify();
            }
        }
    }

    fn editor(
        &self,
        side: Side,
        aligned: Option<&Arc<Rows>>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let pane = self.pane(side);
        let state = pane.editor.clone();
        let markup_input = self.markup_input(side, cx);
        let paste_input = markup_input.clone();
        let label = trf!("{}文本编辑器", "{} text editor", self.side_label(side));
        let body = if pane.doc.is_some() {
            Editor::new(&pane.editor)
                .bordered(false)
                .appearance(false)
                .readonly(pane.readonly())
                .aria_label(label)
                .w_full()
                .h(relative(1.))
                .font_family("Consolas")
                .text_size(px(self.display.font_size as f32))
                .line_height(px((self.display.font_size as f32 * 1.5).ceil()))
                .on_paste(move |item, window, cx| {
                    let Some(text) = item.text() else {
                        return false;
                    };
                    if paste_input
                        .as_ref()
                        .is_some_and(|input| input.paste_link(&state, &text, window, cx))
                    {
                        return true;
                    }
                    if !text.contains('\r') {
                        return false;
                    }
                    state.update(cx, |editor, cx| {
                        if editor.presentation().is_editable()
                            && editor.marked_text_range(window, cx).is_none()
                        {
                            editor.replace(
                                text.replace("\r\n", "\n").replace('\r', "\n"),
                                window,
                                cx,
                            );
                        }
                    });
                    true
                })
                .into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .text_color(p.muted)
                        .child(tr!("打开一份文本开始比较", "Open a text file to compare")),
                )
                .child(
                    action(
                        ("empty-open", side.index()),
                        tr!("选择文件…", "Choose file…"),
                        self.busy.is_none(),
                    )
                    .primary()
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(side, window, cx))),
                )
                .into_any_element()
        };
        // This tracker belongs to the stock editor's hitbox. When the
        // projection covers it, the projected handler knows the exact range.
        let mapped = aligned.is_none();
        let body = div()
            .size_full()
            .capture_any_mouse_down(
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !matches!(event.button, MouseButton::Left | MouseButton::Right)
                        || !this.visible
                    {
                        return;
                    }
                    let pane = this.pane(side);
                    let editor = pane.editor.read(cx);
                    if pane.doc.is_none() || !editor.input_bounds().contains(&event.position) {
                        return;
                    }
                    // input_bounds is the painted viewport. text_bounds moves
                    // with the document and can be entirely above a scrolled pane.
                    let editing = event.button == MouseButton::Left;
                    this.activate_pane(side, cx);
                    if !editing {
                        return;
                    }
                    if mapped {
                        let editor = this.pane(side).editor.read(cx);
                        if event.click_count == 1
                            && !editor.selected_range().is_empty()
                            && let Some((byte, before)) =
                                crate::mapped_pointer::hit(editor, event.position)
                            && this.begin_text_drag(side, byte, before, event, window, cx)
                        {
                            return;
                        }
                        this.begin_mapped_selection(side, event, window, cx);
                    }
                    let pane = &mut this.panes[side.index()];
                    if event.modifiers.alt {
                        pane.cursors.mark(true);
                    } else if !event.modifiers.shift {
                        pane.cursors.mark(false);
                    }
                    if this.wants_text_projection() {
                        cx.notify();
                    }
                }),
            )
            .child(body);
        let body = if cfg!(windows) || markup_input.is_some() {
            let editor = pane.editor.clone();
            let focus = editor.read(cx).focus_handle(cx);
            let composition = pane.composition.clone();
            let markup = markup_input.clone();
            // Register after the stock editor so platform input uses
            // the same composition and markup behavior in both presentations.
            body.child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, cx| {
                        if focus.is_focused(window) {
                            window.handle_input(
                                &focus,
                                ProjectedInput::stock(editor, cx)
                                    .with_markup_input(markup)
                                    .with_composition_state(composition),
                                cx,
                            );
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        } else {
            body
        }
        .into_any_element();
        let body = match aligned {
            Some(rows) => self.render_projected(side, p, body, rows, markup_input, cx),
            None => body,
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .h_full()
            .overflow_hidden()
            .bg(p.paper)
            .child(
                div()
                    .flex_1()
                    .relative()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .children(
                        aligned
                            .is_none()
                            .then(|| self.render_line_fills(side, p))
                            .flatten(),
                    )
                    .child(body),
            )
            .children(self.render_overview(side, p, cx))
    }

    fn toolbar_change_target(&self, cx: &App) -> Option<usize> {
        let count = self.change_count();
        if count == 0 {
            return None;
        }
        self.selected
            .filter(|&index| index < count)
            .or_else(|| self.change_for_action(cx))
            .or(Some(0))
    }

    fn copy_button(
        &self,
        from: Side,
        label: &'static str,
        id: &'static str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active;
        let current = self
            .diff
            .as_ref()
            .map(|(stamp, _)| ComparisonRevision::Pair(*stamp))
            .or_else(|| {
                self.merge
                    .as_ref()?
                    .diff
                    .as_ref()
                    .map(|(stamp, _)| ComparisonRevision::Merge(*stamp))
            })
            .zip(self.toolbar_change_target(cx));
        let to = if self.merge.is_some() {
            Side::Result
        } else {
            from.other()
        };
        let button = toolbar_icon(
            id,
            label,
            icon,
            current.is_some() && self.busy.is_none() && !self.pane(to).readonly(),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some((stamp, index)) = current
                && this.active == active
                && this.toolbar_change_target(cx) == Some(index)
            {
                this.apply_change(stamp, index, from, window, cx);
            }
        }));
        #[cfg(test)]
        let button = measure_control(button, self.test_layout.copy_change[from.index()].clone());
        button
    }

    fn delete_change_button(&self, cx: &mut Context<Self>) -> Button {
        let side = self.active;
        let current = self
            .diff
            .as_ref()
            .map(|(stamp, _)| *stamp)
            .zip(self.change_for_action(cx));
        toolbar_icon(
            "delete-current-change",
            tr!("删除当前段", "Delete change"),
            IconName::Trash,
            current.is_some_and(|(stamp, index)| self.can_delete_change(stamp, index, side)),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some((stamp, index)) = current
                && this.change_for_action(cx) == Some(index)
            {
                this.delete_change(stamp, index, side, window, cx);
            }
        }))
    }

    fn render_file_confirmation(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let confirmation = self.file_confirmation()?;
        let notice = self.notice.clone()?;
        let title = if matches!(notice, Notice::Trash(..)) {
            tr!("删除文件", "Delete file")
        } else {
            tr!("放弃编辑", "Discard changes")
        };
        Some(
            deferred(
                div()
                    .id("file-confirmation")
                    .role(Role::AlertDialog)
                    .aria_label(title)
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
                            .rounded_md()
                            .border_1()
                            .border_color(p.line)
                            .shadow_md()
                            .overflow_hidden()
                            .bg(p.paper)
                            .child(div().px_3().py_2().font_semibold().child(title))
                            .child(self.render_notice(notice, p, cx)),
                    )
                    .focus_trap("file-confirmation-focus", &confirmation.trap),
            )
            .with_priority(POPUP_PRIORITY),
        )
    }

    fn render_notice(&self, notice: Notice, p: Palette, cx: &mut Context<Self>) -> Div {
        let dismiss = if matches!(notice, Notice::Error(_) | Notice::Info(_)) {
            tr!("关闭", "Close")
        } else {
            tr!("取消", "Cancel")
        };
        let cancel = action("dismiss-notice", dismiss, true)
            .when_some(self.file_confirmation(), |button, confirmation| {
                button.track_focus(&confirmation.cancel)
            })
            .ghost()
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.dismiss_file_confirmation(window, cx) {
                    this.notice = None;
                    cx.notify();
                }
            }));
        #[cfg(test)]
        let cancel = measure_control(cancel, self.test_layout.dismiss_notice.clone());
        let mut bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_2()
            .bg(p.paper)
            .border_b_1()
            .border_color(p.line);
        let message;
        match notice {
            Notice::Error(error) | Notice::Info(error) => message = error,
            Notice::Discard(replace) => {
                message = tr!(
                    "此侧有未保存的编辑。继续会用磁盘内容替换编辑器。",
                    "This side has unsaved edits. Continuing replaces them with the file on disk."
                )
                .into();
                let button = action(
                    "discard-open",
                    tr!("放弃并继续", "Discard and continue"),
                    self.busy.is_none(),
                )
                .danger()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.confirm_replace(&replace, window, cx);
                    this.restore_file_confirmation_focus(window, cx);
                }));
                #[cfg(test)]
                let button = measure_control(button, self.test_layout.discard_confirm.clone());
                bar = bar.child(button);
            }
            Notice::Trash(confirmation) => {
                let path = &confirmation.file.path;
                message = trf!(
                    "移入回收站：{path}。编辑内容仍保留，可另存为副本。",
                    "Move {path} to the Recycle Bin? You can still save a copy of the edits."
                );
                bar = bar.child(
                    action(
                        "trash-confirm",
                        tr!("移入回收站", "Move to Recycle Bin"),
                        self.busy.is_none(),
                    )
                    .danger()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.trash_confirmed(&confirmation, window, cx);
                        this.restore_file_confirmation_focus(window, cx);
                    })),
                );
            }
        }
        bar.child(cancel)
            .child(div().flex_1().min_w_0().text_color(p.text).child(message))
    }

    fn apply_change(
        &mut self,
        stamp: ComparisonRevision,
        index: usize,
        from: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match stamp {
            ComparisonRevision::Pair(stamp) => self.copy(stamp, index, from, window, cx),
            ComparisonRevision::Merge(stamp) => {
                if let Some(side) = from.merge_source() {
                    self.merge_copy(stamp, index, side, window, cx);
                }
            }
        }
    }

    fn render_gutter(
        &self,
        edge: Option<Side>,
        aligned: Option<&Arc<Rows>>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sides = match edge {
            Some(Side::Left) => [Side::Left, Side::Result],
            Some(_) => [Side::Result, Side::Right],
            None => Side::ALL,
        };
        let (geometry, stamp) = if let Some(from) = edge {
            let merge = self.merge.as_ref().unwrap();
            (
                &merge.gutters[from.index()],
                merge
                    .diff
                    .as_ref()
                    .map(|(stamp, _)| ComparisonRevision::Merge(*stamp)),
            )
        } else {
            (
                &self.gutter,
                self.diff
                    .as_ref()
                    .map(|(stamp, _)| ComparisonRevision::Pair(*stamp)),
            )
        };
        let painted = geometry.bands.clone();
        let selected = self.selected;
        let editors = sides.map(|side| {
            let pane = self.pane(side);
            (pane.editor.clone(), pane.committed.clone())
        });
        let layout = geometry.layout;
        let projected = match layout {
            Some(geometry::GutterLayout::Projected(_)) => {
                aligned.map(|rows| self.gutter_projection(sides, rows))
            }
            _ => None,
        };
        let paint_projection = projected.clone();
        #[cfg(test)]
        let test_bounds = match edge {
            None => self.test_gutter_bounds.clone(),
            Some(from) => self.test_merge_gutter_bounds[from.index()].clone(),
        };
        let ink = canvas(
            move |_bounds, _, _| {
                #[cfg(test)]
                test_bounds.set(_bounds);
            },
            move |bounds, (), window, cx| {
                let [left, right] = editors.each_ref().map(|(editor, _)| editor.read(cx));
                if !layout.is_some_and(|layout| {
                    gutter_frame_current(layout, paint_projection.as_ref(), [left, right], window)
                }) || !delta::same_snapshot(&editors[0].1, left.text())
                    || !delta::same_snapshot(&editors[1].1, right.text())
                {
                    return;
                }
                let x = bounds.origin.x;
                let end = bounds.origin.x + bounds.size.width;
                let mid = x + bounds.size.width / 2.;
                let y = |at| bounds.origin.y + at;
                for band in &painted {
                    let mut shape = PathBuilder::fill();
                    let [l, r] = band.top.map(y);
                    let [lb, rb] = band.bottom.map(y);
                    shape.move_to(point(x, l));
                    shape.cubic_bezier_to(point(end, r), point(mid, l), point(mid, r));
                    shape.line_to(point(end, rb));
                    shape.cubic_bezier_to(point(x, lb), point(mid, rb), point(mid, lb));
                    shape.close();
                    let color = p.change(band.kind);
                    if let Ok(path) = shape.build() {
                        window.paint_path(
                            path,
                            color.opacity(if selected == Some(band.index) {
                                0.34
                            } else {
                                0.20
                            }),
                        );
                    }
                    for (edge, top, bottom) in [(x, l, lb), (end - px(2.), r, rb)] {
                        if bottom > top {
                            window.paint_quad(fill(
                                Bounds::new(point(edge, top), size(px(2.), bottom - top)),
                                color.opacity(0.65),
                            ));
                        }
                    }
                }
            },
        )
        .size_full();
        let mut gutter = div()
            .id(("change-gutter", sides[0].index()))
            .role(Role::Group)
            .aria_label(trf!(
                "{}与{}之间的差异段操作",
                "Change block actions between {} and {}",
                self.side_label(sides[0]),
                self.side_label(sides[1])
            ))
            .relative()
            .h_full()
            .w(px(if edge.is_some() { MERGE_GUTTER } else { GUTTER }))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(p.inset)
            .child(ink);
        if let (Some(stamp), Some(layout)) = (stamp, geometry.layout) {
            for band in &geometry.bands {
                for from in Side::ALL
                    .into_iter()
                    .filter(|from| edge.is_none_or(|edge| edge == *from))
                {
                    let Some(y) = band.arrow[from.index()] else {
                        continue;
                    };
                    let to = if edge.is_some() {
                        Side::Result
                    } else {
                        from.other()
                    };
                    let disabled = self.busy.is_some() || self.pane(to).readonly();
                    let index = band.index;
                    let number = index + 1;
                    let source = self.side_label(from);
                    let target = self.side_label(to);
                    let description = trf!(
                        "将第 {number} 个差异段从{source}复制到{target}",
                        "Copy change {number} from {source} to {target}"
                    );
                    let icon = Icon::empty().path(crate::assets::CHANGE_COPY_ICON);
                    let icon = if from == Side::Right {
                        icon.rotate(radians(std::f32::consts::PI))
                    } else {
                        icon
                    };
                    let click_projection = projected.clone();
                    gutter = gutter.child(
                        div().absolute().top(y).left(arrow_left(edge, from)).child(
                            Button::new(("gutter-copy", index * 2 + from.index()))
                                .with_size(Size::Small)
                                .size(px(geometry::ARROW_SIZE))
                                .icon(icon)
                                .disabled(disabled)
                                .rounded(px(12.))
                                .accessibility_label(description.clone())
                                .tooltip(description)
                                .ghost()
                                .text_color(if disabled { p.muted } else { p.teal })
                                .when(disabled, |button| button.opacity(0.3))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.comparison_revision() != Some(stamp)
                                        || (click_projection.is_some()
                                            && this.alignment.scroll_pending())
                                    {
                                        return;
                                    }
                                    let editors = sides.map(|side| this.pane(side).editor.read(cx));
                                    if gutter_frame_current(
                                        layout,
                                        click_projection.as_ref(),
                                        editors,
                                        window,
                                    ) {
                                        this.apply_change(stamp, index, from, window, cx);
                                    }
                                })),
                        ),
                    );
                }
            }
        }
        gutter
    }
}

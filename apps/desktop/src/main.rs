#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

// The GPUI action derive expands paths through this crate name.
extern crate gpui_kit as gpui;

#[macro_use]
mod i18n;

mod aligned_view;
mod alignment_rows;
mod assets;
#[cfg(windows)]
mod bidi_layout;
#[cfg(windows)]
mod bidi_presence;
mod character_delete;
mod code_comments;
mod delta;
mod display_workspace;
mod editor_menu;
mod file_commands;
mod folder_view;
mod geometry;
mod group_motion;
mod hex_view;
mod image_view;
#[cfg(windows)]
mod instance;
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "instance/unix.rs"]
mod instance;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod launch_ipc;
mod line_commands;
mod line_motion;
mod mapped_pointer;
mod match_selection;
mod merge_workspace;
mod page_motion;
mod path_picker;
mod projected_input;
mod repository_view;
mod save_report;
mod scroll_sync;
mod search_workspace;
mod selection_history;
mod structure;
mod syntax;
mod text_commands;
mod ui;
mod workbench;
mod workspace_menus;
#[cfg(test)]
mod workspace_tests;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use ccmp_config::native::{ComparePreferences, SettingsFile, TextPreferences};
use ccmp_service::{
    AppState, DiffResult, DocMeta, DocView, DocumentVersion, EditorEndings, InputAccess,
    LatestDiff, LoadTextOptions, MergeRevision, PairOptions, PairRevision, PairSide, SaveError,
    SyncPoint, TripleDiff, Utf8Edit, compare_pair, compare_triple, register_files,
};
use gpui_kit::{
    component::input::{
        EditorState, GutterDecorationCollection, InputEditsEvent, InputEvent,
        RangeDecorationCollection, Rope, RopeExt, TabSize, TextDecorationCollection,
    },
    *,
};

use display_workspace::{CurrentOverview, InlineKey, LineMarksKey, Overview, OverviewBounds};
use file_commands::FileBinding;
use geometry::GutterGeometry;
use match_selection::MatchSelection;
use merge_workspace::MergeWorkspace;
use save_report::{SaveProblem, SaveReport};
use scroll_sync::ScrollSync;
use search_workspace::{EditEndings, SearchPanels, SearchScope, WindowSearch};
use text_commands::TextCommands;
use workbench::preferences::{PreferencesChanged, SettingsState};

const SYNTAX_NOTICES: &str = concat!(
    include_str!("../vendor/NOTICE-syntax.txt"),
    "\n\nCodeMirror legacy mode tokenization rules (MIT)\n",
    include_str!("../vendor/LICENSE-codemirror-legacy-modes"),
    "\n\ntree-sitter-jinja (Apache-2.0)\nhttps://github.com/cathaysia/tree-sitter-jinja/tree/f46e979278123e3b6949381896f3917f378af068\n",
    include_str!("../vendor/tree-sitter-jinja/LICENSE"),
    "\n\ntree-sitter-liquid (MIT)\nhttps://github.com/hankthetank27/tree-sitter-liquid/tree/e45dbac8c5fa95b1f0e00e7e0c04bc8855823391\n",
    include_str!("../vendor/tree-sitter-liquid/LICENSE"),
);

use ccmp_config::TEXT_DECODERS as DECODERS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
    Result,
}

impl Side {
    const ALL: [Self; 2] = [Self::Left, Self::Right];
    const MERGE: [Self; 3] = [Self::Left, Self::Result, Self::Right];
    const STORAGE: [Self; 3] = [Self::Left, Self::Right, Self::Result];

    const fn index(self) -> usize {
        self as usize
    }

    const fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Result => Self::Result,
        }
    }

    const fn pair_side(self) -> PairSide {
        match self {
            Self::Left => PairSide::Left,
            Self::Right => PairSide::Right,
            Self::Result => unreachable!(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ComparisonRevision {
    Pair(PairStamp),
    Merge(MergeRevision),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PairStamp {
    docs: PairRevision,
    rules: u64,
}

#[derive(Clone, Default)]
struct CompareRules {
    generation: u64,
    ignore_blank: bool,
    filters: Arc<[String]>,
    points: Arc<[SyncPoint]>,
}

enum ComparisonDiff {
    Pair(DiffResult, Overview, Option<Arc<aligned_view::Rows>>),
    Merge(
        TripleDiff,
        Vec<usize>,
        Overview,
        Option<Arc<aligned_view::Rows>>,
    ),
}

struct EditorSurface {
    editor: Entity<EditorState>,
    inline: RangeDecorationCollection,
    inline_ink: TextDecorationCollection,
    line_marks: GutterDecorationCollection,
    subscriptions: Vec<Subscription>,
}

struct Pane {
    parked: Option<EditorSurface>,
    listeners: Vec<Subscription>,
    editor: Entity<EditorState>,
    inline: RangeDecorationCollection,
    inline_ink: TextDecorationCollection,
    line_marks: GutterDecorationCollection,
    sync_marks: Option<GutterDecorationCollection>,
    overview_bounds: OverviewBounds,
    measured_scroll_width: Option<aligned_view::MeasuredScrollWidth>,
    doc: Option<DocMeta>,
    syntax_name: Option<Arc<str>>,
    syntax_tab_width: Option<u8>,
    syntax_view: Option<syntax::VisibleSyntax>,
    decoder: usize,
    committed: Rope,
    has_native_history: bool,
    #[cfg(windows)]
    bidi_byte: Option<usize>,
    reloaded_from: Option<Rope>,
    selections: selection_history::SelectionHistory,
    tab_focus: selection_history::TabFocus,
    // GPUI exposes only the primary selection. Track inputs that can add
    // cursors so commands using one explicit range never discard a multi-edit.
    cursors: selection_history::CursorState,
    // One-based logical line and UTF-16 column, as in the web editor.
    caret: (usize, usize),
    edit_endings: EditEndings,
    composition: projected_input::CompositionState,
    late_ime_base: Option<usize>,
    frozen: bool,
    desynced: bool,
}

impl Pane {
    fn update_caret(&mut self, cx: &App) -> bool {
        if self.doc.is_none() {
            return false;
        }
        let editor = self.editor.read(cx);
        let text = editor.text();
        let offset = editor.cursor().min(text.len());
        let row = text.offset_to_point(offset).row;
        let line_start = text.line_start_offset(row);
        let column = text.byte_to_utf16_idx(offset) - text.byte_to_utf16_idx(line_start);
        let next = (row + 1, column + 1);
        if self.caret == next {
            return false;
        }
        self.caret = next;
        true
    }

    // GPUI 1.0 discards native undo/redo when an editor becomes read-only.
    // Keep the editable entity alive while a temporary surface handles selection and copy.
    fn sync_access(
        &mut self,
        display: TextPreferences,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let readonly = self.readonly();
        let current = self.editor.read(cx);
        if current.is_editable() != readonly {
            return;
        }
        // Untouched files have no history to preserve. Keep the same editor
        // and avoid copying a large document during a decoder change.
        if !self.has_native_history && self.parked.is_none() {
            self.editor
                .update(cx, |state, cx| state.set_readonly(readonly, cx));
            return;
        }
        let selections = current.selections();
        // An inactive tab may never lay out its temporary surface.
        let scroll = if current.visible_row_range().is_none()
            && let Some(original) = &self.parked
        {
            original.editor.read(cx).scroll_offset()
        } else {
            current.scroll_offset()
        };
        let focused = current.focus_handle(cx).is_focused(window);
        let mut next = if readonly {
            let text = current.text().to_string();
            let surface = Workspace::editor_surface(window, cx);
            surface
                .editor
                .update(cx, |state, cx| state.set_value(text, window, cx));
            surface
        } else if let Some(surface) = self.parked.take() {
            surface
        } else {
            self.editor
                .update(cx, |state, cx| state.set_readonly(false, cx));
            return;
        };
        std::mem::swap(&mut self.editor, &mut next.editor);
        std::mem::swap(&mut self.inline, &mut next.inline);
        std::mem::swap(&mut self.inline_ink, &mut next.inline_ink);
        std::mem::swap(&mut self.line_marks, &mut next.line_marks);
        std::mem::swap(&mut self.listeners, &mut next.subscriptions);
        self.parked = readonly.then_some(next);
        self.sync_marks = None;
        self.syntax_name = None;
        self.syntax_view = None;
        self.editor.update(cx, |state, cx| {
            state.set_soft_wrap(display.wrap, window, cx);
            state.set_line_number(display.line_numbers, window, cx);
            state.set_show_whitespaces(display.whitespace, window, cx);
            state.set_tab_size(
                TabSize {
                    tab_size: display.tab_width.into(),
                    hard_tabs: false,
                },
                cx,
            );
            state.set_selections(selections, cx);
            state.set_scroll_offset(scroll, cx);
            if focused {
                state.focus(window, cx);
            }
        });
        self.committed = self.editor.read(cx).text().clone();
        self.sync_syntax(display, window, cx);
    }

    fn sync_syntax(
        &mut self,
        display: TextPreferences,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let editable_syntax = self
            .doc
            .as_ref()
            .filter(|doc| !doc.lossy && !display_workspace::fast_view(doc))
            .map(structure::document_language_name);
        let language = structure::newline::language(editable_syntax);
        if self.editor.read(cx).language_name() != language {
            self.editor.update(cx, |state, cx| {
                state.set_smart_indent(language != structure::newline::PLAIN, window, cx);
                state.set_highlighter(language, cx);
            });
        }
        let name = editable_syntax.filter(|_| display.syntax_highlight);
        let tab_width = name
            .and_then(structure::LegacyDialect::for_filename)
            .filter(|dialect| dialect.uses_lexical_tab_width())
            .map(|_| display.tab_width);
        if self.syntax_name.as_deref() != name || self.syntax_tab_width != tab_width {
            self.syntax_name = name.map(Arc::from);
            self.syntax_tab_width = tab_width;
            let (factory, visible) = syntax::factory(self.syntax_name.clone(), display.tab_width);
            self.syntax_view = visible;
            self.editor
                .update(cx, |state, cx| state.set_highlighter_factory(factory, cx));
        }
    }

    fn readonly(&self) -> bool {
        self.frozen || self.desynced || self.doc.as_ref().is_none_or(|doc| doc.readonly)
    }

    fn dirty(&self, cx: &App) -> bool {
        self.desynced
            || self.doc.as_ref().is_some_and(|doc| doc.dirty)
            || !self.text_is_committed(cx)
    }

    fn text_is_committed(&self, cx: &App) -> bool {
        let current = self.editor.read(cx).text();
        delta::same_snapshot(current, &self.committed) || current == &self.committed
    }
}

#[derive(Clone)]
enum Replace {
    Open(Side, PathBuf),
    #[cfg(test)]
    OpenPair([PathBuf; 2]),
    Reload(Side, Option<usize>),
}

impl Replace {
    fn affects(&self, side: Side) -> bool {
        match self {
            Self::Open(s, _) | Self::Reload(s, _) => side == *s,
            #[cfg(test)]
            Self::OpenPair(_) => true,
        }
    }
}

#[derive(Clone)]
struct ReloadTarget {
    version: DocumentVersion,
    path: PathBuf,
}

struct ReloadInstall {
    span: (usize, usize, usize),
    endings: EditorEndings,
}

struct DiscardPane {
    side: Side,
    file: Option<FileBinding>,
    text: Rope,
}

struct DiscardRequest {
    action: Replace,
    panes: Vec<DiscardPane>,
    reload: Option<ReloadTarget>,
}

#[derive(Clone)]
enum Notice {
    Error(String),
    Info(String),
    Discard(Arc<DiscardRequest>),
    Trash(file_commands::TrashConfirmation),
}

#[derive(Clone, Copy)]
enum Busy {
    Picker,
    Reading,
    ChangingFormat,
    Saving,
    Merging,
    Replacing,
    EditingLines,
    Deleting,
}

struct WindowTextOptions {
    navigation_open: Cell<bool>,
    sync_scroll: Cell<bool>,
}

impl Default for WindowTextOptions {
    fn default() -> Self {
        Self {
            navigation_open: Cell::new(false),
            sync_scroll: Cell::new(true),
        }
    }
}

struct Workspace {
    state: Arc<AppState>,
    panes: Vec<Pane>,
    labels: [Option<String>; 3],
    active: Side,
    visible: bool,
    force_text: bool,
    search: SearchPanels,
    window_search: Rc<RefCell<WindowSearch>>,
    window_text_options: Rc<WindowTextOptions>,
    occurrences: MatchSelection,
    commands: TextCommands,
    bracket_job: Option<Task<()>>,
    change_job: Option<Task<()>>,
    group_motion: Option<group_motion::Pending>,
    mapped_selection: Option<std::rc::Rc<mapped_pointer::Gesture>>,
    text_drag: Option<line_commands::TextDrag>,
    structure: structure::Navigation,
    rules: CompareRules,
    diff: Option<(PairStamp, Arc<DiffResult>)>,
    merge: Option<MergeWorkspace>,
    selected: Option<usize>,
    selected_change_caret: Option<(Side, usize)>,
    toolbar_change: Option<usize>,
    pending: LatestDiff<ComparisonRevision>,
    wake: Option<Task<()>>,
    calculating: bool,
    strict_eol: bool,
    display: TextPreferences,
    overview: Option<CurrentOverview>,
    alignment: aligned_view::Alignment,
    editor_menu: Option<editor_menu::OpenMenu>,
    inline_key: Option<InlineKey>,
    line_marks_key: Option<LineMarksKey>,
    sync_marks_key: Option<(PairStamp, bool)>,
    frame_queued: bool,
    scroll_sync: ScrollSync,
    gutter: GutterGeometry,
    #[cfg(test)]
    test_gutter_bounds: OverviewBounds,
    #[cfg(test)]
    test_merge_gutter_bounds: [OverviewBounds; 2],
    #[cfg(test)]
    test_layout: ui::LayoutProbe,
    #[cfg(any(test, all(windows, feature = "windows-qa")))]
    scroll_cpu_sample: Option<std::time::Duration>,
    #[cfg(test)]
    test_menu_bounds: [OverviewBounds; 2],
    #[cfg(test)]
    test_pane_menus: [[OverviewBounds; 3]; 3],
    busy: Option<Busy>,
    notice: Option<Notice>,
    save_report: SaveReport,
    _subscriptions: Vec<Subscription>,
}

fn temporary_destination_message(path: &str) -> String {
    trf!(
        "所选位置属于临时解包目录。请在其他目录保存：{path}",
        "The selected file is inside a temporary archive directory. Choose a different folder: {path}"
    )
}

impl EventEmitter<PreferencesChanged> for Workspace {}
impl EventEmitter<workbench::OpenTabs> for Workspace {}
impl EventEmitter<workbench::TextInputsChanged> for Workspace {}
impl EventEmitter<workbench::ViewHex> for Workspace {}

impl Workspace {
    fn new(state: Arc<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_comparison(state, false, window, cx)
    }

    fn editor_surface(window: &mut Window, cx: &mut Context<Self>) -> EditorSurface {
        let mut subscriptions = Vec::new();
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .line_number(true)
                .language(structure::newline::PLAIN)
                .auto_close(false)
                .smart_indent(false);
            // The default guide path can overflow GPUI's vertex
            // limit for deep indentation. Comparison still has
            // the independent whitespace display option.
            state.set_indent_guides(false, window, cx);
            state.set_soft_wrap(false, window, cx);
            state.set_tab_size(
                TabSize {
                    tab_size: TextPreferences::default().tab_width.into(),
                    hard_tabs: false,
                },
                cx,
            );
            state.set_searchable(false, cx);
            state.set_readonly(true, cx);
            state
        });
        subscriptions.push(cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &InputEditsEvent, window, cx| {
                if let Some(side) = this.side_of_editor(editor.entity_id()) {
                    this.on_edits(side, event, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                    if let Some(side) = this.side_of_editor(editor.entity_id()) {
                        if matches!(event, InputEvent::Focus) {
                            if this.focused_editor(window, cx) == Some(side) {
                                this.activate_pane(side, cx);
                                this.warm_markdown_blocks(side, window, cx);
                            }
                        } else {
                            if this.alignment.pointer_owns_selection(side) {
                                this.finish_projected_pointer(window, cx);
                            }
                            this.reset_occurrences(Some(side));
                            this.structure.cancel_editor(editor.entity_id());
                            this.cancel_group_motion(editor.entity_id());
                        }
                    }
                }
            },
        ));
        subscriptions.push(cx.observe_in(&editor, window, |this, editor, window, cx| {
            if let Some(side) = this.side_of_editor(editor.entity_id()) {
                this.observe_selection(side, window, cx);
                this.observe_structure(side, cx);
                this.observe_group_motion(side, cx);
                this.observe_search_caret(side, window, cx);
            }
            this.queue_frame(window, cx);
        }));
        let inline = editor.update(cx, |state, cx| {
            state.create_range_decorations_collection(Vec::new(), cx)
        });
        let inline_ink = editor.update(cx, |state, cx| {
            state.create_decorations_collection(Vec::new(), cx)
        });
        let line_marks = editor.update(cx, |state, cx| {
            state.create_gutter_decorations_collection(Vec::new(), cx)
        });
        EditorSurface {
            editor,
            inline,
            inline_ink,
            line_marks,
            subscriptions,
        }
    }

    fn new_comparison(
        state: Arc<AppState>,
        merge: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.finish_projected_pointer(window, cx);
                this.cancel_text_drag(cx);
            }
        })];
        let panes = Side::STORAGE[..if merge { 3 } else { 2 }]
            .iter()
            .copied()
            .map(|_| {
                let surface = Self::editor_surface(window, cx);
                let EditorSurface {
                    editor,
                    inline,
                    inline_ink,
                    line_marks,
                    subscriptions: listeners,
                } = surface;
                Pane {
                    parked: None,
                    listeners,
                    editor,
                    inline,
                    inline_ink,
                    line_marks,
                    sync_marks: None,
                    overview_bounds: Default::default(),
                    measured_scroll_width: None,
                    doc: None,
                    syntax_name: None,
                    syntax_tab_width: None,
                    syntax_view: None,
                    decoder: 0,
                    committed: Rope::from(""),
                    has_native_history: false,
                    #[cfg(windows)]
                    bidi_byte: None,
                    reloaded_from: None,
                    selections: Default::default(),
                    tab_focus: Default::default(),
                    cursors: Default::default(),
                    caret: (1, 1),
                    edit_endings: EditEndings::default(),
                    composition: Default::default(),
                    late_ime_base: None,
                    frozen: false,
                    desynced: false,
                }
            })
            .collect();
        Self {
            state,
            panes,
            labels: [None, None, None],
            active: if merge { Side::Result } else { Side::Left },
            visible: true,
            force_text: false,
            search: SearchPanels::default(),
            window_search: Default::default(),
            window_text_options: Default::default(),
            occurrences: MatchSelection::default(),
            commands: TextCommands::default(),
            bracket_job: None,
            change_job: None,
            group_motion: None,
            mapped_selection: None,
            text_drag: None,
            structure: Default::default(),
            rules: CompareRules::default(),
            diff: None,
            merge: merge.then(MergeWorkspace::default),
            selected: None,
            selected_change_caret: None,
            toolbar_change: None,
            pending: LatestDiff::default(),
            wake: None,
            calculating: false,
            strict_eol: false,
            display: TextPreferences::default(),
            overview: None,
            alignment: aligned_view::Alignment::default(),
            editor_menu: None,
            inline_key: None,
            line_marks_key: None,
            sync_marks_key: None,
            frame_queued: false,
            scroll_sync: ScrollSync::default(),
            gutter: GutterGeometry::default(),
            #[cfg(test)]
            test_gutter_bounds: Default::default(),
            #[cfg(test)]
            test_merge_gutter_bounds: Default::default(),
            #[cfg(test)]
            test_layout: Default::default(),
            #[cfg(any(test, all(windows, feature = "windows-qa")))]
            scroll_cpu_sample: None,
            #[cfg(test)]
            test_menu_bounds: Default::default(),
            #[cfg(test)]
            test_pane_menus: Default::default(),
            busy: None,
            notice: None,
            save_report: SaveReport::default(),
            _subscriptions: subscriptions,
        }
    }

    fn pane(&self, side: Side) -> &Pane {
        &self.panes[side.index()]
    }

    fn pane_encodings(&self) -> Vec<Option<String>> {
        self.sides()
            .iter()
            .map(|&side| {
                let index = self.pane(side).decoder;
                (index != 0).then(|| DECODERS[index].to_owned())
            })
            .collect()
    }

    fn sides(&self) -> &'static [Side] {
        if self.merge.is_some() {
            &Side::MERGE
        } else {
            &Side::ALL
        }
    }

    fn side_of_editor(&self, editor: EntityId) -> Option<Side> {
        self.sides()
            .iter()
            .copied()
            .find(|&side| self.pane(side).editor.entity_id() == editor)
    }

    fn set_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.notice = Some(notice);
        cx.notify();
    }

    fn fail(&mut self, error: impl ToString, cx: &mut Context<Self>) {
        self.set_notice(Notice::Error(error.to_string()), cx);
    }

    fn has_unsaved(&self, cx: &App) -> bool {
        self.panes.iter().any(|pane| pane.dirty(cx))
    }

    fn navigation_open(&self) -> bool {
        self.window_text_options.navigation_open.get()
    }

    fn sync_scroll(&self) -> bool {
        self.window_text_options.sync_scroll.get()
    }

    fn set_visible(&mut self, visible: bool, cx: &mut App) {
        if self.visible != visible {
            self.visible = visible;
            self.scroll_sync.rebase_after_layout();
            if !visible {
                self.cancel_pending_replacement();
                self.commands.trash_preview.cancel();
                if self.change_job.take().is_some() {
                    self.busy = None;
                }
                self.alignment.cancel_scroll_input();
                self.alignment.clear_pointer();
                self.mapped_selection = None;
                self.text_drag = None;
                self.alignment.invalidate_frames();
                self.editor_menu = None;
                self.commands.dismiss_goto();
                self.cancel_search_navigation(cx);
                self.reset_occurrences(None);
                self.structure.clear(cx);
                self.group_motion = None;
            }
        }
    }

    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        if !self.visible {
            return;
        }
        if let Some(confirmation) = self.file_confirmation() {
            confirmation.cancel.focus(window, cx);
            return;
        }
        if let Some(focus) = self.commands.patch_focus() {
            focus.focus(window, cx);
            return;
        }
        let pane = self.pane(self.active);
        if pane.doc.is_some() {
            pane.editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        }
    }

    fn install_pair(
        &mut self,
        [left, right]: [DocView; 2],
        [left_decoder, right_decoder]: [usize; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.install(Side::Left, left, left_decoder, None, window, cx);
        self.install(Side::Right, right, right_decoder, None, window, cx);
        self.active = Side::Left;
        self.refresh_diff(true, window, cx);
    }

    fn release_documents(&mut self, cx: &mut Context<Self>) {
        self.suspend_window_search(cx);
        self.reset_occurrences(None);
        let detached: Vec<_> = self
            .panes
            .iter_mut()
            .filter_map(|pane| pane.doc.take())
            .filter_map(|doc| self.state.detach_document(doc.doc_id))
            .collect();
        cx.background_spawn(async move { drop(detached) }).detach();
    }

    fn pick(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Picker);
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("打开要比较的文本文件", "Open a text file to compare").into()),
        };
        let paths = crate::path_picker::pick_paths(options, None, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = paths.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(Some(mut paths)) => {
                        if let Some(path) = paths.pop() {
                            this.open_input(side, path, window, cx);
                        }
                    }
                    Err(error) => this.fail(error, cx),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_input(
        &mut self,
        side: Side,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        if self
            .pane(side)
            .doc
            .as_ref()
            .is_some_and(|doc| doc.has_backing_file && Path::new(&doc.path) == path)
        {
            self.recompare(window, cx);
            return;
        }
        let is_image = ccmp_service::raster::is_image_path;
        let image_pair = is_image(&path) && self.auto_pair_companion(side).is_some_and(is_image);
        if image_pair
            || (self.has_uncommitted_comparison(window, cx)
                && self.sides().iter().all(|&other| {
                    other == side
                        || self
                            .pane(other)
                            .doc
                            .as_ref()
                            .is_some_and(|doc| doc.has_backing_file)
                }))
        {
            self.open_changed_comparison(
                side,
                workbench::TextInputChange::Replace {
                    path,
                    detected: image_pair.then_some(workbench::OpenMode::Image),
                },
                cx,
            );
        } else {
            self.request_replace(Replace::Open(side, path), window, cx);
        }
    }

    fn auto_pair_companion(&self, side: Side) -> Option<&Path> {
        if self.force_text || self.merge.is_some() {
            return None;
        }
        self.pane(side.other())
            .doc
            .as_ref()
            .filter(|doc| doc.has_backing_file)
            .map(|doc| Path::new(&doc.path))
    }

    fn recompare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible
            && self.commands.patch_focus().is_none()
            && self.busy.is_none()
            && self
                .comparison_revision()
                .is_some_and(|revision| !self.pending.running_current(revision))
            && self.editors_committed(window, cx)
        {
            // Compare the current snapshots without reopening any input.
            self.refresh_diff(true, window, cx);
        }
    }

    fn open_changed_comparison(
        &mut self,
        side: Side,
        change: workbench::TextInputChange,
        cx: &mut Context<Self>,
    ) {
        match workbench::OpenRequest::for_text_change(self, side, change) {
            Ok(request) => cx.emit(workbench::OpenTabs(vec![request])),
            Err(error) => self.fail(error, cx),
        }
    }

    fn has_uncommitted_comparison(&self, window: &mut Window, cx: &mut App) -> bool {
        self.has_unsaved(cx)
            || self
                .sides()
                .iter()
                .any(|&side| geometry::composing(&self.pane(side).editor, window, cx))
    }

    fn request_replace(&mut self, action: Replace, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Replace::Reload(side, None) = &action
            && !self.can_reload(*side)
        {
            return;
        }
        if self.replace_has_composition(&action, window, cx) {
            return;
        }
        let reload = if let Replace::Reload(side, _) = &action {
            match self.reload_target(*side) {
                Ok(target) => Some(target),
                Err(error) => return self.fail(error, cx),
            }
        } else {
            None
        };
        if self
            .sides()
            .iter()
            .copied()
            .any(|side| action.affects(side) && self.pane(side).dirty(cx))
        {
            let panes = self
                .sides()
                .iter()
                .copied()
                .filter(|&side| action.affects(side))
                .map(|side| {
                    let pane = self.pane(side);
                    DiscardPane {
                        side,
                        file: pane.doc.as_ref().map(FileBinding::from),
                        text: pane.editor.read(cx).text().clone(),
                    }
                })
                .collect();
            self.show_file_confirmation(
                Notice::Discard(Arc::new(DiscardRequest {
                    action,
                    panes,
                    reload,
                })),
                window,
                cx,
            );
        } else {
            self.replace(action, reload, window, cx);
        }
    }

    fn replace_has_composition(
        &mut self,
        action: &Replace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let composing = self.sides().iter().any(|&side| {
            action.affects(side) && geometry::composing(&self.pane(side).editor, window, cx)
        });
        if composing {
            self.fail(
                tr!(
                    "请先完成输入法组字，再试一次。",
                    "Finish composing text and try again."
                ),
                cx,
            );
        }
        composing
    }

    fn confirm_replace(
        &mut self,
        request: &Arc<DiscardRequest>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some()
            || !matches!(&self.notice, Some(Notice::Discard(current)) if Arc::ptr_eq(current, request))
            || self.replace_has_composition(&request.action, window, cx)
        {
            return;
        }
        for snapshot in &request.panes {
            let pane = self.pane(snapshot.side);
            let file_matches = match (&snapshot.file, &pane.doc) {
                (Some(file), Some(doc)) => file.matches(doc),
                (None, None) => true,
                _ => false,
            };
            // The editor can already contain an edit whose event is still queued.
            if !file_matches || !delta::same_snapshot(&snapshot.text, pane.editor.read(cx).text()) {
                return self.fail(
                    tr!(
                        "确认提示出现后，文档又有变化。编辑已保留，请重新发起操作。",
                        "The document changed after the prompt opened. Your edits were kept. Try the operation again."
                    ),
                    cx,
                );
            }
        }
        self.replace(request.action.clone(), request.reload.clone(), window, cx);
    }

    fn reload_target(&self, side: Side) -> Result<ReloadTarget, String> {
        let pane = self.pane(side);
        let meta = pane
            .doc
            .as_ref()
            .ok_or(tr!("没有可重新载入的文件。", "There is no file to reload."))?;
        self.state.with_doc(meta.doc_id, |doc| {
            // A desynced pane already requires confirmation against its local
            // buffer. Bind the disk read to the service's version separately.
            if (!pane.desynced && doc.version != meta.version)
                || doc.path.to_string_lossy() != meta.path
            {
                return Err(tr!("文档或路径已更改。", "The document or path changed.").into());
            }
            Ok(ReloadTarget {
                version: DocumentVersion {
                    id: doc.id,
                    version: doc.version,
                },
                path: doc.path.clone(),
            })
        })
    }

    fn can_reload(&self, side: Side) -> bool {
        self.busy.is_none()
            && self
                .pane(side)
                .doc
                .as_ref()
                .is_some_and(|doc| doc.has_backing_file && !doc.protected)
    }

    fn access_for_selected_path(&self, path: &Path) -> Result<InputAccess, String> {
        for &side in self.sides() {
            if let Some(meta) = &self.pane(side).doc
                && meta.has_backing_file
                && Path::new(&meta.path) == path
            {
                return self.state.with_doc(meta.doc_id, |doc| {
                    if doc.path != path {
                        return Err(tr!("文件路径已更改。", "The file path has changed.").into());
                    }
                    Ok(InputAccess::from_document(doc))
                });
            }
        }
        Ok(InputAccess::default())
    }

    fn replace(
        &mut self,
        action: Replace,
        reload: Option<ReloadTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let access = match &action {
            Replace::Open(_, path) => match self.access_for_selected_path(path) {
                Ok(access) => access,
                Err(error) => return self.fail(error, cx),
            },
            _ => InputAccess::default(),
        };
        self.notice = None;
        self.busy = Some(Busy::Reading);
        for &side in self.sides() {
            if action.affects(side) {
                let pane = &mut self.panes[side.index()];
                pane.frozen = true;
                pane.sync_access(self.display, window, cx);
            }
        }
        let state = self.state.clone();
        let force_text = self.force_text;
        let decoders =
            Side::STORAGE.map(|side| self.panes.get(side.index()).map_or(0, |pane| pane.decoder));
        let new_decoder = match &action {
            Replace::Open(side, _) if self.pane(*side).doc.is_none() => decoders[side.index()],
            _ => 0,
        };
        let new_input = matches!(action, Replace::Open(..));
        let decoder_changed = matches!(action, Replace::Reload(side, Some(index)) if self.pane(side).decoder != index);
        let binary_fallback = match &action {
            Replace::Open(side, path) if self.auto_pair_companion(*side).is_some() => {
                Some((*side, path.clone()))
            }
            _ => None,
        };
        let previous = match &action {
            Replace::Reload(side, None) => Some(self.pane(*side).editor.read(cx).text().clone()),
            _ => None,
        };
        let work = cx.background_spawn(async move {
            let label = |index: usize| Some(DECODERS[index].to_owned());
            match action {
                Replace::Open(side, path) => {
                    let mut access = access;
                    if access.lease.is_none() {
                        access.lease = state.folders.lease_for_file(&path)?;
                    }
                    let decoder = new_decoder;
                    let [view] = register_files(
                        &state,
                        [path.as_path()],
                        LoadTextOptions {
                            encodings: &[label(decoder)],
                            access: &[access],
                            force_text,
                            ..Default::default()
                        },
                        None,
                    )?;
                    Ok::<_, String>(vec![(side, view, decoder, None)])
                }
                #[cfg(test)]
                Replace::OpenPair(paths) => {
                    let encodings = Side::ALL.map(|side| label(decoders[side.index()]));
                    let [left, right] = register_files(
                        &state,
                        paths.each_ref().map(PathBuf::as_path),
                        LoadTextOptions {
                            encodings: &encodings,
                            ..Default::default()
                        },
                        None,
                    )?;
                    Ok(vec![
                        (Side::Left, left, decoders[0], None),
                        (Side::Right, right, decoders[1], None),
                    ])
                }
                Replace::Reload(side, decoder) => {
                    let target = reload
                        .ok_or(tr!("没有可重新载入的文件。", "There is no file to reload."))?;
                    let view = state.reload_version(
                        target.version,
                        &target.path,
                        decoder.and_then(label),
                    )?;
                    let install = previous.map(|text| {
                        let span = delta::reload_span(&text, &view.text);
                        let endings = if view.meta.mixed_eol {
                            state
                                .with_doc(view.meta.doc_id, |doc| {
                                    Ok(if doc.version == view.meta.version {
                                        EditorEndings::after_reload(doc)
                                    } else {
                                        EditorEndings::default()
                                    })
                                })
                                .unwrap_or_default()
                        } else {
                            EditorEndings::default()
                        };
                        ReloadInstall { span, endings }
                    });
                    Ok(vec![(
                        side,
                        view,
                        decoder.unwrap_or(decoders[side.index()]),
                        install,
                    )])
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                for pane in &mut this.panes {
                    pane.frozen = false;
                    pane.sync_access(this.display, window, cx);
                }
                match result {
                    Ok(views) => {
                        let focus = views[0].0;
                        for (side, view, decoder, reload) in views {
                            this.install(side, view, decoder, reload, window, cx);
                            if new_input {
                                this.labels[side.index()] = None;
                            }
                        }
                        if new_input {
                            this.rules.points = Arc::from([]);
                        }
                        if new_input || decoder_changed {
                            cx.emit(workbench::TextInputsChanged);
                        }
                        this.active = focus;
                        this.focus_active(window, cx);
                        this.scroll_sync.rebase_after_layout();
                        this.refresh_diff(true, window, cx);
                    }
                    Err(error) => {
                        if let Some((side, path)) = binary_fallback
                            && error.starts_with("binary-input:")
                        {
                            this.open_changed_comparison(
                                side,
                                workbench::TextInputChange::Replace {
                                    path,
                                    detected: Some(workbench::OpenMode::Hex),
                                },
                                cx,
                            );
                        } else {
                            this.fail(error, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install(
        &mut self,
        side: Side,
        view: DocView,
        decoder: usize,
        reload: Option<ReloadInstall>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if reload.is_none() && self.wants_text_projection() {
            self.alignment.reset_scroll();
        }
        let pane = &mut self.panes[side.index()];
        pane.parked = None;
        let DocView { meta, text } = view;
        #[cfg(windows)]
        {
            pane.bidi_byte = bidi_presence::first(&text);
        }
        self.structure.forget_editor(pane.editor.entity_id(), cx);
        if let Some(old) = pane.doc.replace(meta) {
            self.save_report.remove_document(old.doc_id);
            if Some(old.doc_id) != pane.doc.as_ref().map(|doc| doc.doc_id) {
                pane.tab_focus = Default::default();
                let detached = self.state.detach_document(old.doc_id);
                cx.background_spawn(async move { drop(detached) }).detach();
            }
        }
        pane.decoder = decoder;
        pane.composition.clear();
        pane.late_ime_base = None;
        pane.desynced = false;
        let span = reload.as_ref().map(|reload| reload.span);
        let changed =
            span.filter(|&(start, old_end, new_end)| start != old_end || start != new_end);
        pane.reloaded_from = changed.map(|_| pane.editor.read(cx).text().clone());
        pane.edit_endings = reload.map_or_else(EditEndings::default, |reload| {
            EditEndings::after_reload(reload.endings)
        });
        let readonly = pane.readonly();
        let (committed, mapped) = pane.editor.update(cx, |state, cx| {
            let mut mapped = None;
            if let Some((start, old_end, new_end)) = changed {
                let scroll = state.scroll_offset();
                let selection = state.selected_range();
                let reversed = state.is_selection_reversed();
                let utf16 =
                    state.text().byte_to_utf16_idx(start)..state.text().byte_to_utf16_idx(old_end);
                // Isolate the disk reload from nearby typing and keep its original selection for undo.
                state.set_selected_range_with_direction(selection.clone(), reversed, cx);
                state.set_readonly(false, cx);
                state.replace_text_in_range(Some(utf16), &text[start..new_end], window, cx);
                let stock_caret = state.cursor();
                let range = delta::reload_selection(selection, (start, old_end, new_end));
                state.set_selected_range_with_direction(range.clone(), reversed, cx);
                state.set_scroll_offset(scroll, cx);
                mapped = Some((stock_caret, range, reversed));
            } else if span.is_none() {
                state.set_value(text, window, cx);
            }
            state.set_readonly(readonly, cx);
            (state.text().clone(), mapped)
        });
        pane.has_native_history = span.is_some() && (pane.has_native_history || changed.is_some());
        pane.committed = committed;
        if let Some(before) = pane.reloaded_from.as_ref() {
            pane.selections.text_changed(before, pane.editor.read(cx));
            if let Some((stock, range, reversed)) = mapped {
                pane.selections.remember_edit_selection(
                    before.clone(),
                    pane.committed.clone(),
                    stock,
                    range,
                    reversed,
                    cx,
                );
            }
        } else if span.is_none() {
            pane.selections.reset(pane.editor.read(cx));
        }
        if changed.is_some() || span.is_none() {
            pane.cursors = Default::default();
        }
        pane.update_caret(cx);
        pane.sync_syntax(self.display, window, cx);
        self.search_document_changed(Some(side), window, cx);
        self.warm_markdown_blocks(side, window, cx);
    }

    fn on_edits(
        &mut self,
        side: Side,
        event: &InputEditsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.panes[side.index()];
        let Some((_, last)) = event.edits().last() else {
            return;
        };
        pane.has_native_history = true;
        if let Some(before) = pane.reloaded_from.take()
            && delta::same_snapshot(&pane.committed, last)
        {
            // The version-checked disk load already installed these bytes.
            // Keep native undo ordering without sending the load as a new edit.
            pane.selections
                .track_edit_order(&before, &[], Some(event), None);
            return;
        }
        // A command can install the mapped cursors on the new rope before
        // GPUI delivers the edit event. Keep that exact snapshot.
        if pane
            .cursors
            .projected_others(pane.editor.read(cx))
            .is_none()
        {
            pane.cursors.forget_projection();
        }
        let editor = pane.editor.entity_id();
        let before = pane.doc.as_ref().map(ccmp_service::DocumentVersion::from);
        let late = pane.late_ime_base.take();
        let edits = delta::edits(&pane.committed, event, late);
        let Some(after) = self.accept_edits(
            side,
            last,
            edits,
            late.is_none().then_some(event),
            window,
            cx,
        ) else {
            return;
        };
        if let Some(before) = before.filter(|_| late.is_none()) {
            self.structure
                .edited_event(editor, before, after, event.edits(), cx);
        } else {
            self.structure.forget_editor(editor, cx);
        }
        self.warm_markdown_blocks(side, window, cx);
    }

    fn accept_edits(
        &mut self,
        side: Side,
        snapshot: &Rope,
        edits: Result<Vec<Utf8Edit>, String>,
        event: Option<&InputEditsEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ccmp_service::DocumentVersion> {
        let pane = &mut self.panes[side.index()];
        let Some(revision) = pane.doc.as_ref().map(ccmp_service::DocumentVersion::from) else {
            return None;
        };
        if pane.desynced {
            return None;
        }
        let result = edits.and_then(|edits| {
            let copy = if edits.is_empty() {
                None
            } else {
                pane.edit_endings.staged_copy.take()
            };
            let result = pane.commit_to_service(&self.state, revision, &edits, copy.as_deref())?;
            if result.applied && !edits.is_empty() {
                #[cfg(windows)]
                {
                    pane.bidi_byte = bidi_presence::update(pane.bidi_byte, &edits, snapshot);
                }
                pane.selections
                    .track_edit_order(&pane.committed, &edits, event, copy);
            }
            Ok(result)
        });
        let (changed, after) = match result {
            Ok(result) if result.applied => {
                let before = std::mem::replace(&mut pane.committed, snapshot.clone());
                let doc = pane.doc.as_mut().expect("accepted document");
                let changed = doc.version != result.version;
                let was_fast = display_workspace::fast_view(doc);
                doc.version = result.version;
                doc.dirty = result.dirty;
                doc.line_count = result.line_count;
                doc.byte_length = result.byte_length;
                if let Some(format) = result.ending_format {
                    doc.eol = format.eol.as_str().to_owned();
                    doc.mixed_eol = format.mixed_eol;
                }
                let after = changed.then(|| ccmp_service::DocumentVersion::from(&*doc));
                if was_fast != display_workspace::fast_view(doc) {
                    pane.sync_syntax(self.display, window, cx);
                }
                if changed {
                    pane.selections.text_changed(&before, pane.editor.read(cx));
                }
                (changed, after)
            }
            result => {
                pane.desynced = true;
                pane.editor
                    .update(cx, |state, cx| state.set_readonly(true, cx));
                self.structure.forget_editor(pane.editor.entity_id(), cx);
                let why = result.err().unwrap_or_else(|| {
                    tr!(
                        "文档版本已失效",
                        "The document version is no longer current"
                    )
                    .into()
                });
                self.save_report.saved = 0;
                self.record_save_issue(side, SaveProblem::Recovery(why));
                cx.notify();
                (true, None)
            }
        };
        if changed {
            if matches!(self.notice, Some(Notice::Info(_))) {
                self.notice = None;
            }
            self.refresh_diff(false, window, cx);
            self.search_document_changed(Some(side), window, cx);
        }
        after
    }

    /// Runs after the editor's event queue, so a different unmarked snapshot
    /// here is retained IME text rather than an edit still awaiting delivery.
    fn settle_editor(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let pane = &mut self.panes[side.index()];
        if pane.doc.is_none() || pane.frozen || pane.desynced {
            return false;
        }
        if geometry::composing(&pane.editor, window, cx) {
            return true;
        }
        let current = pane.editor.read(cx).text();
        if !delta::same_snapshot(current, &pane.committed) {
            let snapshot = current.clone();
            let edit = delta::snapshot_edit(&pane.committed, &snapshot);
            if let Some(edit) = edit {
                pane.late_ime_base.get_or_insert(pane.committed.len());
                let editor = pane.editor.entity_id();
                if self
                    .accept_edits(side, &snapshot, Ok(vec![edit]), None, window, cx)
                    .is_some()
                {
                    self.structure.forget_editor(editor, cx);
                }
            } else {
                self.accept_edits(side, &snapshot, Ok(Vec::new()), None, window, cx);
            }
        }
        false
    }

    fn revision(&self) -> Option<PairStamp> {
        if self.merge.is_some() || self.panes.iter().any(|pane| pane.desynced) {
            return None;
        }
        let left = self.panes[0].doc.as_ref()?;
        let right = self.panes[1].doc.as_ref()?;
        Some(PairStamp {
            docs: PairRevision {
                ids: [left.doc_id, right.doc_id],
                versions: [left.version, right.version],
                compare_eol: self.strict_eol,
            },
            rules: self.rules.generation,
        })
    }

    fn comparison_revision(&self) -> Option<ComparisonRevision> {
        if self.merge.is_some() {
            self.merge_revision().map(ComparisonRevision::Merge)
        } else {
            self.revision().map(ComparisonRevision::Pair)
        }
    }

    fn can_recompare(&self) -> bool {
        self.visible && self.busy.is_none() && self.comparison_revision().is_some()
    }

    fn refresh_diff(&mut self, immediate: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_inline(cx);
        self.clear_line_marks(cx);
        if self.sync_marks_key.is_some() || !self.rules.points.is_empty() {
            self.queue_frame(window, cx);
        }
        self.overview = None;
        if self.wants_text_projection() || self.alignment.result.is_some() {
            if self.alignment.has_projected_scroll() {
                self.scroll_sync.rebase_after_layout();
            }
            self.alignment.invalidate();
        }
        self.diff = None;
        if let Some(merge) = &mut self.merge {
            merge.diff = None;
            merge.conflict_indices.clear();
        }
        self.selected = None;
        self.selected_change_caret = None;
        self.commands.reset_navigation();
        self.clear_bands();
        self.calculating = false;
        if let Some(revision) = self.comparison_revision() {
            self.calculating = true;
            let now = cx.background_executor().now();
            if immediate {
                self.pending.submit_now(revision, now);
            } else {
                self.pending.submit(revision, now);
            }
        } else {
            self.pending.invalidate();
        }
        self.drive_diff(window, cx);
        cx.notify();
    }

    fn drive_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wake = None;
        let now = cx.background_executor().now();
        let Some(delay) = self.pending.ready_in(now) else {
            return;
        };
        if !delay.is_zero() {
            let timer = cx.background_executor().timer(delay);
            self.wake = Some(cx.spawn_in(window, async move |this, cx| {
                timer.await;
                let _ = this.update_in(cx, |this, window, cx| this.drive_diff(window, cx));
            }));
            return;
        }
        let Some(request) = self.pending.take_ready(now) else {
            return;
        };
        let state = self.state.clone();
        let rules = self.rules.clone();
        let line_counts = self.line_counts();
        let plan_alignment = self.plan_alignment_with_diff();
        let work = cx.background_spawn(async move {
            match request.revision {
                ComparisonRevision::Pair(revision) => compare_pair(
                    &state,
                    revision.docs.ids,
                    Some(revision.docs.versions),
                    PairOptions {
                        compare_eol: revision.docs.compare_eol,
                        ignore_blank_lines: rules.ignore_blank,
                        text_filters: &rules.filters,
                        sync_points: &rules.points,
                    },
                )
                .map(|diff| {
                    let overview = Overview::pair(&diff.chunks, line_counts);
                    let rows = plan_alignment
                        .and_then(|detail| aligned_view::pair_rows(&diff, line_counts, detail));
                    ComparisonDiff::Pair(diff, overview, rows)
                }),
                ComparisonRevision::Merge(revision) => compare_triple(
                    &state,
                    revision.ids,
                    Some(revision.versions),
                    revision.compare_eol,
                )
                .map(|mut diff| {
                    diff.chunks.retain(|chunk| chunk.kind != "equal");
                    let conflicts = diff
                        .chunks
                        .iter()
                        .enumerate()
                        .filter_map(|(index, chunk)| (chunk.kind == "conflict").then_some(index))
                        .collect();
                    let overview = Overview::merge(&diff, line_counts);
                    let rows = plan_alignment
                        .and_then(|detail| aligned_view::merge_rows(&diff, line_counts, detail));
                    ComparisonDiff::Merge(diff, conflicts, overview, rows)
                }),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let current = this.comparison_revision();
                if this.pending.finish(request, current) {
                    this.calculating = false;
                    match (request.revision, result) {
                        (
                            ComparisonRevision::Pair(revision),
                            Ok(ComparisonDiff::Pair(diff, overview, rows)),
                        ) => {
                            this.diff = Some((revision, Arc::new(diff)));
                            this.overview = Some((request.revision, Arc::new(overview)));
                            if let Some(detail) = plan_alignment {
                                this.install_alignment_rows(request.revision, rows, detail);
                            }
                            this.queue_frame(window, cx);
                        }
                        (
                            ComparisonRevision::Merge(revision),
                            Ok(ComparisonDiff::Merge(diff, conflicts, overview, rows)),
                        ) => {
                            let merge = this.merge.as_mut().expect("merge workspace");
                            merge.diff = Some((revision, Arc::new(diff)));
                            merge.conflict_indices = conflicts;
                            this.overview = Some((request.revision, Arc::new(overview)));
                            if let Some(detail) = plan_alignment {
                                this.install_alignment_rows(request.revision, rows, detail);
                            }
                            this.queue_frame(window, cx);
                        }
                        (_, Err(error)) => this.fail(error, cx),
                        _ => unreachable!(),
                    }
                    this.prepare_alignment_plan(window, cx);
                    cx.notify();
                }
                this.drive_diff(window, cx);
            });
        })
        .detach();
    }

    fn line_counts(&self) -> [usize; 3] {
        Side::STORAGE.map(|side| {
            self.panes
                .get(side.index())
                .and_then(|pane| pane.doc.as_ref())
                .map_or(0, |doc| doc.line_count as usize)
        })
    }

    fn save(
        &mut self,
        side: Side,
        save_as: bool,
        utf8: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        if !save_as {
            self.write(side, None, false, window, cx);
            return;
        }
        let pane = self.pane(side);
        let Some(doc) = pane.doc.as_ref() else { return };
        if geometry::composing(&pane.editor, window, cx)
            || (!pane.desynced && !pane.text_is_committed(cx))
        {
            self.fail(
                tr!(
                    "请先结束输入法组合，或复制尚未同步的编辑内容。",
                    "Finish composing text or copy the edits that have not synced."
                ),
                cx,
            );
            return;
        }
        let suggested = if doc.protected {
            self.panes
                .iter()
                .filter_map(|pane| pane.doc.as_ref())
                .find(|other| other.has_backing_file && !other.protected)
        } else {
            Some(doc)
        };
        let parent = suggested
            .and_then(|source| Path::new(&source.path).parent())
            .filter(|path| !path.as_os_str().is_empty())
            .and_then(|path| path.canonicalize().ok())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let picker = cx.prompt_for_new_path(&parent, Some(&doc.name));
        self.busy = Some(Busy::Picker);
        cx.spawn_in(window, async move |this, cx| {
            let result = picker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(Ok(Some(path))) => this.write(side, Some(path), utf8, window, cx),
                    Ok(Err(error)) => this.fail(error, cx),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn write(
        &mut self,
        side: Side,
        path: Option<PathBuf>,
        utf8: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pane(side).desynced
            && let Some(path) = path
        {
            self.write_recovered_copy(side, path, window, cx);
            return;
        }
        self.write_targets([(side, path, utf8, None)], window, cx);
    }

    fn write_recovered_copy(
        &mut self,
        side: Side,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        let Some(doc) = &pane.doc else { return };
        if self.busy.is_some() || !pane.desynced || geometry::composing(&pane.editor, window, cx) {
            return;
        }
        let id = doc.doc_id;
        let snapshot = pane.editor.read(cx).text().clone();
        let worker_text = snapshot.clone();
        let state = self.state.clone();
        self.busy = Some(Busy::Saving);
        self.notice = None;
        let work = cx.background_spawn(async move {
            state.save_recovered_copy(id, path, &worker_text.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(meta) => {
                        this.log_result_saved(side, &meta);
                        this.save_report.remove_document(id);
                        this.save_report.saved = 1;
                        let pane = &mut this.panes[side.index()];
                        pane.doc = Some(meta);
                        pane.desynced = false;
                        #[cfg(windows)]
                        {
                            pane.bidi_byte = bidi_presence::in_rope(&snapshot);
                        }
                        pane.committed = snapshot;
                        pane.selections.reset(pane.editor.read(cx));
                        pane.decoder = 1;
                        pane.late_ime_base = None;
                        pane.edit_endings = EditEndings::default();
                        pane.sync_access(this.display, window, cx);
                        pane.sync_syntax(this.display, window, cx);
                        this.labels[side.index()] = None;
                        this.search_document_changed(Some(side), window, cx);
                        this.refresh_diff(true, window, cx);
                        cx.emit(workbench::TextInputsChanged);
                        if this.save_report.issues.is_empty() {
                            this.set_notice(
                                Notice::Info(
                                    tr!("已恢复为 UTF-8 副本。", "Recovered to a UTF-8 copy.")
                                        .into(),
                                ),
                                cx,
                            );
                        }
                        cx.notify();
                    }
                    Err(error) => {
                        let reason = match error {
                            SaveError::Io { message } => message,
                            SaveError::TemporaryDestination { path, .. } => {
                                temporary_destination_message(&path)
                            }
                            SaveError::ExternalChange { path }
                            | SaveError::DestinationChange { path, .. } => trf!(
                                "目标在写入前已变化：{path}",
                                "The destination changed before writing: {path}"
                            ),
                            _ => tr!(
                                "请选择其他文件作为恢复副本。",
                                "Choose another destination for the recovery copy."
                            )
                            .into(),
                        };
                        this.show_save_issues(0, [(side, SaveProblem::Recovery(reason))], cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.visible {
            return false;
        }
        let targets: Vec<_> = self
            .sides()
            .iter()
            .copied()
            .filter(|&side| self.pane(side).dirty(cx))
            .map(|side| (side, None, false, None))
            .collect();
        self.write_targets(targets, window, cx)
    }

    fn write_targets(
        &mut self,
        targets: impl IntoIterator<Item = (Side, Option<PathBuf>, bool, Option<u64>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy.is_some() {
            return false;
        }
        let mut writes = Vec::new();
        let mut issues = Vec::new();
        for (side, path, utf8, expected) in targets {
            let pane = self.pane(side);
            let Some(doc) = pane.doc.as_ref() else {
                continue;
            };
            if pane.desynced {
                issues.push((side, SaveProblem::Recovery(String::new())));
                continue;
            }
            if geometry::composing(&pane.editor, window, cx) || !pane.text_is_committed(cx) {
                issues.push((
                    side,
                    SaveProblem::Message(
                        tr!(
                            "请先完成正在输入的文本，再保存这一栏。",
                            "Finish composing text before saving this pane."
                        )
                        .into(),
                    ),
                ));
                continue;
            }
            if path.is_none() && doc.readonly {
                issues.push((side, SaveProblem::Write(SaveError::ReadOnly)));
                continue;
            }
            let version = expected.unwrap_or(doc.version);
            match self.state.capture_save(doc.doc_id, Some(version)) {
                Ok(snapshot) => writes.push((side, doc.doc_id, path, utf8, snapshot)),
                Err(error) => issues.push((side, SaveProblem::Message(error))),
            }
        }
        if writes.is_empty() {
            if !issues.is_empty() {
                self.show_save_issues(0, issues, cx);
            }
            return false;
        }
        self.notice = None;
        self.busy = Some(Busy::Saving);
        let state = self.state.clone();
        let work = cx.background_spawn(async move {
            let mut results = Vec::with_capacity(writes.len());
            for (side, id, path, utf8, snapshot) in writes {
                let result = state.save_captured(snapshot, path, utf8);
                results.push((side, id, utf8, result));
            }
            results
        });
        cx.spawn_in(window, async move |this, cx| {
            let results = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                let mut changed_since_snapshot = false;
                let mut changed_inputs = false;
                let mut saved_count = 0;
                for (side, id, utf8, result) in results {
                    match result {
                        Ok(saved) => {
                            saved_count += 1;
                            // The UI may have received another edit while the
                            // result was queued. Read the current metadata, not
                            // just the metadata returned by the save worker.
                            let current = this
                                .state
                                .with_doc(id, |doc| Ok(doc.meta()))
                                .unwrap_or(saved);
                            changed_since_snapshot |= current.dirty;
                            this.log_result_saved(side, &current);
                            let pane = &mut this.panes[side.index()];
                            if !pane.desynced {
                                this.save_report.remove_document(id);
                            }
                            let path_changed = pane
                                .doc
                                .as_ref()
                                .is_some_and(|old| old.path != current.path);
                            if path_changed {
                                changed_inputs = true;
                                this.labels[side.index()] = None;
                            }
                            if utf8 {
                                pane.decoder = 1;
                            }
                            pane.doc = Some(current);
                            pane.sync_syntax(this.display, window, cx);
                            if path_changed {
                                this.search_editor_language_changed(side, window, cx);
                            }
                        }
                        Err(error) => issues.push((side, SaveProblem::Write(error))),
                    }
                }
                if changed_inputs {
                    cx.emit(workbench::TextInputsChanged);
                }
                this.show_save_issues(saved_count, issues, cx);
                if this.save_report.issues.is_empty() && this.notice.is_none() {
                    let message = if changed_since_snapshot {
                        tr!(
                            "已保存快照，后续编辑仍未保存。",
                            "Saved. Later edits remain unsaved."
                        )
                    } else {
                        tr!("已保存。", "Saved.")
                    };
                    this.set_notice(Notice::Info(message.into()), cx);
                }
            });
        })
        .detach();
        cx.notify();
        true
    }

    fn choose_decoder(
        &mut self,
        side: Side,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        if self.pane(side).doc.is_none() {
            self.panes[side.index()].decoder = index;
        } else if !self.can_choose_decoder(side) {
            return;
        } else if self.has_uncommitted_comparison(window, cx) {
            self.open_changed_comparison(side, workbench::TextInputChange::Decode(index), cx);
        } else {
            self.request_replace(Replace::Reload(side, Some(index)), window, cx);
        }
        cx.notify();
    }

    fn can_choose_decoder(&self, side: Side) -> bool {
        self.busy.is_none()
            && (self.pane(side).doc.is_none()
                || self.sides().iter().all(|&side| {
                    self.pane(side)
                        .doc
                        .as_ref()
                        .is_some_and(|doc| doc.has_backing_file)
                }))
    }

    fn toggle_lock(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        let Some(doc) = pane.doc.as_ref() else { return };
        if !matches!(self.busy, None | Some(Busy::EditingLines)) || pane.desynced {
            return;
        }
        if !pane.text_is_committed(cx) {
            self.fail(
                tr!(
                    "请先完成正在输入的文本。",
                    "Finish composing the text first."
                ),
                cx,
            );
            return;
        }
        match self.state.set_readonly(doc.doc_id, !doc.readonly) {
            Ok(meta) => {
                let pane = &mut self.panes[side.index()];
                pane.doc = Some(meta);
                pane.sync_access(self.display, window, cx);
                self.paint_line_marks(cx);
                self.clear_inline(cx);
                self.queue_frame(window, cx);
                cx.notify();
            }
            Err(error) => self.fail(error, cx),
        }
    }

    fn edit_action(&mut self, action: &dyn Action, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.command_side(window, cx);
        self.activate_pane(side, cx);
        let pane = self.pane(side);
        if pane.doc.is_some() {
            let focus = pane.editor.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            let action = action.boxed_clone();
            window.defer(cx, move |window, cx| {
                focus.dispatch_action(&*action, window, cx)
            });
        }
    }

    fn find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let side = match self.focused_search(window, cx) {
            Some(SearchScope::Pane(side)) => side,
            _ => self.command_side(window, cx),
        };
        self.open_search(SearchScope::Pane(side), replace, window, cx);
    }

    fn navigate(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.commands.patch_focus().is_some() {
            return;
        }
        self.activate_pane(self.command_side(window, cx), cx);
        let count = self.change_count();
        if count == 0
            || self
                .panes
                .iter()
                .any(|p| geometry::composing(&p.editor, window, cx))
        {
            return;
        }
        let next = if let Some(i) = self.selected_change_for_step(cx) {
            if forward {
                (i + 1) % count
            } else {
                (i + count - 1) % count
            }
        } else if forward {
            let i = self.partition_changes(self.cursor_line(cx).0, false);
            if i == count { 0 } else { i }
        } else {
            let i = self.partition_changes(self.cursor_line(cx).0, true);
            i.checked_sub(1).unwrap_or(count - 1)
        };
        self.jump_to_change(next, window, cx);
    }

    fn selected_change_for_step(&self, cx: &App) -> Option<usize> {
        self.selected
            .filter(|_| self.selected_change_caret == Some(self.change_navigation_caret(cx)))
    }

    fn change_navigation_caret(&self, cx: &App) -> (Side, usize) {
        (self.active, self.pane(self.active).editor.read(cx).cursor())
    }

    fn cursor_line(&self, cx: &App) -> (u32, u32) {
        let editor = self.pane(self.active).editor.read(cx);
        let text = editor.text();
        (
            text.offset_to_point(editor.cursor()).row as u32,
            text.lines_len().saturating_sub(1) as u32,
        )
    }

    fn change_count(&self) -> usize {
        if let Some((_, diff)) = &self.diff {
            return diff.chunks.len();
        }
        self.merge
            .as_ref()
            .and_then(|merge| merge.diff.as_ref())
            .map_or(0, |(_, diff)| diff.chunks.len())
    }

    fn change_lines(&self, index: usize, side: Side) -> std::ops::Range<u32> {
        if let Some((_, diff)) = &self.diff {
            return diff.chunks[index].lines(side.pair_side());
        }
        self.merge.as_ref().unwrap().diff.as_ref().unwrap().1.chunks[index].lines(side.merge_pane())
    }

    fn partition_changes(&self, row: u32, inclusive: bool) -> usize {
        let before = |line| line < row || (inclusive && line == row);
        if let Some((_, diff)) = &self.diff {
            diff.chunks
                .partition_point(|chunk| before(chunk.lines(self.active.pair_side()).start))
        } else if let Some((_, diff)) = self.merge.as_ref().and_then(|merge| merge.diff.as_ref()) {
            diff.chunks
                .partition_point(|chunk| before(chunk.lines(self.active.merge_pane()).start))
        } else {
            0
        }
    }

    fn change_for_action(&self, cx: &App) -> Option<usize> {
        let count = self.change_count();
        if count == 0 {
            return None;
        }
        if let Some(index) = self
            .selected_change_for_step(cx)
            .filter(|&index| index < count)
        {
            return Some(index);
        }
        let (line, last) = self.cursor_line(cx);
        let under_cursor = |index| {
            let range = self.change_lines(index, self.active);
            range.contains(&line) || (range.is_empty() && range.start.min(last) == line)
        };
        if let Some(index) = self
            .selected
            .filter(|&index| index < count && under_cursor(index))
        {
            return Some(index);
        }
        let boundary = line + u32::from(line == last);
        let index = self.partition_changes(boundary, true).checked_sub(1)?;
        under_cursor(index).then_some(index)
    }

    fn jump_to_change(&mut self, next: usize, window: &mut Window, cx: &mut Context<Self>) {
        if next >= self.change_count() {
            return;
        }
        for &side in self.sides() {
            let row = self.change_lines(next, side).start as usize;
            self.pane(side).editor.update(cx, |editor, cx| {
                if let Some(y) = geometry::scroll_to_line(editor, row.saturating_sub(2) as f64) {
                    editor.set_scroll_offset(point(editor.scroll_offset().x, y), cx);
                }
            });
        }
        self.align_jump_to_change(next, cx);
        self.scroll_sync.rebase_after_layout();
        self.selected = Some(next);
        self.selected_change_caret = Some(self.change_navigation_caret(cx));
        self.commands.scroll_to_change(next);
        self.queue_frame(window, cx);
        cx.notify();
    }

    fn copy(
        &mut self,
        expected: PairStamp,
        index: usize,
        from: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((displayed, diff)) = &self.diff else {
            return;
        };
        if !self.visible
            || self.busy.is_some()
            || *displayed != expected
            || self.revision() != Some(expected)
        {
            return;
        }
        if !self.editors_committed(window, cx) {
            self.fail(
                tr!(
                    "编辑尚未提交，当前差异段不能复制。",
                    "Finish composing text before copying this change."
                ),
                cx,
            );
            return;
        }
        let Some(chunk) = diff.chunks.get(index) else {
            return;
        };
        if from != Side::Result {
            self.edit_pair_change(
                expected,
                chunk.clone(),
                from,
                Some(tr!(
                    "目标栏已包含此段。",
                    "The destination already contains this change."
                )),
                window,
                cx,
            );
        }
    }

    fn editors_committed(&self, window: &mut Window, cx: &mut App) -> bool {
        self.panes.iter().all(|p| {
            !p.frozen && !geometry::composing(&p.editor, window, cx) && p.text_is_committed(cx)
        })
    }

    fn replace_range(&mut self, side: Side, edit: Utf8Edit, window: &mut Window, cx: &mut App) {
        self.active = side;
        self.apply_block_edit(side, edit, false, window, cx);
    }

    fn apply_block_edit(
        &mut self,
        side: Side,
        edit: Utf8Edit,
        bulk_merge: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        use ccmp_service::text_tools::ReplacementSelection;
        let pane = &mut self.panes[side.index()];
        pane.cursors.mark(false);
        let stock = edit.from + edit.insert.len();
        let (after, range, direction) = pane.editor.update(cx, |editor, cx| {
            if self.visible && !bulk_merge {
                editor.focus(window, cx);
            }
            let old = editor.selected_range();
            let reversed = editor.is_selection_reversed();
            let mut points = ReplacementSelection::new(old.clone());
            let before = editor.text();
            let changed = edit.from..edit.to;
            let utf16 = before.byte_to_utf16_idx(edit.from)..before.byte_to_utf16_idx(edit.to);
            // The web bulk-merge resync dispatches a whole-document change.
            // Map its selection using that range while editing only changed bytes.
            if bulk_merge {
                points.map_change(
                    [old.start, old.end],
                    &(0..before.len()),
                    before.len() - changed.len() + edit.insert.len(),
                );
            } else {
                points.map_change([old.start, old.end], &changed, edit.insert.len());
            }
            editor.set_selected_range_with_direction(old, reversed, cx);
            editor.replace_text_in_range(Some(utf16), &edit.insert, window, cx);
            if bulk_merge {
                let [a, b] = points.after;
                editor.set_selected_range_with_direction(
                    a.min(b)..a.max(b),
                    reversed ^ (a > b),
                    cx,
                );
            }
            let [a, b] = points.redo;
            (
                editor.text().clone(),
                a.min(b)..a.max(b),
                reversed ^ (a > b),
            )
        });
        pane.selections.remember_edit_selection(
            pane.committed.clone(),
            after,
            stock,
            range,
            direction,
            cx,
        );
    }

    fn queue_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.frame_queued {
            return;
        }
        self.frame_queued = true;
        cx.on_next_frame(window, |this, window, cx| this.after_frame(window, cx));
    }

    fn after_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame_queued = false;
        let mut drafting = false;
        let mut moved = false;
        let mut active_moved = false;
        for &side in self.sides() {
            drafting |= self.settle_editor(side, window, cx);
            if self.panes[side.index()].update_caret(cx) {
                moved = true;
                active_moved |= side == self.active;
            }
        }
        if moved {
            cx.notify();
        }
        self.prepare_projected_scroll_measuring(cx);
        self.prepare_alignment_plan(window, cx);
        self.prepare_alignment_wrapping(window, cx);
        let rows = self.seed_projected_scroll(cx);
        if let Some(rows) = &rows {
            let pointer = self.advance_projected_pointer(rows, window, cx);
            self.run_scroll_handler(|view| {
                view.drive_projected_scroll(rows, active_moved && !pointer, window, cx)
            });
            self.refresh_projected_syntax(rows, window, cx);
        } else {
            self.finish_projected_pointer(window, cx);
        }
        if drafting {
            self.clear_search_marks(cx);
            self.clear_inline(cx);
            self.clear_line_marks(cx);
            self.clear_sync_marks(cx);
            if self.clear_bands() {
                cx.notify();
            }
            // Ending a mark can retain text without notifying observers.
            self.queue_frame(window, cx);
            return;
        }
        self.paint_search_marks(rows.as_ref(), window, cx);
        self.paint_inline(window, cx);
        self.paint_line_marks(cx);
        self.paint_sync_marks(cx);
        let toolbar_change = self.change_for_action(cx);
        if self.toolbar_change != toolbar_change {
            self.toolbar_change = toolbar_change;
            cx.notify();
        }
        if let Some(rows) = &rows {
            self.update_projected_gutters(rows, window, cx);
        } else if self.merge.is_some() {
            self.update_merge_geometry(window, cx);
        } else if let Some((_, diff)) = &self.diff {
            let editors = Side::ALL.map(|side| self.pane(side).editor.read(cx));
            let gutter = geometry::visible_bands(editors, window, &diff.chunks);
            if gutter != self.gutter {
                self.gutter = gutter;
                cx.notify();
            }
        }
        if rows.is_none() {
            self.run_scroll_handler(|view| view.sync_viewports(window, cx));
        }
    }

    #[inline]
    fn run_scroll_handler(&mut self, handler: impl FnOnce(&mut Self)) {
        #[cfg(test)]
        let start = self
            .scroll_cpu_sample
            .is_some()
            .then(std::time::Instant::now);
        handler(self);
        #[cfg(test)]
        if let Some(start) = start {
            self.scroll_cpu_sample = Some(start.elapsed());
        }
    }

    fn apply_display(
        &mut self,
        display: TextPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.display == display {
            return;
        }
        let alignment_changed = self.display.align_changes != display.align_changes;
        let wrapping_changed = self.display.wrap != display.wrap;
        if alignment_changed || wrapping_changed {
            self.finish_mapped_selection(window, cx);
            self.cancel_text_drag(cx);
        }
        if alignment_changed || self.wants_text_projection() {
            self.finish_projected_pointer(window, cx);
            if alignment_changed {
                self.alignment.invalidate();
                self.alignment.reset_scroll();
            } else {
                self.alignment.invalidate_wrapping();
                self.alignment.invalidate_frames();
                if wrapping_changed {
                    self.alignment.reset_scroll();
                    if display.wrap
                        && self
                            .alignment
                            .result
                            .as_ref()
                            .is_some_and(|(_, rows)| rows.is_none())
                    {
                        self.alignment.result = None;
                    }
                } else {
                    self.alignment.cancel_scroll_input();
                }
            }
        }
        let old = std::mem::replace(&mut self.display, display);
        for pane in &mut self.panes {
            if old.syntax_highlight != display.syntax_highlight
                || old.tab_width != display.tab_width
            {
                pane.sync_syntax(display, window, cx);
            }
            pane.editor.update(cx, |state, cx| {
                if old.wrap != display.wrap {
                    state.set_soft_wrap(display.wrap, window, cx);
                }
                if old.line_numbers != display.line_numbers {
                    state.set_line_number(display.line_numbers, window, cx);
                }
                if old.whitespace != display.whitespace {
                    state.set_show_whitespaces(display.whitespace, window, cx);
                }
                if old.tab_width != display.tab_width {
                    state.set_tab_size(
                        TabSize {
                            tab_size: display.tab_width.into(),
                            hard_tabs: false,
                        },
                        cx,
                    );
                }
            });
        }
        self.clear_bands();
        self.scroll_sync.rebase_after_layout();
        if alignment_changed || wrapping_changed {
            self.prepare_alignment_plan(window, cx);
        }
        self.queue_frame(window, cx);
        cx.notify();
    }

    fn apply_compare(
        &mut self,
        preferences: &ComparePreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.strict_eol == preferences.strict_eol
            && self.rules.ignore_blank == preferences.ignore_blank
            && self.rules.filters.as_ref() == preferences.filters.as_slice()
        {
            return;
        }
        self.strict_eol = preferences.strict_eol;
        self.rules.ignore_blank = preferences.ignore_blank;
        if self.rules.filters.as_ref() != preferences.filters.as_slice() {
            self.rules.filters = preferences.filters.clone().into();
        }
        self.rules.generation = self.rules.generation.wrapping_add(1);
        self.refresh_diff(false, window, cx);
    }

    fn publish_compare(&self, cx: &mut Context<Self>) {
        cx.emit(PreferencesChanged::Compare(self.compare_preferences()));
    }

    fn compare_preferences(&self) -> ComparePreferences {
        ComparePreferences {
            strict_eol: self.strict_eol,
            ignore_blank: self.rules.ignore_blank,
            filters: self.rules.filters.to_vec(),
        }
    }

    fn clear_bands(&mut self) -> bool {
        let mut cleared = self.gutter.clear();
        if let Some(merge) = &mut self.merge {
            for gutter in &mut merge.gutters {
                cleared |= gutter.clear();
            }
        }
        cleared
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        for pane in &self.panes {
            if let Some(doc) = &pane.doc {
                self.state.remove(doc.doc_id);
            }
        }
    }
}

fn main() -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let first = args.next();
    if first
        .as_deref()
        .is_some_and(|arg| arg == "--help" || arg == "-h")
        && args.peek().is_none()
    {
        print!("{}", ccmp_config::DESKTOP_USAGE);
        println!("  --syntax-licenses            Print bundled syntax licenses and exit");
        return std::process::ExitCode::SUCCESS;
    }
    if first.as_deref().is_some_and(|arg| arg == "--version") && args.peek().is_none() {
        println!("Compare {}", env!("CARGO_PKG_VERSION"));
        return std::process::ExitCode::SUCCESS;
    }
    if first
        .as_deref()
        .is_some_and(|arg| arg == "--syntax-licenses")
        && args.peek().is_none()
    {
        print!("{SYNTAX_NOTICES}");
        return std::process::ExitCode::SUCCESS;
    }
    let mut launch = match ccmp_config::build_os_launch_spec(first.into_iter().chain(args)) {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("Compare: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if let Ok(cwd) = std::env::current_dir() {
        launch.resolve_relative_to(&cwd);
    }
    #[cfg(all(windows, feature = "windows-qa"))]
    let qa = match workbench::windows_qa::BackgroundQa::from_env() {
        Ok(qa) => qa,
        Err(error) => {
            eprintln!("Compare QA: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    #[cfg(all(windows, feature = "windows-qa"))]
    let qa_starts_at_home =
        !launch.blank && launch.comparison_file.is_none() && launch.comparisons.is_empty();

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let instance = {
        #[cfg(all(windows, feature = "windows-qa"))]
        {
            if let Some(qa) = &qa {
                instance::Instance::start_named(qa.namespace(), &launch)
            } else {
                instance::Instance::start(&launch)
            }
        }
        #[cfg(not(all(windows, feature = "windows-qa")))]
        {
            instance::Instance::start(&launch)
        }
    };
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let inbox = match instance {
        Ok(instance::Instance::Primary(inbox)) => inbox,
        Ok(instance::Instance::Forwarded) => return std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Compare: cannot hand off launch: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    #[cfg(all(windows, feature = "windows-qa"))]
    let profile = qa
        .as_ref()
        .map(workbench::windows_qa::BackgroundQa::settings_file)
        .or_else(SettingsFile::user_profile);
    #[cfg(not(all(windows, feature = "windows-qa")))]
    let profile = SettingsFile::user_profile();
    let settings = SettingsState::load(profile);
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            ui::bind_keys(cx);
            workbench::bind_keys(cx);
            let options = WindowOptions {
                window_bounds: Some(settings.bounds(cx)),
                window_min_size: Some(size(px(640.), px(420.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Compare".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    let view = workbench::Workbench::with_preferences(launch, settings, window, cx);
                    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                    workbench::Workbench::listen_for_launches(inbox, window, cx);
                    #[cfg(all(windows, feature = "windows-qa"))]
                    if let Some(qa) = qa {
                        cx.on_next_frame(window, move |_, window, cx| {
                            qa.watch(window, cx, qa_starts_at_home);
                        });
                    }
                    view
                })
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    std::process::ExitCode::SUCCESS
}

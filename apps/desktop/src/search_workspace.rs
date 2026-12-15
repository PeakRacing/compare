use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use ccmp_service::{
    AppState, DocumentVersion, EditResult, EditorEndings, EndingEditReceipt, LatestDiff, Utf8Edit,
    text_tools::{
        self, PaneSearch, ReplacementEndings, ReplacementPlan, SearchContext, SearchControl,
        SearchError, SearchHit, SearchOptions, SearchOrigin, SearchPattern, SearchResult,
        WorkspaceSearch,
    },
};
use gpui_kit::{
    assets::IconName,
    component::{
        Sizable, Size as ControlSize,
        button::ButtonVariants,
        input::{
            Input, InputEvent, InputState, RangeDecoration, RangeDecorationCollection,
            RangeDecorationStyle, RopeExt,
        },
    },
    *,
};

use crate::{
    Busy, Notice, Pane, Side, Workspace,
    aligned_view::Rows,
    display_workspace, geometry,
    match_selection::SELECTION_LIMIT,
    structure::word_context,
    ui::{Palette, action, toolbar_icon},
};

#[cfg(test)]
mod concurrent_tests;

const SEARCH_TIMEOUT: Duration = Duration::from_secs(1);
const REPLACE_TIMEOUT: Duration = Duration::from_secs(5);
const NAVIGATION_QUEUE_LIMIT: usize = 64;
const PAINT_HIT_LIMIT: usize = 1024;
const SEARCH_SELECTION_LIMIT: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SearchScope {
    Pane(Side),
    #[default]
    All,
}

impl SearchScope {
    const ALL: [Self; 4] = [
        Self::All,
        Self::Pane(Side::Left),
        Self::Pane(Side::Right),
        Self::Pane(Side::Result),
    ];

    const fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Pane(side) => side.index() + 1,
        }
    }
}

#[derive(Default)]
pub(super) struct SearchPanels {
    panels: [Option<Box<SearchPanel>>; 4],
    last: SearchScope,
}

impl SearchPanels {
    fn panel(&self, scope: SearchScope) -> Option<&SearchPanel> {
        self.panels[scope.index()].as_deref()
    }

    fn panel_mut(&mut self, scope: SearchScope) -> Option<&mut SearchPanel> {
        self.panels[scope.index()].as_deref_mut()
    }

    fn scope_for(&self, query_id: EntityId) -> Option<SearchScope> {
        self.panels
            .iter()
            .flatten()
            .find(|panel| panel.query.entity_id() == query_id)
            .map(|panel| panel.scope)
    }

    #[cfg(test)]
    fn as_ref(&self) -> Option<&SearchPanel> {
        self.panel(self.last)
    }

    #[cfg(test)]
    fn as_mut(&mut self) -> Option<&mut SearchPanel> {
        self.panel_mut(self.last)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchTarget {
    Document(u64),
    All,
}

#[derive(Clone, Default)]
struct SearchDraft {
    query: SharedString,
    replacement: SharedString,
    options: SearchOptions,
    show_replace: bool,
}

#[derive(Default)]
pub(super) struct WindowSearch {
    draft: SearchDraft,
    open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SearchStamp {
    generation: u64,
    docs: [Option<(Side, DocumentVersion)>; 3],
    word_head: Option<usize>,
}

#[derive(Clone)]
struct PublishedSearch {
    stamp: SearchStamp,
    query: SharedString,
    options: SearchOptions,
    pattern: SearchPattern,
    result: Arc<SearchResult>,
    pane: Option<Arc<PaneSearch>>,
    workspace: Option<Arc<WorkspaceSearch>>,
    mixed_word_chars: Option<&'static str>,
}

struct SelectedMatch {
    side: Side,
    range: Range<usize>,
    preview_index: Option<usize>,
}

enum Navigation {
    Pane(Arc<PaneSearch>, Range<usize>, bool),
    Workspace(Arc<WorkspaceSearch>, Option<SearchOrigin>),
}

struct SearchResume {
    side: Side,
    version: DocumentVersion,
    selection: Range<usize>,
}

enum ReplaceWork {
    Edit {
        plan: Option<ReplacementPlan>,
        points: text_tools::ReplacementSelection,
        next_selected: bool,
    },
    Reveal(Range<usize>),
    SkippedPartial(Option<Range<usize>>),
    NoChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViewStamp {
    search: SearchStamp,
    side: Side,
    start: usize,
    end: usize,
}

struct ViewMatches {
    stamp: ViewStamp,
    hits: Vec<SearchHit>,
}

type ViewBatch = [Option<ViewStamp>; 3];

#[derive(PartialEq)]
struct MarkKey {
    generation: u64,
    visible: Range<usize>,
    selected: Option<Range<usize>>,
    page: Option<ViewStamp>,
    color: Rgba,
    projected: bool,
}

#[derive(Default)]
struct Marks {
    collection: Option<RangeDecorationCollection>,
    key: Option<MarkKey>,
    projected: Option<ProjectedSearchMarks>,
}

#[derive(Clone)]
pub(super) struct ProjectedSearchMarks {
    pub(super) ranges: Arc<[Range<usize>]>,
    pub(super) selected: Option<Range<usize>>,
}

pub(super) fn search_fill(color: Rgba, selected: bool) -> Hsla {
    Hsla::from(color).opacity(if selected { 0.31 } else { 0.15 })
}

pub(super) struct SearchPanel {
    pub(super) open: bool,
    hidden_find: bool,
    scope: SearchScope,
    target: SearchTarget,
    drafts: HashMap<u64, SearchDraft>,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    focus: FocusHandle,
    show_replace: bool,
    options: SearchOptions,
    generation: u64,
    pending: LatestDiff<SearchStamp>,
    wake: Option<Task<()>>,
    cancel: Option<Arc<AtomicBool>>,
    navigation_cancel: Option<Arc<AtomicBool>>,
    steps: VecDeque<bool>,
    view_pending: LatestDiff<ViewBatch>,
    view_cancel: Option<Arc<AtomicBool>>,
    view_target: Option<ViewBatch>,
    pane_views: [Option<ViewMatches>; 3],
    replace_cancel: Option<Arc<AtomicBool>>,
    published: Option<PublishedSearch>,
    reuse_for_caret: Option<PublishedSearch>,
    word_head: Option<usize>,
    selected: Option<SelectedMatch>,
    resume: Option<SearchResume>,
    searching: bool,
    error: Option<String>,
    marks: [Marks; 3],
    _watch: [Subscription; 2],
}

impl SearchPanel {
    fn new(scope: SearchScope, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("查找文本", "Find text")));
        let replacement = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("替换为（可留空）", "Replace with (can be empty)"))
        });
        let query_watch = cx.subscribe_in(
            &query,
            window,
            |view, query, event: &InputEvent, window, cx| {
                let Some(scope) = view.search.scope_for(query.entity_id()) else {
                    return;
                };
                match event {
                    InputEvent::Change => view.search_query_changed(scope, window, cx),
                    InputEvent::PressEnter { shift, .. } => {
                        view.next_match_in(scope, !shift, window, cx)
                    }
                    _ => {}
                }
            },
        );
        let query_id = query.entity_id();
        let replacement_watch = cx.subscribe_in(
            &replacement,
            window,
            move |view, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(scope) = view.search.scope_for(query_id)
                {
                    view.replace_match(scope, false, window, cx);
                }
            },
        );
        Self {
            open: false,
            hidden_find: false,
            scope,
            target: SearchTarget::All,
            drafts: HashMap::new(),
            query,
            replacement,
            focus: cx.focus_handle(),
            show_replace: false,
            options: SearchOptions::default(),
            generation: 0,
            pending: LatestDiff::default(),
            wake: None,
            cancel: None,
            navigation_cancel: None,
            steps: VecDeque::new(),
            view_pending: LatestDiff::default(),
            view_cancel: None,
            view_target: None,
            pane_views: Default::default(),
            replace_cancel: None,
            published: None,
            reuse_for_caret: None,
            word_head: None,
            selected: None,
            resume: None,
            searching: false,
            error: None,
            marks: Default::default(),
            _watch: [query_watch, replacement_watch],
        }
    }

    fn retarget(&mut self, target: SearchTarget, window: &mut Window, cx: &mut App) -> bool {
        if self.target == target {
            return false;
        }
        if let SearchTarget::Document(id) = std::mem::replace(&mut self.target, target) {
            let draft = self.draft(cx);
            self.drafts.insert(id, draft);
        }
        if let SearchTarget::Document(id) = target {
            let draft = self.drafts.remove(&id).unwrap_or_default();
            self.restore_draft(draft, window, cx);
        }
        self.resume = None;
        true
    }

    fn draft(&self, cx: &App) -> SearchDraft {
        SearchDraft {
            query: self.query.read(cx).value(),
            replacement: self.replacement.read(cx).value(),
            options: self.options,
            show_replace: self.show_replace,
        }
    }

    fn restore_draft(&mut self, draft: SearchDraft, window: &mut Window, cx: &mut App) {
        self.query
            .update(cx, |input, cx| input.set_value(draft.query, window, cx));
        self.replacement.update(cx, |input, cx| {
            input.set_value(draft.replacement, window, cx)
        });
        self.options = draft.options;
        self.show_replace = draft.show_replace;
    }

    fn focus_query(&self, window: &mut Window, cx: &mut App) {
        self.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..input.text().len(), cx);
        });
    }

    fn active(&self) -> bool {
        self.open || self.hidden_find
    }

    fn invalidate(&mut self, cx: &mut App) {
        self.pending.invalidate();
        self.view_pending.invalidate();
        self.generation = self.generation.wrapping_add(1);
        self.wake = None;
        for cancel in self.cancel_tokens() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.steps.clear();
        self.pane_views = Default::default();
        self.view_target = None;
        self.published = None;
        self.reuse_for_caret = None;
        self.word_head = None;
        self.selected = None;
        self.error = None;
        self.searching = false;
        self.clear_marks(cx);
    }

    fn cancel_tokens(&self) -> impl Iterator<Item = &Arc<AtomicBool>> {
        [
            &self.cancel,
            &self.navigation_cancel,
            &self.view_cancel,
            &self.replace_cancel,
        ]
        .into_iter()
        .flatten()
    }

    fn clear_marks(&mut self, cx: &mut App) {
        for marks in &mut self.marks {
            marks.projected = None;
            if marks.key.take().is_some() {
                if let Some(collection) = &marks.collection {
                    collection.clear(cx);
                }
            }
        }
    }

    pub(super) fn input_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.query.read(cx).focus_handle(cx).is_focused(window)
            || self
                .replacement
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
    }
}

impl Drop for SearchPanel {
    fn drop(&mut self) {
        for cancel in self.cancel_tokens() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Workspace {
    fn search_target(&self, scope: SearchScope) -> Option<SearchTarget> {
        match scope {
            SearchScope::Pane(side) => self
                .pane(side)
                .doc
                .as_ref()
                .map(|doc| SearchTarget::Document(doc.doc_id)),
            SearchScope::All => self
                .panes
                .iter()
                .any(|pane| pane.doc.is_some())
                .then_some(SearchTarget::All),
        }
    }

    fn set_search_target(
        &mut self,
        scope: SearchScope,
        target: SearchTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut SearchPanel {
        let panel = self.search.panels[scope.index()]
            .get_or_insert_with(|| Box::new(SearchPanel::new(scope, window, cx)));
        if panel.retarget(target, window, cx) {
            panel.drafts.retain(|id, _| {
                self.panes
                    .iter()
                    .any(|pane| pane.doc.as_ref().is_some_and(|doc| doc.doc_id == *id))
            });
        }
        panel
    }

    pub(super) fn relabel_search_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        for panel in self.search.panels.iter().flatten() {
            panel.query.update(cx, |input, cx| {
                input.set_placeholder(tr!("查找文本", "Find text"), window, cx)
            });
            panel.replacement.update(cx, |input, cx| {
                input.set_placeholder(
                    tr!("替换为（可留空）", "Replace with (can be empty)"),
                    window,
                    cx,
                )
            });
        }
    }

    pub(super) fn swap_search_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.panels.swap(
            SearchScope::Pane(Side::Left).index(),
            SearchScope::Pane(Side::Right).index(),
        );
        for scope in SearchScope::ALL {
            if let Some(panel) = self.search.panel_mut(scope) {
                panel.scope = scope;
                panel.resume = None;
                panel.marks.swap(Side::Left.index(), Side::Right.index());
            }
        }
        if let SearchScope::Pane(side) = self.search.last {
            self.search.last = SearchScope::Pane(side.other());
        }
        self.search_document_changed(None, window, cx);
    }

    pub(super) fn open_search(
        &mut self,
        scope: SearchScope,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.commands.patch_focus().is_none() {
            self.show_search(scope, replace, true, window, cx);
        }
    }

    fn show_search(
        &mut self,
        scope: SearchScope,
        replace: bool,
        focus_query: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.search_target(scope).filter(|_| self.visible) else {
            return;
        };
        let draft = if scope == SearchScope::All {
            let mut search = self.window_search.borrow_mut();
            search.open = true;
            (!self.find_all_open()).then(|| search.draft.clone())
        } else {
            None
        };
        self.active = match scope {
            SearchScope::Pane(side) => side,
            SearchScope::All => self.command_side(window, cx),
        };
        self.search.last = scope;
        if focus_query {
            self.cancel_search_navigation_except(Some(scope), cx);
        }
        let open_panel = self
            .search
            .panel(scope)
            .filter(|panel| panel.open && panel.target == target);
        let query_focused = open_panel
            .is_some_and(|panel| panel.query.read(cx).focus_handle(cx).is_focused(window));
        let selection = if let SearchScope::Pane(side) = scope
            && !query_focused
        {
            let editor = self.pane(side).editor.read(cx);
            let range = editor.selected_range();
            let text = editor.text();
            (!range.is_empty()
                && text.byte_to_utf16_idx(range.end) - text.byte_to_utf16_idx(range.start)
                    <= SEARCH_SELECTION_LIMIT)
                .then(|| text.slice(range).to_string().replace('\n', "\\n"))
        } else {
            None
        };
        if let Some(panel) = open_panel
            && selection.as_deref().is_none_or(|query| {
                panel.options.regex
                    && SearchPattern::new(
                        query,
                        SearchOptions {
                            context: SearchContext::Editor,
                            ..panel.options
                        },
                    )
                    .is_err()
            })
        {
            // Reuse the current results when focusing an open panel or when
            // a short implicit seed would be an invalid regular expression.
            let panel = self.search.panel_mut(scope).unwrap();
            panel.show_replace |= replace && matches!(scope, SearchScope::Pane(_));
            if focus_query {
                panel.focus_query(window, cx);
            }
            cx.notify();
            return;
        }
        let panel = self.set_search_target(scope, target, window, cx);
        if let Some(draft) = draft {
            panel.restore_draft(draft, window, cx);
        }
        panel.open = true;
        panel.hidden_find = false;
        panel.show_replace |= replace && matches!(scope, SearchScope::Pane(_));
        panel.resume = None;
        if let Some(selection) = selection {
            panel
                .query
                .update(cx, |input, cx| input.set_value(selection, window, cx));
            panel
                .replacement
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if focus_query {
            panel.focus_query(window, cx);
        }
        self.schedule_search(scope, true, window, cx);
    }

    fn remember_window_search(&self, open: bool, cx: &App) {
        if let Some(panel) = self
            .search
            .panel(SearchScope::All)
            .filter(|panel| panel.open)
        {
            *self.window_search.borrow_mut() = WindowSearch {
                draft: panel.draft(cx),
                open,
            };
        }
    }

    pub(super) fn suspend_window_search(&mut self, cx: &mut App) {
        if self.find_all_open() {
            self.remember_window_search(true, cx);
            let panel = self.search.panel_mut(SearchScope::All).unwrap();
            panel.open = false;
            panel.invalidate(cx);
        }
    }

    pub(super) fn resume_window_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.window_search.borrow().open;
        if open && !self.find_all_open() {
            self.show_search(SearchScope::All, false, false, window, cx);
        }
    }

    pub(super) fn focus_tab_search(&self, window: &mut Window, cx: &mut App) -> bool {
        if self.commands.patch_focus().is_none() && self.find_all_open() {
            self.search
                .panel(SearchScope::All)
                .unwrap()
                .focus_query(window, cx);
            true
        } else {
            false
        }
    }

    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let scope = self.focused_search(window, cx).or_else(|| {
            if let Some(side) = self.focused_editor(window, cx) {
                let scope = SearchScope::Pane(side);
                return self.search_open(scope).then_some(scope);
            }
            self.search_open(self.search.last)
                .then_some(self.search.last)
        });
        let scope = scope.or_else(|| self.find_all_open().then_some(SearchScope::All));
        scope.is_some_and(|scope| self.close_search_in(scope, window, cx))
    }

    fn close_search_in(
        &mut self,
        scope: SearchScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.dismiss_search_in(scope, cx) {
            return false;
        }
        if let SearchScope::Pane(side) = scope {
            self.active = side;
        }
        self.focus_active(window, cx);
        cx.notify();
        true
    }

    pub(super) fn find_all_open(&self) -> bool {
        self.search_open(SearchScope::All)
    }

    pub(super) fn search_open(&self, scope: SearchScope) -> bool {
        self.search.panel(scope).is_some_and(|panel| panel.open)
    }

    #[cfg(test)]
    pub(super) fn dismiss_search(&mut self, cx: &mut App) -> bool {
        let mut dismissed = false;
        for scope in SearchScope::ALL {
            dismissed |= self.dismiss_search_in(scope, cx);
        }
        dismissed
    }

    fn dismiss_search_in(&mut self, scope: SearchScope, cx: &mut App) -> bool {
        if scope == SearchScope::All {
            self.remember_window_search(false, cx);
        }
        let Some(panel) = self.search.panel_mut(scope).filter(|panel| panel.active()) else {
            return false;
        };
        let was_open = std::mem::take(&mut panel.open);
        panel.hidden_find = false;
        panel.resume = None;
        panel.invalidate(cx);
        was_open
    }

    pub(super) fn focused_search(&self, window: &Window, cx: &App) -> Option<SearchScope> {
        self.search
            .panels
            .iter()
            .flatten()
            .find(|panel| {
                panel.open
                    && (panel.focus.contains_focused(window, cx)
                        || panel.input_has_focus(window, cx))
            })
            .map(|panel| panel.scope)
    }

    pub(super) fn search_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.search
            .panels
            .iter()
            .flatten()
            .any(|panel| panel.open && panel.input_has_focus(window, cx))
    }

    fn search_query_changed(
        &mut self,
        scope: SearchScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self.search.panel_mut(scope) {
            panel.resume = None;
        }
        self.schedule_search(scope, false, window, cx);
    }

    fn search_stamp(&self, scope: SearchScope) -> Option<SearchStamp> {
        let panel = self.search.panel(scope).filter(|panel| panel.active())?;
        if self.search_target(panel.scope) != Some(panel.target) {
            return None;
        }
        let sides = match panel.scope {
            SearchScope::Pane(ref side) => std::slice::from_ref(side),
            SearchScope::All => self.sides(),
        };
        let mut docs = [None; 3];
        for (&side, slot) in sides.iter().zip(&mut docs) {
            let pane = self.pane(side);
            if pane.desynced {
                return None;
            }
            *slot = pane
                .doc
                .as_ref()
                .map(|doc| (side, DocumentVersion::from(doc)));
        }
        docs.iter().any(Option::is_some).then_some(SearchStamp {
            generation: panel.generation,
            docs,
            word_head: panel.word_head,
        })
    }

    pub(super) fn search_document_changed(
        &mut self,
        side: Option<Side>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_occurrences(side);
        for scope in SearchScope::ALL {
            if matches!(scope, SearchScope::Pane(active) if side.is_some_and(|side| side != active))
            {
                continue;
            }
            let Some(panel) = self.search.panel_mut(scope).filter(|panel| panel.active()) else {
                continue;
            };
            if panel.hidden_find {
                panel.hidden_find = false;
                panel.invalidate(cx);
            } else if let Some(target) = self.search_target(scope) {
                self.set_search_target(scope, target, window, cx);
                self.schedule_search(scope, false, window, cx);
            } else {
                self.dismiss_search_in(scope, cx);
            }
        }
    }

    pub(super) fn search_editor_language_changed(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = SearchScope::Pane(side);
        if self
            .search
            .panel(scope)
            .is_some_and(|panel| panel.active() && panel.options.whole_word)
        {
            self.schedule_search(scope, true, window, cx);
        }
    }

    fn schedule_search(
        &mut self,
        scope: SearchScope,
        immediate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.queue_search(scope, immediate, false, window, cx);
    }

    fn mixed_word_head(&self, scope: SearchScope, cx: &App) -> Option<usize> {
        let SearchScope::Pane(side) = scope else {
            return None;
        };
        let panel = self.search.panel(scope)?;
        if !panel.active() || !panel.options.whole_word {
            return None;
        }
        let pane = self.pane(side);
        let doc = pane.doc.as_ref()?;
        let (_, extension) = doc.name.rsplit_once('.')?;
        (!doc.lossy
            && !display_workspace::fast_view(doc)
            && word_context::is_mixed(&extension.to_ascii_lowercase()))
        .then(|| pane.editor.read(cx).cursor())
    }

    pub(super) fn observe_search_caret(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_search_caret(side, false, window, cx);
    }

    fn refresh_search_caret(
        &mut self,
        side: Side,
        immediate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = SearchScope::Pane(side);
        let Some(head) = self.mixed_word_head(scope, cx) else {
            return;
        };
        let panel = self.search.panel(scope).unwrap();
        let pane = self.pane(side);
        if panel.word_head != Some(head)
            && panel.query.read(cx).text().len() != 0
            && pane.text_is_committed(cx)
            && !geometry::composing(&pane.editor, window, cx)
        {
            self.queue_search(scope, immediate, true, window, cx);
        }
    }

    fn queue_search(
        &mut self,
        scope: SearchScope,
        immediate: bool,
        caret_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let word_head = self.mixed_word_head(scope, cx);
        let Some(panel) = self.search.panel_mut(scope).filter(|panel| panel.active()) else {
            return;
        };
        let (reuse, steps) = if caret_only {
            (
                panel
                    .published
                    .take()
                    .or_else(|| panel.reuse_for_caret.take()),
                std::mem::take(&mut panel.steps),
            )
        } else {
            (None, VecDeque::new())
        };
        panel.invalidate(cx);
        if panel.query.read(cx).value().is_empty() {
            cx.notify();
            return;
        }
        panel.word_head = word_head;
        panel.reuse_for_caret = reuse;
        panel.steps = steps;
        let Some(stamp) = self.search_stamp(scope) else {
            cx.notify();
            return;
        };
        let panel = self.search.panel_mut(scope).unwrap();
        panel.searching = true;
        let now = cx.background_executor().now();
        if immediate {
            panel.pending.submit_now(stamp, now);
        } else {
            panel.pending.submit(stamp, now);
        }
        self.drive_search(scope, window, cx);
        cx.notify();
    }

    fn drive_search(&mut self, scope: SearchScope, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.search.panel_mut(scope) else {
            return;
        };
        panel.wake = None;
        let now = cx.background_executor().now();
        let Some(delay) = panel.pending.ready_in(now) else {
            return;
        };
        let query_id = panel.query.entity_id();
        if !delay.is_zero() {
            let timer = cx.background_executor().timer(delay);
            panel.wake = Some(cx.spawn_in(window, async move |this, cx| {
                timer.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(scope) = this.search.scope_for(query_id) {
                        this.drive_search(scope, window, cx);
                    }
                });
            }));
            return;
        }
        let Some(request) = panel.pending.take_ready(now) else {
            return;
        };
        let token = Arc::new(AtomicBool::new(false));
        panel.cancel = Some(token.clone());
        let query: SharedString = panel.query.read(cx).value().into();
        let preview = panel.open;
        let options = SearchOptions {
            context: if matches!(panel.scope, SearchScope::Pane(_)) {
                SearchContext::Editor
            } else {
                SearchContext::AllPanes
            },
            ..panel.options
        };
        let reuse = panel.reuse_for_caret.clone();
        let editor_context = if options.whole_word
            && let SearchScope::Pane(side) = panel.scope
        {
            let pane = &self.panes[side.index()];
            pane.doc
                .as_ref()
                .filter(|doc| !doc.lossy && !display_workspace::fast_view(doc))
                .map(|doc| {
                    (
                        doc.name.clone(),
                        pane.committed.clone(),
                        request.revision.word_head,
                    )
                })
        } else {
            None
        };
        let state = self.state.clone();
        let work = cx.background_spawn(async move {
            let started = Instant::now();
            let control = SearchControl::new(&token, SEARCH_TIMEOUT);
            let (chars, mixed_word_chars) = if let Some((name, text, head)) = editor_context {
                let (_, extension) = name.rsplit_once('.').unwrap_or(("", ""));
                let extension = extension.to_ascii_lowercase();
                if let Some(at) = head
                    && at <= text.len()
                    && text.is_char_boundary(at)
                {
                    let chars = word_context::at(&text, &name, at, &|| {
                        token.load(Ordering::Relaxed) || started.elapsed() >= SEARCH_TIMEOUT
                    })
                    .unwrap_or("");
                    (chars, Some(chars))
                } else {
                    (word_context::fixed_for_extension(&extension), None)
                }
            } else {
                ("", None)
            };
            if let Some(mut cached) = reuse
                && mixed_word_chars.is_some()
                && mixed_word_chars == cached.mixed_word_chars
                && cached.stamp.docs == request.revision.docs
                && cached.query == query
                && cached.options == options
            {
                if token.load(Ordering::Relaxed) {
                    return Err(SearchError::Cancelled);
                }
                if started.elapsed() >= SEARCH_TIMEOUT {
                    return Err(SearchError::Deadline);
                }
                cached.stamp = request.revision;
                return Ok(cached);
            }
            let pattern = SearchPattern::new(&query, options)?.with_editor_word_chars(chars);
            let (result, pane, workspace) = if options.context == SearchContext::Editor {
                let (_, version) = request.revision.docs[0].expect("scoped document");
                let pane = PaneSearch::snapshot(&state, version, pattern.clone(), &control)?;
                let result = if preview {
                    pane.preview(&control)?
                } else {
                    SearchResult::default()
                };
                (result, Some(Arc::new(pane)), None)
            } else {
                let versions = request
                    .revision
                    .docs
                    .into_iter()
                    .flatten()
                    .map(|(_, version)| version)
                    .collect::<Vec<_>>();
                let search =
                    WorkspaceSearch::snapshot(&state, &versions, pattern.clone(), &control)?;
                let result = search.preview(&control)?;
                let workspace = result.truncated.then(|| Arc::new(search));
                (result, None, workspace)
            };
            Ok(PublishedSearch {
                stamp: request.revision,
                query,
                options,
                pattern,
                result: Arc::new(result),
                pane,
                workspace,
                mixed_word_chars,
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let output = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(scope) = this.search.scope_for(query_id) else {
                    return;
                };
                if let SearchScope::Pane(side) = scope {
                    this.refresh_search_caret(side, false, window, cx);
                }
                let current = this.search_stamp(scope);
                let panel = this.search.panel_mut(scope).unwrap();
                panel.cancel = None;
                if panel.pending.finish(request, current) {
                    panel.searching = false;
                    panel.reuse_for_caret = None;
                    match output {
                        Ok(published) => panel.published = Some(published),
                        Err(SearchError::Invalid(_)) if panel.hidden_find => {
                            if let SearchScope::Pane(side) = panel.scope
                                && this.visible
                                && this.panes[side.index()]
                                    .editor
                                    .read(cx)
                                    .focus_handle(cx)
                                    .is_focused(window)
                            {
                                this.open_search(SearchScope::Pane(side), false, window, cx);
                                return;
                            }
                        }
                        Err(error) => panel.error = Some(search_error(error)),
                    }
                    if let Some(resume) = panel.resume.take()
                        && panel.scope == SearchScope::Pane(resume.side)
                        && request.revision.docs[0] == Some((resume.side, resume.version))
                    {
                        panel.selected = Some(SelectedMatch {
                            side: resume.side,
                            preview_index: panel.published.as_ref().and_then(|found| {
                                found
                                    .result
                                    .hits
                                    .binary_search_by_key(&resume.selection.start, |hit| {
                                        hit.range.start
                                    })
                                    .ok()
                                    .filter(|&i| found.result.hits[i].range == resume.selection)
                            }),
                            range: resume.selection,
                        });
                    }
                    if panel.open && this.visible {
                        this.queue_frame(window, cx);
                        cx.notify();
                    }
                }
                this.drive_search(scope, window, cx);
                this.drive_navigation(scope, window, cx);
            });
        })
        .detach();
    }

    fn current_search(&self, scope: SearchScope) -> Option<&PublishedSearch> {
        let published = self.search.panel(scope)?.published.as_ref()?;
        (self.search_stamp(scope) == Some(published.stamp)).then_some(published)
    }

    pub(super) fn cancel_search_navigation(&mut self, cx: &mut App) {
        self.cancel_search_navigation_except(None, cx);
    }

    fn cancel_search_navigation_except(&mut self, keep: Option<SearchScope>, cx: &mut App) {
        for panel in self
            .search
            .panels
            .iter_mut()
            .flatten()
            .filter(|panel| Some(panel.scope) != keep)
        {
            if panel.hidden_find {
                panel.hidden_find = false;
                panel.invalidate(cx);
            }
            if let Some(cancel) = &panel.navigation_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            panel.steps.clear();
            panel.resume = None;
        }
    }

    pub(super) fn clear_search_selection(&mut self, cx: &mut App) {
        self.cancel_search_navigation(cx);
        for panel in self.search.panels.iter_mut().flatten() {
            panel.selected = None;
        }
    }

    fn select_query_matches(
        &mut self,
        scope: SearchScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible || self.busy.is_some() {
            return;
        }
        let SearchScope::Pane(side) = scope else {
            return;
        };
        self.refresh_search_caret(side, true, window, cx);
        let Some(found) = self.current_search(scope) else {
            return;
        };
        if found.result.truncated || found.result.hits.len() > SELECTION_LIMIT {
            self.selection_limit_notice(cx);
            return;
        }
        let pane = self.pane(side);
        if !pane.text_is_committed(cx) || geometry::composing(&pane.editor, window, cx) {
            return;
        }
        let ranges = found
            .result
            .hits
            .iter()
            .map(|hit| hit.range.clone())
            .collect();
        self.install_match_selections(side, ranges, window, cx);
    }

    fn match_index(&self, scope: SearchScope, forward: bool, cx: &App) -> Option<usize> {
        let found = self.current_search(scope)?;
        let hits = &found.result.hits;
        if hits.is_empty() {
            return None;
        }
        let selection = self.pane(self.active).editor.read(cx).selected_range();
        if let Some(index) = self
            .search
            .panel(scope)?
            .selected
            .as_ref()
            .filter(|hit| hit.side == self.active && hit.range == selection)
            .and_then(|hit| hit.preview_index)
        {
            return Some(if forward {
                (index + 1) % hits.len()
            } else {
                (index + hits.len() - 1) % hits.len()
            });
        }
        let caret = selection.start;
        let slot = found.stamp.input(self.active);
        if let Some(slot) = slot {
            let start = hits.partition_point(|hit| {
                hit.input < slot
                    || (hit.input == slot
                        && if forward {
                            hit.range.start < caret
                        } else {
                            hit.range.start <= caret
                        })
            });
            return Some(if forward {
                start % hits.len()
            } else {
                start.checked_sub(1).unwrap_or(hits.len() - 1)
            });
        }
        Some(if forward { 0 } else { hits.len() - 1 })
    }

    pub(super) fn next_match(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.focused_search(window, cx).unwrap_or_else(|| {
            let editor = self.focused_editor(window, cx);
            let pane = SearchScope::Pane(editor.unwrap_or(self.active));
            if editor.is_some() && self.search_open(pane) {
                pane
            } else if self.find_all_open() {
                SearchScope::All
            } else if editor.is_none() && self.search_open(self.search.last) {
                self.search.last
            } else {
                pane
            }
        });
        self.next_match_in(scope, forward, window, cx);
    }

    fn next_match_in(
        &mut self,
        scope: SearchScope,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible || matches!(self.busy, Some(Busy::Replacing)) {
            return;
        }
        self.search.last = scope;
        self.cancel_search_navigation_except(Some(scope), cx);
        if let SearchScope::Pane(side) = scope {
            let Some(target) = self.search_target(scope) else {
                return;
            };
            if self.search.panel(scope).is_none_or(|panel| {
                panel.target != target
                    || (!panel.open && !panel.searching && panel.published.is_none())
            }) {
                self.active = side;
                let panel = self.set_search_target(scope, target, window, cx);
                if panel.query.read(cx).value().is_empty() {
                    self.open_search(scope, false, window, cx);
                    return;
                }
                panel.hidden_find = !panel.open;
                self.schedule_search(scope, true, window, cx);
            }
            self.refresh_search_caret(side, true, window, cx);
        }
        let Some(panel) = self.search.panel_mut(scope).filter(|panel| panel.active()) else {
            return;
        };
        if panel.steps.len() < NAVIGATION_QUEUE_LIMIT
            && (panel.searching
                || panel.published.as_ref().is_some_and(|found| {
                    !found.result.hits.is_empty() || (panel.hidden_find && found.pane.is_some())
                }))
        {
            panel.steps.push_back(forward);
        }
        self.drive_navigation(scope, window, cx);
    }

    fn drive_navigation(
        &mut self,
        scope: SearchScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let SearchScope::Pane(side) = scope {
            self.refresh_search_caret(side, true, window, cx);
        }
        let Some(panel) = self.search.panel(scope) else {
            return;
        };
        if panel.navigation_cancel.is_some()
            || panel.steps.is_empty()
            || matches!(self.busy, Some(Busy::Replacing))
        {
            return;
        }
        if !self.visible {
            self.search.panel_mut(scope).unwrap().steps.clear();
            return;
        }
        let Some(found) = self.current_search(scope) else {
            if !panel.searching {
                self.search.panel_mut(scope).unwrap().steps.clear();
            }
            return;
        };
        if found.result.hits.is_empty() && !panel.hidden_find {
            self.search.panel_mut(scope).unwrap().steps.clear();
            return;
        }
        let stamp = found.stamp;
        let hidden = panel.hidden_find;
        if scope == SearchScope::All && found.workspace.is_none() {
            let steps = std::mem::take(&mut self.search.panel_mut(scope).unwrap().steps);
            for forward in steps {
                if let Some(index) = self.match_index(scope, forward, cx) {
                    self.reveal_match(scope, index, window, cx);
                }
            }
            return;
        }
        let (pane, workspace) = (found.pane.clone(), found.workspace.clone());
        let side = match scope {
            SearchScope::Pane(side) => side,
            SearchScope::All => self.active,
        };
        let editor = &self.pane(side).editor;
        if stamp.input(side).is_some()
            && (geometry::composing(editor, window, cx) || !self.pane(side).text_is_committed(cx))
        {
            self.search.panel_mut(scope).unwrap().steps.clear();
            return;
        }
        let selection = editor.read(cx).selected_range();
        let selected = panel
            .selected
            .as_ref()
            .is_some_and(|hit| hit.side == side && hit.range == selection);
        let panel = self.search.panel_mut(scope).unwrap();
        let query_id = panel.query.entity_id();
        let forward = panel.steps.pop_front().unwrap();
        let navigate = if let Some(source) = pane {
            Navigation::Pane(source, selection.clone(), selected && selection.is_empty())
        } else if let Some(source) = workspace {
            let origin = stamp.input(side).map(|input| {
                if selected {
                    SearchOrigin::Match(SearchHit {
                        input,
                        range: selection.clone(),
                    })
                } else {
                    SearchOrigin::Caret {
                        input,
                        offset: selection.start,
                    }
                }
            });
            Navigation::Workspace(source, origin)
        } else {
            return;
        };
        panel.error = None;
        let token = Arc::new(AtomicBool::new(false));
        panel.navigation_cancel = Some(token.clone());
        let cancel = token.clone();
        let work = cx.background_spawn(async move {
            let control = SearchControl::new(&cancel, SEARCH_TIMEOUT);
            match navigate {
                Navigation::Pane(source, cursor, skip_empty) => source
                    .navigate(cursor, skip_empty, forward, &control)
                    .map(|range| range.map(|range| SearchHit { input: 0, range })),
                Navigation::Workspace(source, origin) => source.navigate(origin, forward, &control),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(current_scope) = this.search.scope_for(query_id) else {
                    return;
                };
                this.search
                    .panel_mut(current_scope)
                    .unwrap()
                    .navigation_cancel = None;
                if this.visible
                    && !token.load(Ordering::Relaxed)
                    && current_scope == scope
                    && this.search_stamp(scope) == Some(stamp)
                    && (scope != SearchScope::All || this.active == side)
                    && (!hidden || this.focused_editor(window, cx) == Some(side))
                    && this.pane(side).editor.read(cx).selected_range() == selection
                {
                    match result {
                        Ok(Some(hit)) => {
                            this.reveal_search_hit(scope, hit, window, cx);
                        }
                        Ok(None) | Err(SearchError::Cancelled) => {}
                        Err(error) => {
                            let panel = this.search.panel_mut(scope).unwrap();
                            panel.steps.clear();
                            panel.error = Some(search_error(error));
                            cx.notify();
                        }
                    }
                }
                this.drive_navigation(current_scope, window, cx);
            });
        })
        .detach();
    }

    fn reveal_match(
        &mut self,
        scope: SearchScope,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.current_search(scope) else {
            return;
        };
        let Some(hit) = found.result.hits.get(index) else {
            return;
        };
        let Some(side) = found.stamp.side(hit.input) else {
            return;
        };
        self.reveal_search_range(scope, side, hit.range.clone(), Some(index), window, cx);
    }

    fn reveal_pane_match(
        &mut self,
        side: Side,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = SearchScope::Pane(side);
        if let Some(input) = self.search_stamp(scope).and_then(|stamp| stamp.input(side)) {
            self.reveal_search_hit(scope, SearchHit { input, range }, window, cx);
        }
    }

    fn reveal_search_hit(
        &mut self,
        scope: SearchScope,
        hit: SearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.current_search(scope) else {
            return;
        };
        let Some(side) = found.stamp.side(hit.input) else {
            return;
        };
        let hits = &found.result.hits;
        let index = hits
            .binary_search_by_key(&(hit.input, hit.range.start), |hit| {
                (hit.input, hit.range.start)
            })
            .ok()
            .filter(|&i| hits[i].range == hit.range);
        self.reveal_search_range(scope, side, hit.range, index, window, cx);
    }

    fn reveal_search_range(
        &mut self,
        scope: SearchScope,
        side: Side,
        range: Range<usize>,
        preview_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keep_focus = self.focused_search(window, cx).is_some();
        if !self.show_text_location(side, range.clone(), !keep_focus, window, cx) {
            return;
        }
        self.search.panel_mut(scope).unwrap().selected = Some(SelectedMatch {
            side,
            range,
            preview_index,
        });
        cx.notify();
    }

    pub(super) fn cancel_pending_replacement(&self) {
        for cancel in self
            .search
            .panels
            .iter()
            .flatten()
            .filter_map(|panel| panel.replace_cancel.as_ref())
        {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn replace_match(
        &mut self,
        scope: SearchScope,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible || self.busy.is_some() {
            return;
        }
        let SearchScope::Pane(side) = scope else {
            return;
        };
        self.refresh_search_caret(side, true, window, cx);
        let Some(panel) = self.search.panel(scope).filter(|panel| panel.open) else {
            return;
        };
        if self.pane(side).readonly() || !self.editors_committed(window, cx) {
            return;
        }
        let Some(found) = self.current_search(scope) else {
            return;
        };
        let Some((_, version)) = found.stamp.docs[0] else {
            return;
        };
        let editor = self.pane(side).editor.read(cx);
        let selection = editor.selected_range();
        let reversed = editor.is_selection_reversed();
        let Some(source) = found.pane.clone() else {
            return;
        };
        let stamp = found.stamp;
        let pattern = found.pattern.clone();
        let value = panel.replacement.read(cx).value();
        let expected_value = panel.replacement.read(cx).text().clone();
        let token = Arc::new(AtomicBool::new(false));
        let query_id = panel.query.entity_id();
        self.cancel_search_navigation_except(Some(scope), cx);
        let panel = self.search.panel_mut(scope).unwrap();
        panel.replace_cancel = Some(token.clone());
        panel.steps.clear();
        if let Some(cancel) = &panel.navigation_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.busy = Some(Busy::Replacing);
        let state = self.state.clone();
        let original_selection = selection.clone();
        let check_token = token.clone();
        let work = cx.background_spawn(async move {
            let control = SearchControl::new(&token, REPLACE_TIMEOUT);
            let mut points = text_tools::ReplacementSelection::new(original_selection.clone());
            let (plan, next_selected) = if all {
                let plan = text_tools::prepare_replacement_tracking(
                    &state,
                    version,
                    &pattern,
                    &value,
                    None,
                    Some(&mut points),
                    &control,
                )?;
                if !points.matched {
                    return Ok(ReplaceWork::NoChange);
                }
                (plan, false)
            } else {
                use text_tools::CurrentReplacement;
                match source.replace_current(original_selection, &value, &control)? {
                    CurrentReplacement::Edit {
                        plan,
                        next,
                        identical,
                    } => {
                        let old = points.after;
                        points.map_change(
                            old,
                            &(plan.edit.from..plan.edit.to),
                            plan.edit.insert.len(),
                        );
                        let next_selected = next.is_some();
                        if let Some(next) = next {
                            let mut mapped = text_tools::ReplacementSelection::new(next);
                            mapped.map_change(
                                mapped.after,
                                &(plan.edit.from..plan.edit.to),
                                plan.edit.insert.len(),
                            );
                            points.after = mapped.after;
                        }
                        ((!identical).then_some(plan), next_selected)
                    }
                    CurrentReplacement::Reveal(range) => return Ok(ReplaceWork::Reveal(range)),
                    CurrentReplacement::Partial(next) => {
                        return Ok(ReplaceWork::SkippedPartial(next));
                    }
                    CurrentReplacement::NoMatch => return Ok(ReplaceWork::NoChange),
                }
            };
            Ok::<_, SearchError>(ReplaceWork::Edit {
                plan,
                points,
                next_selected,
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let plan = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                cx.notify();
                let Some(current_scope) = this.search.scope_for(query_id) else {
                    return;
                };
                this.search.panel_mut(current_scope).unwrap().replace_cancel = None;
                if check_token.load(Ordering::Relaxed)
                    || !this.visible
                    || current_scope != scope
                    || this.search_stamp(scope) != Some(stamp)
                    || !crate::delta::same_snapshot(
                        this.search
                            .panel(scope)
                            .unwrap()
                            .replacement
                            .read(cx)
                            .text(),
                        &expected_value,
                    )
                    || this.pane(side).readonly()
                    || this.pane(side).editor.read(cx).selected_range() != selection
                    || this.pane(side).editor.read(cx).is_selection_reversed() != reversed
                    || !this.editors_committed(window, cx)
                {
                    return;
                }
                match plan {
                    Ok(ReplaceWork::Edit {
                        plan,
                        points,
                        next_selected,
                    }) => {
                        let written = DocumentVersion {
                            id: version.id,
                            version: version.version + 1,
                        };
                        let pane = &mut this.panes[side.index()];
                        pane.cursors.mark(false);
                        let [a, b] = points.after;
                        let range = a.min(b)..a.max(b);
                        let direction = (!next_selected && reversed) ^ (a > b);
                        let Some(ReplacementPlan {
                            edit,
                            count,
                            endings,
                        }) = plan
                        else {
                            let [a, b] = points.redo;
                            pane.selections.remember_equal_replacement(
                                selection,
                                reversed,
                                a.min(b)..a.max(b),
                                reversed ^ (a > b),
                            );
                            pane.editor.update(cx, |editor, cx| {
                                editor.set_selected_range_with_direction(
                                    range.clone(),
                                    direction,
                                    cx,
                                )
                            });
                            if next_selected {
                                this.reveal_pane_match(side, range, window, cx);
                            }
                            return;
                        };
                        pane.edit_endings.stage(endings);
                        let stock = edit.from + edit.insert.len();
                        let before = pane.committed.clone();
                        let after = pane.editor.update(cx, |editor, cx| {
                            editor.set_selected_range_with_direction(selection, reversed, cx);
                            let text = editor.text();
                            let from = text.byte_to_utf16_idx(edit.from);
                            let to = text.byte_to_utf16_idx(edit.to);
                            editor.replace_text_in_range(Some(from..to), &edit.insert, window, cx);
                            editor.set_selected_range_with_direction(range.clone(), direction, cx);
                            editor.text().clone()
                        });
                        if next_selected {
                            this.search.panel_mut(scope).unwrap().resume = Some(SearchResume {
                                side,
                                version: written,
                                selection: range,
                            });
                        }
                        let [a, b] = points.redo;
                        let direction = reversed ^ (a > b);
                        let range = a.min(b)..a.max(b);
                        pane.selections
                            .remember_edit_selection(before, after, stock, range, direction, cx);
                        this.active = side;
                        cx.defer_in(window, move |this, _, cx| {
                            let expected = this
                                .pane(side)
                                .doc
                                .as_ref()
                                .is_some_and(|doc| DocumentVersion::from(doc) == written);
                            if expected {
                                this.set_notice(
                                    Notice::Info(trf!(
                                        "已替换 {count} 处。",
                                        "Replacements: {count}."
                                    )),
                                    cx,
                                );
                            }
                        });
                    }
                    Ok(ReplaceWork::Reveal(range)) => {
                        this.reveal_pane_match(side, range, window, cx);
                    }
                    Ok(ReplaceWork::SkippedPartial(next)) => {
                        if let Some(range) = next {
                            this.reveal_pane_match(side, range, window, cx);
                        }
                        this.set_notice(Notice::Info(search_error(SearchError::PartialMatch)), cx);
                    }
                    Ok(ReplaceWork::NoChange) => this.set_notice(
                        Notice::Info(tr!("没有需要替换的匹配。", "No matches to replace.").into()),
                        cx,
                    ),
                    Err(SearchError::Cancelled) => {}
                    Err(error) => this.fail(search_error(error), cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn projected_search_marks(
        &self,
        side: Side,
        cx: &App,
    ) -> [Option<ProjectedSearchMarks>; 2] {
        [SearchScope::All, SearchScope::Pane(side)].map(|scope| {
            let panel = self.search.panel(scope).filter(|panel| panel.open)?;
            let stamp = self.current_search(scope)?.stamp;
            let marks = &panel.marks[side.index()];
            let key = marks
                .key
                .as_ref()
                .filter(|key| key.generation == stamp.generation)?;
            let mut projected = marks.projected.clone()?;
            projected.selected = key
                .selected
                .as_ref()
                .filter(|range| {
                    panel
                        .selected
                        .as_ref()
                        .is_some_and(|hit| hit.side == side && &hit.range == *range)
                        && self.pane(side).editor.read(cx).selected_range() == **range
                })
                .cloned();
            Some(projected)
        })
    }

    pub(super) fn paint_search_marks(
        &mut self,
        projection: Option<&Arc<Rows>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stamps = SearchScope::ALL.map(|scope| {
            self.search.panel(scope).filter(|panel| panel.open)?;
            self.current_search(scope).map(|found| found.stamp)
        });
        if stamps.iter().all(Option::is_none) {
            return;
        }
        let mut bounds_by_side = [None, None, None];
        for &side in self.sides() {
            if !stamps
                .iter()
                .flatten()
                .any(|stamp| stamp.input(side).is_some())
            {
                continue;
            }
            let state = self.pane(side).editor.read(cx);
            if let Some(bytes) =
                projection.and_then(|rows| self.projected_byte_range(side, rows, state, window))
            {
                bounds_by_side[side.index()] = Some((bytes, true));
                continue;
            }
            let text = state.text();
            let to_byte = |row: usize| {
                if row >= text.lines_len() {
                    text.len()
                } else {
                    text.line_start_offset(row)
                }
            };
            bounds_by_side[side.index()] = state
                .visible_row_range()
                .map(|rows| (to_byte(rows.start)..to_byte(rows.end), false));
        }
        let palette = Palette::current(cx);
        let mut redraw_projection = false;
        for (scope, stamp) in SearchScope::ALL.into_iter().zip(stamps) {
            let Some(stamp) = stamp else { continue };
            redraw_projection |=
                self.paint_search_scope(scope, stamp, &bounds_by_side, palette, window, cx);
        }
        if redraw_projection {
            cx.notify();
        }
    }

    fn paint_search_scope(
        &mut self,
        scope: SearchScope,
        stamp: SearchStamp,
        bounds_by_side: &[Option<(Range<usize>, bool)>; 3],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let panel = self.search.panel_mut(scope).unwrap();
        let found = panel.published.as_ref().unwrap();
        let mut targets = [None; 3];
        let mut redraw_projection = false;
        for (i, (side, _)) in stamp.docs.into_iter().flatten().enumerate() {
            let Some((bounds, projected)) = bounds_by_side[side.index()].clone() else {
                continue;
            };
            let editor = &self.panes[side.index()].editor;
            let state = editor.read(cx);
            let preview = &found.result.hits;
            let page = if found.result.truncated
                && !bounds.is_empty()
                && preview.last().is_some_and(|hit| {
                    hit.input < i || (hit.input == i && bounds.end > hit.range.end)
                }) {
                let page = panel.pane_views[side.index()].as_ref().filter(|view| {
                    view.stamp.search == found.stamp
                        && view.stamp.side == side
                        && view.stamp.start == bounds.start
                        && view.stamp.end >= bounds.end
                });
                if page.is_none() {
                    targets[side.index()] = Some(ViewStamp {
                        search: found.stamp,
                        side,
                        start: bounds.start,
                        end: bounds.end,
                    });
                }
                page
            } else {
                None
            };
            let hits = page.map_or(preview, |page| &page.hits);
            let start = hits.partition_point(|hit| {
                hit.input < i || (hit.input == i && hit.range.end <= bounds.start)
            });
            let end = hits.partition_point(|hit| {
                hit.input < i || (hit.input == i && hit.range.start < bounds.end)
            });
            let marks = &mut panel.marks[side.index()];
            let visible = if bounds.is_empty() {
                0..0
            } else {
                start..end.max(start).min(start + PAINT_HIT_LIMIT)
            };
            let selected = panel
                .selected
                .as_ref()
                .filter(|hit| {
                    hit.side == side
                        && !hit.range.is_empty()
                        && hit.range == state.selected_range()
                        && hit.range.start < bounds.end
                        && hit.range.end > bounds.start
                })
                .map(|hit| hit.range.clone());
            let key = MarkKey {
                generation: found.stamp.generation,
                selected: selected.clone(),
                visible: visible.clone(),
                page: page.map(|page| page.stamp),
                color: palette.changed,
                projected,
            };
            if marks.key.as_ref() == Some(&key) {
                continue;
            }
            marks.key = Some(key);
            if visible.is_empty()
                && selected.is_none()
                && marks.collection.is_none()
                && marks.projected.is_none()
            {
                continue;
            }
            let style = |range, is_selected| {
                RangeDecoration::new(range)
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(search_fill(palette.changed, is_selected))
            };
            let ranges = &hits[visible];
            let mut styles: Vec<_> = ranges
                .iter()
                .filter(|hit| !hit.range.is_empty())
                .map(|hit| style(hit.range.clone(), selected.as_ref() == Some(&hit.range)))
                .collect();
            // A navigated match may be outside the preview, or a new view may
            // still be scanning. Keep the selected range visible immediately.
            if let Some(selected) = &selected
                && !ranges.iter().any(|hit| &hit.range == selected)
            {
                styles.push(style(selected.clone(), true));
            }
            redraw_projection |= projected || marks.projected.is_some();
            marks.projected = (projected && !styles.is_empty()).then(|| ProjectedSearchMarks {
                ranges: styles.iter().map(|mark| mark.range().clone()).collect(),
                selected,
            });
            if let Some(collection) = &marks.collection {
                collection.set(styles, cx);
            } else {
                marks.collection = Some(editor.update(cx, |editor, cx| {
                    editor.create_range_decorations_collection(styles, cx)
                }));
            }
        }
        self.request_search_view(scope, targets, window, cx);
        redraw_projection
    }

    fn request_search_view(
        &mut self,
        scope: SearchScope,
        targets: ViewBatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = targets.iter().any(Option::is_some).then_some(targets);
        let panel = self.search.panel_mut(scope).unwrap();
        if panel.view_target == target {
            return;
        }
        panel.view_target = target;
        if let Some(cancel) = &panel.view_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(target) = target {
            panel
                .view_pending
                .submit_now(target, cx.background_executor().now());
        } else {
            panel.view_pending.invalidate();
        }
        self.drive_search_view(scope, window, cx);
    }

    fn drive_search_view(
        &mut self,
        scope: SearchScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.current_search(scope) else {
            return;
        };
        let (pane, workspace) = (found.pane.clone(), found.workspace.clone());
        let panel = self.search.panel_mut(scope).unwrap();
        let Some(request) = panel
            .view_pending
            .take_ready(cx.background_executor().now())
        else {
            return;
        };
        let panel_id = panel.query.entity_id();
        let token = Arc::new(AtomicBool::new(false));
        panel.view_cancel = Some(token.clone());
        let work = cx.background_spawn(async move {
            let control = SearchControl::new(&token, SEARCH_TIMEOUT);
            request.revision.map(|view| {
                let stamp = view?;
                let input = stamp.search.input(stamp.side)?;
                let bounds = stamp.start..stamp.end;
                let ranges = if let Some(source) = &workspace {
                    source.visible(input, bounds, &control)
                } else {
                    pane.as_ref()?.visible(bounds, &control)
                }
                .ok()?;
                let hits = ranges
                    .into_iter()
                    .map(|range| SearchHit { input, range })
                    .collect();
                Some(ViewMatches { stamp, hits })
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let output = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(scope) = this.search.scope_for(panel_id) else {
                    return;
                };
                let current = this.search_stamp(scope);
                let panel = this.search.panel_mut(scope).unwrap();
                panel.view_cancel = None;
                let wanted = panel.view_target.filter(|batch| {
                    batch
                        .iter()
                        .flatten()
                        .all(|view| Some(view.search) == current)
                });
                if panel.view_pending.finish(request, wanted) && output.iter().any(Option::is_some)
                {
                    for (cached, new) in panel.pane_views.iter_mut().zip(output) {
                        if new.is_some() {
                            *cached = new;
                        }
                    }
                    this.queue_frame(window, cx);
                }
                this.drive_search_view(scope, window, cx);
            });
        })
        .detach();
    }

    pub(super) fn clear_search_marks(&mut self, cx: &mut App) {
        for scope in SearchScope::ALL {
            if let Some(panel) = self.search.panel_mut(scope) {
                panel.clear_marks(cx);
            }
        }
    }

    pub(super) fn render_search(
        &self,
        scope: SearchScope,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let panel = self.search.panel(scope).filter(|panel| panel.open)?;
        let valid = self.current_search(scope);
        let has_matches = valid.is_some_and(|found| !found.result.hits.is_empty());
        let can_navigate =
            (has_matches || panel.searching) && !matches!(self.busy, Some(Busy::Replacing));
        let replaceable =
            matches!(panel.scope, SearchScope::Pane(side) if !self.pane(side).readonly());
        let status = if panel.searching {
            tr!("正在搜索…", "Searching…").into()
        } else if let Some(error) = &panel.error {
            error.clone()
        } else if let Some(found) = valid {
            let count = found.result.hits.len();
            match panel.selected.as_ref().filter(|selected| {
                (scope != SearchScope::All || self.active == selected.side)
                    && self.pane(selected.side).editor.read(cx).selected_range() == selected.range
            }) {
                Some(selected) if selected.preview_index.is_some() => format!(
                    "{} / {count}{}",
                    selected.preview_index.unwrap() + 1,
                    if found.result.truncated { "+" } else { "" }
                ),
                Some(_) => trf!("已定位匹配 · {count}+", "Match selected · {count}+"),
                None if found.result.truncated => trf!("匹配：{count}+", "Matches: {count}+"),
                None if count == 0 => tr!("无匹配", "No matches").into(),
                None => trf!("{count} 个匹配", "Matches: {count}"),
            }
        } else {
            tr!("输入查找内容", "Enter text to find").into()
        };
        let options = panel.options;
        let scoped = matches!(panel.scope, SearchScope::Pane(_));
        let label = match panel.scope {
            SearchScope::Pane(side) => self.side_label(side),
            SearchScope::All => tr!("所有栏", "All panes"),
        };
        let find_row = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&panel.query)
                        .with_size(ControlSize::Small)
                        .aria_label(trf!("查找内容（{label}）", "Search query ({label})")),
                ),
            )
            .child(
                toolbar_icon(
                    "search-previous",
                    tr!("上一个匹配（Shift+F3）", "Previous match (Shift+F3)"),
                    IconName::ChevronUp,
                    can_navigate,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.next_match_in(scope, false, window, cx)
                })),
            )
            .child(
                toolbar_icon(
                    "search-next",
                    tr!("下一个匹配（F3）", "Next match (F3)"),
                    IconName::ChevronDown,
                    can_navigate,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.next_match_in(scope, true, window, cx)
                })),
            )
            .child(
                toolbar_icon(
                    "search-close",
                    tr!("关闭查找（Esc）", "Close find (Esc)"),
                    IconName::Close,
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_search_in(scope, window, cx);
                })),
            );
        let options_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                action("search-scope", label, true)
                    .secondary()
                    .tooltip(tr!("切换查找范围", "Switch search scope"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let scope = if scope == SearchScope::All {
                            SearchScope::Pane(this.active)
                        } else {
                            SearchScope::All
                        };
                        this.open_search(scope, false, window, cx);
                    })),
            )
            .children(
                [
                    (
                        0usize,
                        "Aa",
                        tr!("区分大小写", "Match case"),
                        options.case_sensitive,
                    ),
                    (
                        1,
                        ".*",
                        tr!("正则表达式", "Regular expression"),
                        options.regex,
                    ),
                    (
                        2,
                        tr!("全词", "Whole word"),
                        tr!("全词匹配", "Match whole word"),
                        options.whole_word,
                    ),
                ]
                .into_iter()
                .map(|(index, label, details, enabled)| {
                    let button = action(("search-option", index), label, true)
                        .toggled(enabled)
                        .accessibility_label(details)
                        .tooltip(details);
                    (if enabled {
                        button.primary()
                    } else {
                        button.ghost()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(panel) = this.search.panel_mut(scope).filter(|panel| panel.open)
                        else {
                            return;
                        };
                        let options = &mut panel.options;
                        match index {
                            0 => options.case_sensitive = !options.case_sensitive,
                            1 => options.regex = !options.regex,
                            _ => options.whole_word = !options.whole_word,
                        }
                        this.search_query_changed(scope, window, cx);
                    }))
                }),
            )
            .children(scoped.then(|| {
                action(
                    "search-select-all",
                    tr!("选中全部", "Select all matches"),
                    has_matches && self.busy.is_none(),
                )
                .ghost()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_query_matches(scope, window, cx)
                }))
            }))
            .children(scoped.then(|| {
                action(
                    "search-replace",
                    if panel.show_replace {
                        tr!("收起替换", "Hide replace")
                    } else {
                        tr!("替换", "Replace")
                    },
                    replaceable,
                )
                .ghost()
                .on_click(cx.listener(move |this, _, window, cx| {
                    let Some(panel) = this.search.panel_mut(scope).filter(|panel| panel.open)
                    else {
                        return;
                    };
                    panel.show_replace = !panel.show_replace;
                    if panel.show_replace {
                        panel
                            .replacement
                            .update(cx, |input, cx| input.focus(window, cx));
                    } else {
                        panel.query.update(cx, |input, cx| input.focus(window, cx));
                    }
                    cx.notify();
                }))
            }));
        Some(
            div()
                .track_focus(&panel.focus)
                .flex()
                .flex_col()
                .gap_1()
                .child(find_row)
                .child(options_row)
                .children((scoped && panel.show_replace).then(|| {
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(
                            div().flex_1().min_w(px(116.)).child(
                                Input::new(&panel.replacement)
                                    .with_size(ControlSize::Small)
                                    .aria_label(trf!(
                                        "替换文本（{label}）",
                                        "Replacement text ({label})"
                                    )),
                            ),
                        )
                        .child(
                            action(
                                "replace-one",
                                tr!("替换当前", "Replace current"),
                                replaceable && has_matches && self.busy.is_none(),
                            )
                            .ghost()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.replace_match(scope, false, window, cx)
                                },
                            )),
                        )
                        .child(
                            action(
                                "replace-all",
                                tr!("全部替换", "Replace all"),
                                replaceable && has_matches && self.busy.is_none(),
                            )
                            .ghost()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.replace_match(scope, true, window, cx)
                                },
                            )),
                        )
                }))
                .child(
                    div()
                        .id("search-status")
                        .role(Role::Status)
                        .aria_label(status.clone())
                        .text_xs()
                        .text_color(if panel.error.is_some() {
                            p.removed
                        } else {
                            p.muted
                        })
                        .child(status),
                ),
        )
    }
}

impl SearchStamp {
    fn side(self, input: usize) -> Option<Side> {
        self.docs
            .into_iter()
            .flatten()
            .nth(input)
            .map(|(side, _)| side)
    }

    fn input(self, target: Side) -> Option<usize> {
        self.docs
            .into_iter()
            .flatten()
            .position(|(side, _)| side == target)
    }
}

pub(super) fn search_error(error: SearchError) -> String {
    match error {
        SearchError::Invalid(message) => trf!(
            "搜索表达式无效：{message}",
            "Invalid search expression: {message}"
        ),
        SearchError::Cancelled => tr!("搜索已取消。", "Search canceled.").into(),
        SearchError::Deadline => tr!(
            "搜索耗时过长，请缩小匹配范围。",
            "Search timed out. Narrow the query."
        )
        .into(),
        SearchError::MatchMemory => tr!(
            "正则匹配需要过多内存，请缩小匹配范围。",
            "The expression needs too much matching memory. Narrow the query."
        )
        .into(),
        SearchError::TooLarge => tr!(
            "替换结果过大，未修改文本。",
            "The replacement is too large. The text was left unchanged."
        )
        .into(),
        SearchError::PartialMatch => tr!(
            "已跳过只匹配字符一部分的结果。",
            "Skipped a match that covers only part of a character."
        )
        .into(),
        SearchError::Document(error) => error,
    }
}

#[derive(Default)]
pub(super) struct EditEndings {
    staged: Option<ReplacementEndings>,
    pub(super) staged_copy: Option<Arc<EndingEditReceipt>>,
    history: EditorEndings,
}

impl EditEndings {
    pub(super) fn after_reload(history: EditorEndings) -> Self {
        Self {
            history,
            ..Self::default()
        }
    }

    pub(super) fn stage(&mut self, endings: Option<ReplacementEndings>) {
        self.staged = endings;
    }
}

impl Pane {
    pub(super) fn commit_to_service(
        &mut self,
        state: &AppState,
        revision: DocumentVersion,
        edits: &[Utf8Edit],
        copy: Option<&EndingEditReceipt>,
    ) -> Result<EditResult, String> {
        let replay = (!edits.is_empty())
            .then(|| self.selections.copied_endings_to_replay())
            .flatten();
        let copied_endings = copy.map(|receipt| (receipt, None)).or_else(|| {
            replay
                .as_ref()
                .map(|(receipt, undo)| (receipt.as_ref(), Some(*undo)))
        });
        if let Some((receipt, undo)) = copied_endings
            && let Some(result) = state.apply_native_ending_copy(revision, edits, receipt, undo)?
        {
            if undo.is_none() && result.applied {
                self.edit_endings.history.discard_redo();
            }
            return Ok(result);
        }
        state.apply_editor_edits(
            revision,
            edits,
            &mut self.edit_endings.history,
            self.selections.editor_history(),
            self.edit_endings.staged.take(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::{fmt::Write as _, fs, time::Duration};

    use super::{PAINT_HIT_LIMIT, SearchScope, search_fill};
    use crate::{Notice, Side, workspace_tests::Harness};
    use gpui_kit::{Focusable, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, point, px};

    fn chord(windows: &'static str, mac: &'static str) -> &'static str {
        if cfg!(target_os = "macos") {
            mac
        } else {
            windows
        }
    }

    fn start_projected_find(
        h: &Harness,
        cx: &mut TestAppContext,
        scope: SearchScope,
        query: &str,
        wrap: bool,
        regex: bool,
    ) {
        h.update(cx, |view, window, cx| {
            let display = ccmp_config::native::TextPreferences {
                wrap,
                align_changes: true,
                ..view.display
            };
            view.apply_display(display, window, cx);
            view.open_search(scope, false, window, cx);
            let panel = view.search.as_mut().unwrap();
            panel.options.regex = regex;
            panel
                .query
                .update(cx, |input, cx| input.set_value(query, window, cx));
            view.schedule_search(view.search.last, true, window, cx);
        });
        for _ in 0..6 {
            h.frame(cx);
        }
    }

    #[gpui_test_core::test]
    fn projected_search_colors_each_wrapped_fragment_and_drops_the_previous_query(
        cx: &mut TestAppContext,
    ) {
        let needle = format!("起点{}终点", "中🧪".repeat(38));
        let tail = format!("{needle}\nanchor\n{needle}\nending\n");
        let left = format!("header\n{tail}");
        let right = format!("header\ninserted\nonly-right\n{tail}");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.resize(cx, 620., 600.);
        start_projected_find(&h, cx, SearchScope::All, &needle, true, false);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.current_search(view.search.last)
                    .unwrap()
                    .result
                    .hits
                    .len(),
                4
            );
            let rows = view.projected_rows(cx).unwrap();
            let gap = rows.change(0).unwrap();
            let ordinary = search_fill(crate::ui::Palette::current(cx).changed, false);
            for side in Side::ALL {
                let viewport = view.alignment.measured_viewport(side).unwrap();
                let tints = view.alignment.measured_search(side).unwrap();
                assert!(
                    tints.len() >= 4,
                    "two matches should span multiple displayed fragments"
                );
                assert!(tints.iter().all(|(area, color)| {
                    *color == ordinary
                        && viewport.bounds.contains(&area.center())
                        && !gap.contains(&viewport.row_at(area.center().y))
                }));
            }
        });
        h.press(cx, "f3");
        for _ in 0..3 {
            h.frame(cx);
        }
        h.update(cx, |view, window, cx| {
            let current = search_fill(crate::ui::Palette::current(cx).changed, true);
            let panel = view.search.as_ref().unwrap();
            assert!(panel.input_has_focus(window, cx));
            let first = "header\n".len();
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                first..first + needle.len()
            );
            let selected = view.alignment.measured_search(Side::Left).unwrap();
            let mut pieces = selected.iter().filter(|(_, color)| *color == current);
            let (first, _) = pieces
                .next()
                .expect("selected hit should use its own color");
            assert!(pieces.any(|(piece, _)| piece.top() > first.top()));
            assert!(selected.iter().any(|(_, color)| *color != current));
            assert!(
                view.alignment
                    .measured_search(Side::Right)
                    .unwrap()
                    .iter()
                    .all(|(_, color)| *color != current)
            );
        });

        h.update(cx, |view, window, cx| {
            let query = view.search.as_ref().unwrap().query.clone();
            query.update(cx, |input, cx| input.set_value("not present", window, cx));
            view.schedule_search(view.search.last, false, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, _| {
            assert!(view.current_search(view.search.last).is_none());
            for side in Side::ALL {
                assert!(view.alignment.measured_search(side).unwrap().is_empty());
            }
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.press(cx, "escape");
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert!(!view.search.as_ref().unwrap().open);
            assert!(
                view.pane(Side::Left)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), left);
        assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), right);
    }

    #[gpui_test_core::test]
    fn projected_search_skips_an_empty_side_and_fetches_visible_matches_beyond_the_preview(
        cx: &mut TestAppContext,
    ) {
        let mut left = String::new();
        for row in 0..6_100 {
            writeln!(left, "行🧪{row:05}").unwrap();
        }
        let line = "行🧪00000\n".len();
        let right = format!(
            "{}{}{}",
            &left[..line],
            "right-only spacer\n".repeat(88),
            &left[line..]
        );
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        start_projected_find(
            &h,
            cx,
            SearchScope::Pane(Side::Left),
            r"(?<=行)🧪",
            false,
            true,
        );
        let viewport = h.update(cx, |view, _, _| {
            let result = &view.current_search(view.search.last).unwrap().result;
            assert!(result.truncated && result.hits.len() == 5_000);
            assert!(
                !view
                    .alignment
                    .measured_search(Side::Left)
                    .unwrap()
                    .is_empty()
            );
            view.alignment.measured_viewport(Side::Left).unwrap()
        });
        h.visual(cx).simulate_event(ScrollEvent {
            position: viewport.bounds.center(),
            delta: ScrollDelta::Pixels(point(px(0.), viewport.line_height * -32.)),
            ..Default::default()
        });
        for _ in 0..4 {
            h.frame(cx);
        }
        let at = 5_500 * line + "行".len();
        h.update(cx, |view, window, cx| {
            let rows = view.projected_rows(cx).unwrap();
            let editor = &view.pane(Side::Left).editor;
            assert_eq!(
                view.projected_byte_range(Side::Left, &rows, editor.read(cx), window),
                Some(0..0)
            );
            assert!(
                view.alignment
                    .measured_search(Side::Left)
                    .unwrap()
                    .is_empty()
            );
            assert!(view.search.as_ref().unwrap().view_target.is_none());
            editor.update(cx, |editor, cx| editor.set_selected_range(at..at, cx));
        });
        h.press(cx, "f3");
        for _ in 0..6 {
            h.frame(cx);
        }
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_ref().unwrap();
            let selected = panel
                .selected
                .as_ref()
                .expect("a match beyond the preview should be selectable");
            assert_eq!(selected.range, at..at + "🧪".len());
            assert_eq!(selected.preview_index, None);
            let rows = view.projected_rows(cx).unwrap();
            let editor = view.pane(Side::Left).editor.read(cx);
            let visible = view
                .projected_byte_range(Side::Left, &rows, editor, window)
                .unwrap();
            let page = panel.pane_views[Side::Left.index()]
                .as_ref()
                .expect("search should refill the visible region");
            assert_eq!(page.stamp.start..page.stamp.end, visible);
            assert!(page.hits.iter().any(|hit| hit.range.start == at + line));
            let viewport = view.alignment.measured_viewport(Side::Left).unwrap();
            let visual_row = rows.visual(Side::Left.index(), 5_500).unwrap();
            assert!((viewport.top + viewport.page() / 2. - visual_row as f64 - 0.5).abs() < 0.1);
            assert_eq!(
                viewport.top,
                view.alignment.measured_viewport(Side::Right).unwrap().top
            );
            let tints = view.alignment.measured_search(Side::Left).unwrap();
            let palette = crate::ui::Palette::current(cx);
            assert!(
                tints
                    .iter()
                    .any(|(_, color)| *color == search_fill(palette.changed, true))
            );
            assert!(
                tints
                    .iter()
                    .any(|(_, color)| *color == search_fill(palette.changed, false))
            );
            assert!(
                view.alignment
                    .measured_search(Side::Right)
                    .unwrap()
                    .is_empty()
            );
            assert!(!view.has_unsaved(cx));
        });
    }

    #[gpui_test_core::test]
    fn select_query_matches_edits_only_the_active_pane_and_keeps_mixed_endings(
        cx: &mut TestAppContext,
    ) {
        let original = "tag:甲🧪\r\nskip:乙🧪\ntag:乙🧪\rtag:丙🧪";
        let right = "tag:甲🧪\n";
        let h = Harness::open(cx, original.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            view.open_search(SearchScope::Pane(Side::Left), false, window, cx);
            let panel = view.search.as_mut().unwrap();
            panel.options.regex = true;
            panel.query.update(cx, |input, cx| {
                input.set_value(r"(?<=tag:)[甲乙丙]🧪", window, cx);
            });
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        let active_match = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                let editor = view.pane(Side::Left).editor.read(cx);
                editor.text().slice(editor.selected_range()).to_string()
            })
        };
        h.press(cx, chord("ctrl-g", "cmd-g"));
        assert_eq!(active_match(cx), "甲🧪");
        h.press(cx, chord("ctrl-shift-g", "cmd-shift-g"));
        assert_eq!(active_match(cx), "丙🧪");
        h.update(cx, |view, window, cx| {
            assert_eq!(
                view.current_search(view.search.last)
                    .unwrap()
                    .result
                    .hits
                    .len(),
                3
            );
            view.select_query_matches(view.search.last, window, cx);
            assert!(
                view.pane(Side::Left)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            assert!(!view.has_unsaved(cx));
        });
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "新", window, cx);
        });
        let edited = "tag:新\nskip:乙🧪\ntag:新\ntag:新";
        h.assert_text(cx, Side::Left, edited);
        h.assert_text(cx, Side::Right, right);
        h.press(cx, chord("ctrl-z", "cmd-z"));
        h.assert_text(
            cx,
            Side::Left,
            &original.replace("\r\n", "\n").replace('\r', "\n"),
        );
        h.press(cx, chord("ctrl-y", "cmd-shift-z"));
        h.assert_text(cx, Side::Left, edited);
        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        assert_eq!(
            fs::read_to_string(&h.paths[0]).unwrap(),
            "tag:新\r\nskip:乙🧪\ntag:新\rtag:新"
        );
        assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), right);
    }

    #[gpui_test_core::test]
    fn add_next_occurrence_wraps_and_escape_restarts_from_the_primary_selection(
        cx: &mut TestAppContext,
    ) {
        let original = "猫 dog\n猫 doggie\n猫 dog\n猫 dog\n";
        let h = Harness::open(cx, original.as_bytes(), b"right\n");
        let third = original.find("dog\n猫 dog\n").unwrap();
        let editor_key = chord("ctrl-d", "cmd-d");
        let select = |cx: &mut TestAppContext, range| {
            h.update(cx, |view, window, cx| {
                view.focus_active(window, cx);
                view.pane(Side::Left)
                    .editor
                    .update(cx, |editor, cx| editor.set_selected_range(range, cx));
            })
        };
        let type_value = |cx: &mut TestAppContext| {
            h.input(cx, Side::Left, |input, window, cx| {
                input.replace_text_in_range(None, "X", window, cx);
            })
        };
        select(cx, third + 1..third + 1);
        h.press(cx, editor_key);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                third..third + 3
            );
        });
        h.press(cx, editor_key);
        h.press(cx, "escape");
        h.press(cx, editor_key);
        type_value(cx);
        h.assert_text(cx, Side::Left, "猫 dog\n猫 doggie\n猫 X\n猫 X\n");
        h.press(cx, chord("ctrl-z", "cmd-z"));
        h.assert_text(cx, Side::Left, original);
        select(cx, third..third + 3);
        // Simulate key repeat before the first background request completes.
        h.update(cx, |view, window, cx| {
            for _ in 0..4 {
                view.next_occurrence_or_change(window, cx);
            }
        });
        h.frame(cx);
        type_value(cx);
        h.assert_text(cx, Side::Left, "猫 X\n猫 doggie\n猫 X\n猫 X\n");
    }

    #[gpui_test_core::test]
    fn select_all_literal_keeps_the_primary_and_rejects_changed_selections(
        cx: &mut TestAppContext,
    ) {
        let original = r"🧪\n + 🧪\n + 🧪\N";
        let h = Harness::open(cx, original.as_bytes(), b"right");
        let needle = r"🧪\n";
        let second = needle.len() + 3..2 * needle.len() + 3;
        h.update(cx, |view, window, cx| {
            view.focus_active(window, cx);
            let editor = view.pane(Side::Left).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..needle.len(), cx)
            });
            view.select_all_occurrences(window, cx);
            editor.update(cx, |editor, cx| {
                editor.set_selected_range(second.clone(), cx)
            });
        });
        h.frame(cx);
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "B", window, cx);
        });
        h.assert_text(cx, Side::Left, r"🧪\n + B + 🧪\N");
        h.press(cx, chord("ctrl-z", "cmd-z"));
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range_with_direction(second.clone(), true, cx);
            });
        });
        h.press(cx, chord("ctrl-shift-l", "cmd-shift-l"));
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), second);
            assert!(editor.is_selection_reversed());
        });
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "X", window, cx);
        });
        h.assert_text(cx, Side::Left, r"X + X + 🧪\N");
    }

    #[gpui_test_core::test]
    fn search_multi_selection_cap_leaves_the_original_selection_intact(cx: &mut TestAppContext) {
        let original = "a ".repeat(1001);
        let h = Harness::open(cx, original.as_bytes(), b"right");
        h.update(cx, |view, window, cx| {
            view.open_search(SearchScope::Pane(Side::Left), false, window, cx);
            view.search.as_ref().unwrap().query.update(cx, |input, cx| {
                input.set_value("a", window, cx);
            });
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(2..3, cx));
            view.select_query_matches(view.search.last, window, cx);
            assert!(
                matches!(&view.notice, Some(Notice::Info(message)) if message.contains("1000"))
            );
            assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 2..3);
            assert!(view.search.as_ref().unwrap().input_has_focus(window, cx));
        });
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "B", window, cx);
        });
        h.assert_text(cx, Side::Left, &format!("a B {}", "a ".repeat(999)));
    }

    #[gpui_test_core::test]
    fn cross_pane_search_shortcuts_keep_utf8_positions_and_invalidate_results(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open(cx, "甲🧪 left\n".as_bytes(), "中文🧪 right\n".as_bytes());
        let chord = if cfg!(target_os = "macos") {
            "cmd-shift-f"
        } else {
            "ctrl-shift-f"
        };
        h.press(cx, chord);
        h.update(cx, |view, window, cx| {
            let search = view.search.as_ref().unwrap();
            assert_eq!(search.scope, SearchScope::All);
            assert!(search.input_has_focus(window, cx));
            search
                .query
                .update(cx, |input, cx| input.replace("🧪", window, cx));
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let hits = &view.current_search(view.search.last).unwrap().result.hits;
            assert_eq!(hits[0].range, 3..7);
            assert_eq!(hits[1].range, 6..10);
        });
        h.press(cx, "f3");
        h.update(cx, |view, _, cx| {
            assert_eq!(view.active, Side::Left);
            assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 3..7);
        });
        h.press(cx, "f3");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.active, Side::Right);
            assert_eq!(
                view.pane(Side::Right).editor.read(cx).selected_range(),
                6..10
            );
            assert!(view.search.as_ref().unwrap().input_has_focus(window, cx));
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.replace("乙", window, cx));
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert!(view.current_search(view.search.last).is_none());
            assert_eq!(
                view.pane(Side::Right).editor.read(cx).text(),
                "中文乙 right\n"
            );
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, _, _| {
            assert_eq!(
                view.current_search(view.search.last)
                    .unwrap()
                    .result
                    .hits
                    .len(),
                1
            )
        });
        h.press(cx, "escape");
        h.update(cx, |view, _, _| {
            assert!(!view.search.as_ref().unwrap().open)
        });
    }

    #[gpui_test_core::test]
    fn reopening_find_with_an_invalid_regex_selection_keeps_the_active_query(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open(cx, b"abc [ abc target target", b"");
        let find = chord("ctrl-f", "cmd-f");
        h.press(cx, find);
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_mut().unwrap();
            panel.show_replace = true;
            panel.options.regex = true;
            panel.options.case_sensitive = true;
            panel.options.whole_word = true;
            panel
                .query
                .update(cx, |input, cx| input.set_value("abc", window, cx));
            panel
                .replacement
                .update(cx, |input, cx| input.set_value("replacement", window, cx));
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        let stamp = h.update(cx, |view, _, _| {
            let found = view.current_search(view.search.last).unwrap();
            assert_eq!(found.result.hits.len(), 2);
            found.stamp
        });
        let select = |cx: &mut TestAppContext, range| {
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.set_selected_range(range, cx);
                    editor.focus(window, cx);
                });
            });
        };

        select(cx, 4..5);
        h.press(cx, find);
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_ref().unwrap();
            assert!(panel.input_has_focus(window, cx));
            assert_eq!(panel.query.read(cx).value().as_ref(), "abc");
            assert_eq!(panel.replacement.read(cx).value().as_ref(), "replacement");
            assert!(panel.show_replace);
            assert!(
                panel.options.regex && panel.options.case_sensitive && panel.options.whole_word
            );
            assert_eq!(view.current_search(view.search.last).unwrap().stamp, stamp);
            assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 4..5);
        });

        select(cx, 10..16);
        h.press(cx, find);
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_ref().unwrap();
            assert!(panel.input_has_focus(window, cx));
            assert_eq!(panel.query.read(cx).value().as_ref(), "target");
            assert!(panel.replacement.read(cx).value().is_empty());
            assert_eq!(
                view.current_search(view.search.last).unwrap().result.hits[0].range,
                10..16
            );
            view.search.as_mut().unwrap().options.regex = false;
        });

        select(cx, 4..5);
        h.press(cx, find);
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.search
                    .as_ref()
                    .unwrap()
                    .query
                    .read(cx)
                    .value()
                    .as_ref(),
                "["
            );
            assert_eq!(
                view.current_search(view.search.last).unwrap().result.hits[0].range,
                4..5
            );
        });
        h.assert_text(cx, Side::Left, "abc [ abc target target");
    }

    #[gpui_test_core::test]
    fn closed_find_keeps_each_documents_query_and_follows_a_pane_swap(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"Left left left", b"other right other right");
        let selected = |cx: &mut TestAppContext, side| {
            h.update(cx, |view, _, cx| {
                view.pane(side).editor.read(cx).selected_range()
            })
        };
        for (side, query, replacement) in [
            (Side::Left, "left", "LEFT"),
            (Side::Right, "right", "RIGHT"),
        ] {
            h.update(cx, |view, window, cx| {
                view.open_search(SearchScope::Pane(side), true, window, cx);
                let panel = view.search.as_mut().unwrap();
                assert!(panel.query.read(cx).value().is_empty());
                assert!(panel.replacement.read(cx).value().is_empty());
                panel
                    .query
                    .update(cx, |input, cx| input.set_value(query, window, cx));
                panel
                    .replacement
                    .update(cx, |input, cx| input.set_value(replacement, window, cx));
                panel.options.case_sensitive = side == Side::Left;
                view.schedule_search(view.search.last, true, window, cx);
            });
            h.press(cx, "escape");
        }
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
            view.next_match(true, window, cx);
            view.set_visible(false, cx);
            view.set_visible(true, cx);
        });
        h.frame(cx);
        assert_eq!(selected(cx, Side::Left), 0..0);
        h.press(cx, "f3");
        assert_eq!(selected(cx, Side::Left), 5..9);
        h.press(cx, chord("ctrl-g", "cmd-g"));
        assert_eq!(selected(cx, Side::Left), 10..14);
        h.press(cx, "shift-f3");
        assert_eq!(selected(cx, Side::Left), 5..9);
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_ref().unwrap();
            assert!(!panel.open);
            assert!(panel.published.as_ref().unwrap().result.hits.is_empty());
            assert!(!panel.input_has_focus(window, cx));
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
            view.swap_panes(window, cx);
        });
        h.press(cx, chord("ctrl-f", "cmd-f"));
        h.update(cx, |view, _, cx| {
            let panel = view.search.as_ref().unwrap();
            assert_eq!(panel.scope, SearchScope::Pane(Side::Right));
            assert_eq!(panel.query.read(cx).value().as_str(), "left");
            assert_eq!(panel.replacement.read(cx).value().as_str(), "LEFT");
            assert!(panel.options.case_sensitive);
        });
        h.press(cx, "escape");
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        h.press(cx, "f3");
        assert_eq!(selected(cx, Side::Left), 6..11);
    }

    #[gpui_test_core::test]
    fn find_seeds_a_multiline_selection_and_bounds_it_in_utf16_units(cx: &mut TestAppContext) {
        let prefix = "🧪".repeat(51);
        let text = format!("{prefix}甲🧪\n乙");
        let h = Harness::open(cx, text.as_bytes(), b"other");
        let find = chord("ctrl-f", "cmd-f");
        h.press(cx, find);
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_mut().unwrap();
            panel
                .query
                .update(cx, |input, cx| input.set_value("🧪", window, cx));
            panel
                .replacement
                .update(cx, |input, cx| input.set_value("saved", window, cx));
            panel.options.case_sensitive = true;
        });
        let select = |cx: &mut TestAppContext, range| {
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.set_selected_range(range, cx);
                })
            });
        };
        h.press(cx, "escape");
        select(cx, 0..prefix.len());
        h.press(cx, find);
        h.update(cx, |view, _, cx| {
            let panel = view.search.as_ref().unwrap();
            assert_eq!(panel.query.read(cx).value().as_str(), "🧪");
            assert_eq!(panel.replacement.read(cx).value().as_str(), "saved");
        });
        h.press(cx, "escape");
        select(cx, 0..prefix.len() - "🧪".len());
        h.press(cx, find);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.search
                    .as_ref()
                    .unwrap()
                    .query
                    .read(cx)
                    .value()
                    .as_str(),
                "🧪".repeat(50)
            );
        });
        h.press(cx, "escape");
        select(cx, prefix.len()..text.len());
        h.press(cx, find);
        h.update(cx, |view, _, cx| {
            let panel = view.search.as_ref().unwrap();
            assert_eq!(panel.query.read(cx).value().as_str(), "甲🧪\\n乙");
            assert!(panel.replacement.read(cx).value().is_empty());
            assert!(panel.options.case_sensitive);
            assert_eq!(
                view.current_search(view.search.last).unwrap().result.hits[0].range,
                prefix.len()..text.len()
            );
        });
    }

    #[gpui_test_core::test]
    fn replacement_field_enter_obeys_readonly_and_remains_undoable(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"old old", b"old");
        h.press(cx, chord("ctrl-h", "cmd-alt-f"));
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_mut().unwrap();
            panel
                .query
                .update(cx, |input, cx| input.set_value("old", window, cx));
            panel.replacement.update(cx, |input, cx| {
                input.set_value("new", window, cx);
                input.focus(window, cx);
            });
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        h.press(cx, "enter");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.pane(Side::Left).editor.read(cx).selected_range(), 0..3);
            view.toggle_lock(Side::Left, window, cx);
        });
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "old old");
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "new old");
        h.assert_text(cx, Side::Right, "old");
        h.press(cx, "escape");
        h.press(cx, chord("ctrl-z", "cmd-z"));
        h.assert_text(cx, Side::Left, "old old");
    }

    #[gpui_test_core::test]
    fn floating_find_keeps_the_viewports_and_exposes_a_far_match(cx: &mut TestAppContext) {
        let left = "无匹配\n".repeat(150);
        let before_match = format!("{}{}", "row\n".repeat(100), "x".repeat(800));
        let right = format!("{before_match}🧪\ntail\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.resize(cx, 540., 600.);
        let viewports = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                Side::ALL.map(|side| {
                    let editor = view.pane(side).editor.read(cx);
                    (
                        editor.input_bounds(),
                        editor.scroll_offset(),
                        editor.selected_range(),
                    )
                })
            })
        };
        let before = viewports(cx);
        h.press(cx, chord("ctrl-shift-f", "cmd-shift-f"));
        h.frame(cx);
        assert_eq!(viewports(cx), before);
        let tool = h.update(cx, |view, window, _| {
            let b = view.test_layout.text_tool.get();
            assert!(b.size.width > px(300.) && b.size.height > px(35.));
            assert!(b.left() >= px(0.) && b.right() < window.viewport_size().width);
            b
        });
        // The floating input receives the click; the editors underneath do not.
        h.visual(cx)
            .simulate_click(tool.origin + point(px(30.), px(18.)), Modifiers::default());
        h.frame(cx);
        assert_eq!(viewports(cx), before);
        h.update(cx, |view, window, cx| {
            assert!(view.search.as_ref().unwrap().input_has_focus(window, cx))
        });
        h.visual(cx).simulate_input("🧪");
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let result = &view.current_search(view.search.last).unwrap().result;
            assert_eq!(result.hits.len(), 1);
            assert_eq!(result.hits[0].input, 1);
        });
        h.press(cx, "f3");
        for _ in 0..5 {
            h.frame(cx);
        }
        h.update(cx, |view, window, cx| {
            assert_eq!(view.active, Side::Right);
            let editor = view.pane(Side::Right).editor.read(cx);
            let at = before_match.len();
            assert_eq!(editor.selected_range(), at..at + "🧪".len());
            assert!(editor.scroll_offset().x < px(0.));
            let caret = editor.range_to_bounds(&(at..at)).unwrap();
            assert!(editor.input_bounds().contains(&caret.center()));
            assert!(view.search.as_ref().unwrap().input_has_focus(window, cx));
        });

        // The query and results stay available while the editor takes focus.
        h.visual(cx)
            .simulate_click(before[0].0.center(), Modifiers::default());
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert!(view.find_all_open());
            assert_eq!(view.search.as_ref().unwrap().query.read(cx).value(), "🧪");
            let result = &view.current_search(view.search.last).unwrap().result;
            assert_eq!(result.hits.len(), 1);
            assert_eq!(result.hits[0].input, 1);
            assert!(
                view.pane(Side::Left)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        h.press(cx, chord("ctrl-f", "cmd-f"));
        h.frame(cx);
        // Find in the current pane stays accessible after clicking in the editor.
        h.visual(cx)
            .simulate_click(before[1].0.center(), Modifiers::default());
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let panel = view.search.as_ref().unwrap();
            assert!(panel.open);
            assert_eq!(panel.scope, SearchScope::Pane(Side::Left));
        });
        h.press(cx, chord("ctrl-alt-g", "cmd-alt-g"));
        h.update(cx, |view, _, _| {
            assert!(view.find_all_open());
            assert!(view.search_open(SearchScope::Pane(Side::Left)));
        });
        h.press(cx, "escape");
        h.update(cx, |view, window, cx| {
            assert!(
                view.pane(Side::Right)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            assert!(!view.has_unsaved(cx));
        });
    }

    #[gpui_test_core::test]
    fn full_window_find_keeps_both_visible_panes_and_navigates_past_the_preview(
        cx: &mut TestAppContext,
    ) {
        let row = "行🧪\n";
        let line_count = 6_100;
        let left = row.repeat(line_count);
        let prefix = "right\n";
        let right = format!("{prefix}{left}");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        start_projected_find(&h, cx, SearchScope::All, r"(?<=行)🧪", false, true);
        let left_last = left.len() - 5..left.len() - 1;
        let right_first = prefix.len() + 3..prefix.len() + 7;
        h.update(cx, |view, _, cx| {
            let found = view.current_search(view.search.last).unwrap();
            assert!(found.result.truncated);
            assert_eq!(found.result.hits.len(), 5000);
            assert!(found.result.hits.iter().all(|hit| hit.input == 0));
            let at = left_last.start;
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(at..at, cx));
        });
        h.press(cx, "f3");
        for _ in 0..6 {
            h.frame(cx);
        }
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_ref().unwrap();
            let selected = panel.selected.as_ref().unwrap();
            assert_eq!(selected.side, Side::Left);
            assert_eq!(selected.range, left_last);
            assert_eq!(selected.preview_index, None);
            for (input, side) in [Side::Left, Side::Right].into_iter().enumerate() {
                let page = panel.pane_views[side.index()]
                    .as_ref()
                    .expect("visible matches after cap");
                assert!(!page.hits.is_empty() && page.hits.len() <= PAINT_HIT_LIMIT);
                assert!(page.hits.iter().all(|hit| hit.input == input));
                assert!(!view.alignment.measured_search(side).unwrap().is_empty());
            }
            assert!(panel.input_has_focus(window, cx));
        });
        // The old navigation task must stay canceled even if this tab is
        // immediately selected again before the worker completes.
        h.update(cx, |view, window, cx| {
            view.next_match(true, window, cx);
            assert!(view.search.as_ref().unwrap().navigation_cancel.is_some());
            view.set_visible(false, cx);
            view.set_visible(true, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, _| assert_eq!(view.active, Side::Left));
        h.press(cx, "f3");
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_ref().unwrap();
            let selected = panel.selected.as_ref().unwrap();
            assert_eq!(view.active, Side::Right);
            assert_eq!(selected.side, Side::Right);
            assert_eq!(selected.range, right_first);
            assert!(panel.input_has_focus(window, cx));
        });
        h.press(cx, "shift-f3");
        h.update(cx, |view, _, cx| {
            assert_eq!(view.active, Side::Left);
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                left_last
            );
            assert!(!view.has_unsaved(cx));
        });
        assert_eq!(std::fs::read(&h.paths[0]).unwrap(), left.as_bytes());
        assert_eq!(std::fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }

    #[gpui_test_core::test]
    fn replacement_commands_replay_the_same_directed_selection_as_codemirror(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::input::{Redo, Undo};
        let samples: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/editor-replace-selection.json"
        ))
        .unwrap();
        let large = "尾".repeat(100_000);
        for (sample, suffix) in samples.iter().map(|s| (s, "")).chain(
            samples
                .iter()
                .filter(|s| {
                    s["name"] == "caret inside match"
                        || s["name"] == "forward selection of next original match"
                })
                .map(|s| (s, large.as_str())),
        ) {
            let field = |key: &str| sample[key].as_str().unwrap();
            let pair = |key: &str| [0, 1].map(|i| sample[key][i].as_u64().unwrap() as usize);
            let text = format!("{}{suffix}", field("doc"));
            let after = format!("{}{suffix}", field("after"));
            let h = Harness::open(cx, text.as_bytes(), b"untouched");
            h.update(cx, |view, window, cx| {
                view.open_search(SearchScope::Pane(Side::Left), true, window, cx);
                let panel = view.search.as_mut().unwrap();
                panel.options.regex = sample["regex"].as_bool().unwrap();
                panel.options.case_sensitive = true;
                panel
                    .query
                    .update(cx, |i, cx| i.set_value(field("query"), window, cx));
                panel
                    .replacement
                    .update(cx, |i, cx| i.set_value(field("replacement"), window, cx));
                view.schedule_search(view.search.last, true, window, cx);
            });
            h.frame(cx);
            h.update(cx, |view, window, cx| {
                let [a, b] = pair("initial");
                view.pane(Side::Left).editor.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(a.min(b)..a.max(b), a > b, cx)
                });
                view.replace_match(
                    view.search.last,
                    !sample["single"].as_bool().unwrap_or(false),
                    window,
                    cx,
                );
            });
            for (action, expected_text, expected_range) in [
                (None, &after, "selected"),
                (Some(&Undo as &dyn gpui_kit::Action), &text, "initial"),
                (Some(&Redo as &dyn gpui_kit::Action), &after, "redo"),
            ] {
                if let Some(action) = action {
                    h.update(cx, |view, window, cx| view.edit_action(action, window, cx));
                }
                h.frame(cx);
                h.assert_text(cx, Side::Left, expected_text);
                h.update(cx, |view, _, cx| {
                    let e = view.pane(Side::Left).editor.read(cx);
                    let r = e.selected_range();
                    let actual = if e.is_selection_reversed() {
                        [r.end, r.start]
                    } else {
                        [r.start, r.end]
                    };
                    assert_eq!(
                        actual,
                        pair(expected_range),
                        "{} {expected_range} suffix {}",
                        field("name"),
                        suffix.len()
                    );
                });
            }
        }
    }

    #[gpui_test_core::test]
    fn equal_replacements_share_undo_order_with_typing_and_cut_off_abandoned_redo(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::input::{Redo, Undo};
        let h = Harness::open(cx, b"abc abc", b"other");
        h.update(cx, |view, window, cx| {
            view.open_search(SearchScope::Pane(Side::Left), true, window, cx);
            let panel = view.search.as_mut().unwrap();
            panel
                .query
                .update(cx, |i, cx| i.set_value("abc", window, cx));
            panel
                .replacement
                .update(cx, |i, cx| i.set_value("abc", window, cx));
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        let same = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left)
                    .editor
                    .update(cx, |e, cx| e.set_selected_range(0..3, cx));
                view.replace_match(view.search.last, false, window, cx);
            });
            h.frame(cx);
        };
        let history = |cx: &mut TestAppContext, undo| {
            h.update(cx, |view, window, cx| {
                view.edit_action(if undo { &Undo } else { &Redo }, window, cx)
            });
            h.frame(cx);
        };
        let selection = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.read(cx).selected_range()
            })
        };
        same(cx);
        assert_eq!(selection(cx), 4..7);
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |e, cx| {
                e.focus(window, cx);
                e.set_selected_range(7..7, cx);
            })
        });
        h.press(cx, "x y");
        h.assert_text(cx, Side::Left, "abc abcxy");
        history(cx, true);
        h.assert_text(cx, Side::Left, "abc abc");
        history(cx, true);
        assert_eq!(selection(cx), 0..3);
        history(cx, false);
        assert_eq!(selection(cx), 0..3);
        history(cx, false);
        h.assert_text(cx, Side::Left, "abc abcxy");
        history(cx, true);
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        same(cx);
        assert_eq!(selection(cx), 4..7);
        history(cx, true);
        history(cx, false);
        history(cx, false);
        h.assert_text(cx, Side::Left, "abc abc");
    }

    #[gpui_test_core::test]
    fn queued_replacements_follow_the_visible_tab_field_and_selection(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"old and old", b"other");
        h.update(cx, |view, window, cx| {
            view.open_search(SearchScope::Pane(Side::Left), true, window, cx);
            let panel = view.search.as_mut().unwrap();
            panel
                .query
                .update(cx, |i, cx| i.set_value("old", window, cx));
            panel
                .replacement
                .update(cx, |i, cx| i.set_value("new", window, cx));
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        for change in ["switch-away-and-back", "move-caret", "edit-field"] {
            h.update(cx, |view, window, cx| {
                view.replace_match(view.search.last, true, window, cx);
                assert!(matches!(view.busy, Some(crate::Busy::Replacing)));
                match change {
                    "switch-away-and-back" => {
                        view.set_visible(false, cx);
                        view.set_visible(true, cx);
                    }
                    "move-caret" => view
                        .pane(Side::Left)
                        .editor
                        .update(cx, |e, cx| e.set_selected_range(5..5, cx)),
                    _ => view
                        .search
                        .as_mut()
                        .unwrap()
                        .replacement
                        .update(cx, |i, cx| i.set_value("fresh", window, cx)),
                }
            });
            h.frame(cx);
            h.assert_text(cx, Side::Left, "old and old");
        }
        h.update(cx, |view, window, cx| {
            view.replace_match(view.search.last, true, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, "fresh and fresh");
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"old and old");
    }

    #[gpui_test_core::test]
    fn whole_word_replacement_uses_codemirror_language_boundaries(cx: &mut TestAppContext) {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/editor-search-words.json"
        ))
        .unwrap();
        let scope = SearchScope::Pane(Side::Left);
        for sample in cases {
            let file = sample["file"].as_str().unwrap();
            let text = sample["text"].as_str().unwrap();
            let caret = sample["cursorAfter"]
                .as_str()
                .map_or(0, |prefix| text.find(prefix).unwrap() + prefix.len());
            for regex in [false, true] {
                let h = Harness::open_named(cx, [file, "right.txt"], [text.as_bytes(), b""]);
                h.update(cx, |view, window, cx| {
                    view.pane(Side::Left).editor.update(cx, |editor, cx| {
                        editor.focus(window, cx);
                        editor.set_selected_range(caret..caret, cx);
                    });
                    view.open_search(scope, true, window, cx);
                    let panel = view.search.panel_mut(scope).unwrap();
                    panel.options.whole_word = true;
                    panel.options.regex = regex;
                    panel.query.update(cx, |input, cx| {
                        input.set_value(sample["query"].as_str().unwrap(), window, cx);
                    });
                    panel.replacement.update(cx, |input, cx| {
                        input.set_value(sample["replacement"].as_str().unwrap(), window, cx);
                    });
                    view.schedule_search(scope, true, window, cx);
                });
                h.frame(cx);
                h.update(cx, |view, window, cx| {
                    assert!(view.current_search(scope).is_some(), "{file}, {regex}");
                    view.replace_match(scope, true, window, cx);
                });
                h.frame(cx);
                let expected = sample["expected"].as_str().unwrap();
                assert_eq!(
                    h.update(cx, |view, _, cx| view
                        .pane(Side::Left)
                        .editor
                        .read(cx)
                        .text()
                        .to_string()),
                    expected,
                    "{file}, regex={regex}, caret={caret}"
                );
                assert_eq!(fs::read(&h.paths[0]).unwrap(), text.as_bytes());
            }
        }
    }

    #[gpui_test_core::test]
    fn whole_word_search_updates_when_the_caret_changes_embedded_language(cx: &mut TestAppContext) {
        let text =
            "🧪<div class=\"foo-bar\">$foo foo</div>\n<script>let $foo = 1; let foo = 2;</script>";
        let h = Harness::open_named(cx, ["left.html", "right.txt"], [text.as_bytes(), b""]);
        let scope = SearchScope::Pane(Side::Left);
        let markup_word = text.find("$foo foo").unwrap() + 1;
        let script_start = text.find("let $foo").unwrap();
        let script_word = text.find("foo = 2").unwrap();
        let css_class = text.find("foo-bar").unwrap();
        let offsets = |view: &crate::Workspace| {
            view.current_search(scope)
                .unwrap()
                .result
                .hits
                .iter()
                .map(|hit| hit.range.start)
                .collect::<Vec<_>>()
        };
        h.update(cx, |view, window, cx| {
            view.open_search(scope, true, window, cx);
            let panel = view.search.panel_mut(scope).unwrap();
            panel.options.whole_word = true;
            panel
                .query
                .update(cx, |input, cx| input.set_value("foo", window, cx));
            panel
                .replacement
                .update(cx, |input, cx| input.set_value("bar", window, cx));
            view.schedule_search(scope, true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                offsets(view),
                [markup_word, markup_word + 4, script_start + 5, script_word]
            );
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(script_start..script_start, cx);
            });
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        let cached = h.update(cx, |view, _, cx| {
            assert_eq!(offsets(view), [css_class, markup_word + 4, script_word]);
            let result = view.current_search(scope).unwrap().result.clone();
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(script_word + 3..script_word + 3, cx);
            });
            result
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert!(std::sync::Arc::ptr_eq(
                &cached,
                &view.current_search(scope).unwrap().result
            ));
            view.next_match_in(scope, true, window, cx);
            view.next_match_in(scope, true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let primary = view.pane(Side::Left).editor.read(cx).selected_range();
            assert_eq!(primary, markup_word..markup_word + 3);
            assert_eq!(
                offsets(view),
                [markup_word, markup_word + 4, script_start + 5, script_word]
            );
            view.replace_match(scope, true, window, cx);
        });
        h.frame(cx);
        h.assert_text(
            cx,
            Side::Left,
            "🧪<div class=\"foo-bar\">$bar bar</div>\n<script>let $bar = 1; let bar = 2;</script>",
        );
        assert_eq!(fs::read(&h.paths[0]).unwrap(), text.as_bytes());
    }

    #[gpui_test_core::test]
    fn whole_word_search_uses_plain_rules_in_performance_mode(cx: &mut TestAppContext) {
        for (file, prefix) in [
            ("left.css", ".foo-bar {}\n"),
            ("left.html", "<script>let $foo = 1;</script>\n"),
        ] {
            let text = format!("{prefix}{}", "\n".repeat(100_000));
            let h = Harness::open_named(cx, [file, "right.txt"], [text.as_bytes(), b""]);
            let scope = SearchScope::Pane(Side::Left);
            h.update(cx, |view, window, cx| {
                assert!(crate::display_workspace::fast_view(
                    view.pane(Side::Left).doc.as_ref().unwrap()
                ));
                view.open_search(scope, false, window, cx);
                let panel = view.search.panel_mut(scope).unwrap();
                panel.options.whole_word = true;
                panel
                    .query
                    .update(cx, |input, cx| input.set_value("foo", window, cx));
                view.schedule_search(scope, true, window, cx);
            });
            h.frame(cx);
            let offset = prefix.find("foo").unwrap();
            let stamp = h.update(cx, |view, _, cx| {
                let found = view.current_search(scope).unwrap();
                assert_eq!(found.result.hits.len(), 1);
                assert_eq!(found.result.hits[0].range, offset..offset + 3);
                let stamp = found.stamp;
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.set_selected_range(offset..offset, cx);
                });
                stamp
            });
            cx.executor().advance_clock(Duration::from_millis(80));
            h.frame(cx);
            h.update(cx, |view, _, _| {
                assert_eq!(view.current_search(scope).unwrap().stamp, stamp);
            });
        }
    }

    #[gpui_test_core::test]
    fn whole_word_search_refreshes_after_save_as_changes_the_language(cx: &mut TestAppContext) {
        let text = ".foo-bar {}\n.foo {}";
        let h = Harness::open_named(cx, ["left.txt", "right.txt"], [text.as_bytes(), b""]);
        let scope = SearchScope::Pane(Side::Left);
        let copy = h.paths[0].with_extension("css");
        h.update(cx, |view, window, cx| {
            view.open_search(scope, true, window, cx);
            let panel = view.search.panel_mut(scope).unwrap();
            panel.options.whole_word = true;
            panel
                .query
                .update(cx, |input, cx| input.set_value("foo", window, cx));
            view.schedule_search(scope, true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.current_search(scope).unwrap().result.hits.len(), 2);
            assert!(view.write_targets(
                [(Side::Left, Some(copy.clone()), false, None)],
                window,
                cx
            ));
        });
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let hits = &view.current_search(scope).unwrap().result.hits;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].range, 13..16);
        });
        assert_eq!(fs::read_to_string(copy).unwrap(), text);
    }

    #[gpui_test_core::test]
    fn regex_replace_all_is_one_editor_undo_with_mixed_endings(cx: &mut TestAppContext) {
        let original = "甲1\r\n中间\n乙2\r尾\r\n";
        let h = Harness::open(cx, original.as_bytes(), b"untouched\n");
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-alt-f"
            } else {
                "ctrl-h"
            },
        );
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_mut().unwrap();
            assert_eq!(panel.scope, SearchScope::Pane(Side::Left));
            assert!(panel.show_replace);
            panel.options.regex = true;
            panel.query.update(cx, |input, cx| {
                input.set_value("([甲乙])(\\d)\\n", window, cx)
            });
            panel
                .replacement
                .update(cx, |input, cx| input.set_value("$2$1 ", window, cx));
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            view.replace_match(view.search.last, true, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, "1甲 中间\n2乙 尾\n");
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read_to_string(&h.paths[0]).unwrap()
        };
        assert_eq!(save(cx), "1甲 中间\n2乙 尾\r\n");
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Undo, window, cx)
        });
        h.frame(cx);
        assert_eq!(save(cx), original);
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Redo, window, cx)
        });
        h.frame(cx);
        assert_eq!(save(cx), "1甲 中间\n2乙 尾\r\n");
        assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), "untouched\n");
    }

    #[gpui_test_core::test]
    fn literal_replace_selects_first_skips_partial_and_preserves_encoded_bytes_on_undo(
        cx: &mut TestAppContext,
    ) {
        let original = "\u{feff}🧪ﬃ\r\nfi\rＡＢＣ é\nE\u{301}尾";
        let editor_original = "🧪ﬃ\nfi\nＡＢＣ é\nE\u{301}尾";
        let h = Harness::open(cx, original.as_bytes(), b"fi");
        let configure = |cx: &mut TestAppContext, query: &str, replacement: &str| {
            h.update(cx, |view, window, cx| {
                view.open_search(SearchScope::Pane(Side::Left), true, window, cx);
                let panel = view.search.as_mut().unwrap();
                panel
                    .query
                    .update(cx, |input, cx| input.set_value(query, window, cx));
                panel
                    .replacement
                    .update(cx, |input, cx| input.set_value(replacement, window, cx));
                view.schedule_search(view.search.last, true, window, cx);
            });
            h.frame(cx);
        };
        configure(cx, "fi", "完成");
        let replace = |cx: &mut TestAppContext, all| {
            h.update(cx, |view, window, cx| {
                view.replace_match(view.search.last, all, window, cx)
            });
            h.frame(cx);
        };
        let selected = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.read(cx).selected_range()
            })
        };
        let undo = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                view.edit_action(&gpui_kit::component::input::Undo, window, cx)
            });
            h.frame(cx);
        };
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read(&h.paths[0]).unwrap()
        };

        h.press(cx, "f3");
        assert_eq!(selected(cx), 4..7);
        h.assert_text(cx, Side::Left, editor_original);
        replace(cx, false);
        assert_eq!(selected(cx), 8..10);
        h.assert_text(cx, Side::Left, editor_original);
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
        });
        replace(cx, false);
        assert_eq!(selected(cx), 8..10);
        h.assert_text(cx, Side::Left, editor_original);
        replace(cx, false);
        assert_eq!(
            save(cx),
            "\u{feff}🧪ﬃ\r\n完成\rＡＢＣ é\nE\u{301}尾".as_bytes()
        );
        undo(cx);
        h.assert_text(cx, Side::Left, editor_original);

        configure(cx, "e\u{301}", "重音");
        replace(cx, true);
        h.assert_text(cx, Side::Left, "🧪ﬃ\nfi\nＡＢＣ 重音\n重音尾");
        assert_eq!(
            save(cx),
            "\u{feff}🧪ﬃ\r\nfi\rＡＢＣ 重音\n重音尾".as_bytes()
        );
        undo(cx);
        assert_eq!(save(cx), original.as_bytes());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), b"fi");
    }

    #[gpui_test_core::test]
    fn regex_navigation_and_replace_one_use_advanced_matches_in_the_active_pane(
        cx: &mut TestAppContext,
    ) {
        let original = "🧪tag[甲甲] bad[乙乙]\r\ntag[乙乙]\n";
        let right = "tag[甲甲]\n";
        let h = Harness::open(cx, original.as_bytes(), right.as_bytes());
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-alt-f"
            } else {
                "ctrl-h"
            },
        );
        h.update(cx, |view, window, cx| {
            let panel = view.search.as_mut().unwrap();
            assert_eq!(panel.scope, SearchScope::Pane(Side::Left));
            panel.options.regex = true;
            panel.query.update(cx, |input, cx| {
                input.set_value(r"(?<=tag\[)(?<token>[甲乙])\k<token>(?=\])", window, cx)
            });
            panel
                .replacement
                .update(cx, |input, cx| input.set_value("$1-$$", window, cx));
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(
                view.current_search(view.search.last)
                    .unwrap()
                    .result
                    .hits
                    .len(),
                2
            );
            view.reveal_match(view.search.last, 1, window, cx);
            view.replace_match(view.search.last, false, window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, "🧪tag[甲甲] bad[乙乙]\ntag[乙-$]\n");
        h.assert_text(cx, Side::Right, right);
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Undo, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, "🧪tag[甲甲] bad[乙乙]\ntag[乙乙]\n");
    }

    #[gpui_test_core::test]
    fn pane_search_navigates_and_replaces_past_the_preview_cap(cx: &mut TestAppContext) {
        let row = "行🧪\n";
        let count = 6_100;
        let original = row.repeat(count);
        let h = Harness::open(cx, original.as_bytes(), b"untouched");
        let hit = |i| i * row.len() + 3..i * row.len() + 7;
        let selected = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.read(cx).selected_range()
            })
        };
        h.update(cx, |view, window, cx| {
            view.open_search(SearchScope::Pane(Side::Left), true, window, cx);
            let panel = view.search.as_mut().unwrap();
            panel.options.regex = true;
            panel
                .query
                .update(cx, |input, cx| input.set_value(r"(?<=行)🧪", window, cx));
            panel
                .replacement
                .update(cx, |input, cx| input.set_value("完成", window, cx));
            view.schedule_search(view.search.last, true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            let found = view.current_search(view.search.last).unwrap();
            assert!(found.result.truncated);
            assert_eq!(found.result.hits.len(), 5000);
            let caret = hit(5_500).start;
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(caret..caret, cx));
        });
        h.press(cx, "f3");
        assert_eq!(selected(cx), hit(5_500));
        h.frame(cx);
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let panel = view.search.as_ref().unwrap();
            assert_eq!(panel.selected.as_ref().unwrap().preview_index, None);
            let page = panel.pane_views[Side::Left.index()]
                .as_ref()
                .expect("matches at the new viewport");
            assert!(page.hits.iter().any(|item| item.range == hit(5_501)));
            assert!(page.hits.len() <= super::PAINT_HIT_LIMIT);
        });

        h.press(cx, "shift-f3");
        assert_eq!(selected(cx), hit(5_499));
        h.update(cx, |view, window, cx| {
            view.next_match(true, window, cx);
            view.next_match(true, window, cx);
        });
        h.frame(cx);
        assert_eq!(selected(cx), hit(5_501));

        let last = hit(count - 1);
        h.update(cx, |view, window, cx| {
            view.next_match(true, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(last.start..last.start, cx)
            });
        });
        h.frame(cx);
        assert_eq!(selected(cx), last.start..last.start);
        h.press(cx, "f3");
        assert_eq!(selected(cx), last);
        h.press(cx, "f3");
        assert_eq!(selected(cx), hit(0));
        h.press(cx, "shift-f3");
        assert_eq!(selected(cx), last);

        h.update(cx, |view, window, cx| {
            view.replace_match(view.search.last, false, window, cx)
        });
        h.frame(cx);
        let mut changed = original.clone();
        changed.replace_range(last, "完成");
        h.assert_text(cx, Side::Left, &changed);
        h.assert_text(cx, Side::Right, "untouched");
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        assert_eq!(selected(cx), hit(0));
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Undo, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, &original);
    }
}

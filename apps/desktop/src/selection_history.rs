//! Cursor history around the editor's own text undo and redo groups.

use std::{
    cell::OnceCell,
    collections::VecDeque,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use ccmp_service::{EditorHistory, EndingEditReceipt};
use gpui_kit::{
    component::input::{EditorState, Redo, Rope, Undo},
    *,
};

use super::{Side, Workspace, delta::same_snapshot, geometry};

mod equal_replace;

const HISTORY_LIMIT: usize = 100;
// Retain shared ropes only at text states with cursor history. Charging the
// logical size bounds retention even if a later edit replaces the whole file.
const PARKED_BYTES: usize = 8 * 1024 * 1024;
const PARKED_GROUPS: usize = 32;
const REPLACEMENT_HISTORY_BYTES: usize = 512 * 1024;

#[derive(Default)]
pub(super) struct CursorState {
    pub(super) may_have_more: bool,
    can_restore_more: bool,
    projected: Option<VisibleSelections>,
}

// GPUI exposes only its active selection. Record secondary ranges only when
// this application supplied every range to the editor for this text snapshot.
struct VisibleSelections {
    text: Rope,
    active: Selection,
    others: Arc<[Range<usize>]>,
    directed: OnceCell<Arc<[super::structure::Selection]>>,
}

impl CursorState {
    pub(super) fn mark(&mut self, multi: bool) {
        self.may_have_more = multi;
        self.can_restore_more |= multi;
        self.projected = None;
    }

    pub(super) fn forget_projection(&mut self) -> bool {
        self.projected.take().is_some()
    }

    pub(super) fn projected_others(&self, editor: &EditorState) -> Option<&[Range<usize>]> {
        if !self.may_have_more {
            return Some(&[]);
        }
        let known = self.projected.as_ref()?;
        (same_snapshot(&known.text, editor.text()) && known.active == Selection::read(editor))
            .then_some(known.others.as_ref())
    }

    pub(super) fn describe(
        &mut self,
        editor: &EditorState,
        active: Range<usize>,
        others: Vec<Range<usize>>,
        directed: Option<Arc<[super::structure::Selection]>>,
    ) {
        let selection = Selection::read(editor);
        // If the editor normalized the expected primary range differently,
        // use its own presentation for this complete cursor state.
        if selection.range != active {
            self.mark(true);
            return;
        }
        self.mark(!others.is_empty());
        if !others.is_empty() {
            self.projected = Some(VisibleSelections {
                text: editor.text().clone(),
                active: selection,
                others: others.into(),
                directed: directed.map(OnceCell::from).unwrap_or_default(),
            });
        }
    }

    pub(super) fn structure_others(
        &self,
        editor: &EditorState,
    ) -> Option<Arc<[super::structure::Selection]>> {
        let ranges = self.projected_others(editor)?;
        let known = self.projected.as_ref()?;
        Some(
            known
                .directed
                .get_or_init(|| {
                    ranges
                        .iter()
                        .map(|range| super::structure::Selection::forward(range.clone()))
                        .collect()
                })
                .clone(),
        )
    }
}

gpui_kit::actions!(ccmp_native, [UndoSelection, RedoSelection, ToggleTabFocus]);

#[derive(Default)]
pub(super) enum TabFocus {
    #[default]
    Indent,
    Navigate,
    Temporary {
        until: Instant,
        _on_key: Subscription,
        _expiry: Task<()>,
    },
}

pub(super) fn bind_keys(cx: &mut App) {
    let [undo, redo, focus] = if cfg!(target_os = "macos") {
        ["cmd-u", "cmd-shift-u", "alt-shift-m"]
    } else {
        ["ctrl-u", "alt-u", "ctrl-m"]
    };
    let editor = Some("NativeComparison > (Input && mode == editor)");
    cx.bind_keys([
        KeyBinding::new(undo, UndoSelection, editor),
        KeyBinding::new(redo, RedoSelection, editor),
        KeyBinding::new(focus, ToggleTabFocus, editor),
    ]);
}

#[derive(Clone, PartialEq, Eq, Default)]
struct Selection {
    range: Range<usize>,
    reversed: bool,
}

impl Selection {
    fn read(editor: &EditorState) -> Self {
        Self {
            range: editor.selected_range(),
            reversed: editor.is_selection_reversed(),
        }
    }
}

#[derive(Default)]
struct Branch {
    current: VecDeque<Selection>,
    parked: VecDeque<(Rope, VecDeque<Selection>)>,
    bytes: usize,
}

impl Branch {
    fn push(&mut self, selection: Selection) {
        if self.current.back() != Some(&selection) {
            self.current.push_back(selection);
            if self.current.len() > HISTORY_LIMIT {
                self.current.pop_front();
            }
        }
    }

    fn park(&mut self, text: &Rope) {
        let selections = std::mem::take(&mut self.current);
        if selections.is_empty() || text.len() > PARKED_BYTES {
            return;
        }
        self.bytes += text.len();
        self.parked.push_back((text.clone(), selections));
        while self.bytes > PARKED_BYTES || self.parked.len() > PARKED_GROUPS {
            self.bytes -= self.parked.pop_front().unwrap().0.len();
        }
    }

    fn enter(&mut self, text: &Rope) {
        self.current.clear();
        // GPUI decides what to coalesce. A replay can skip states or revisit
        // one that had no cursor moves. Match against the actual restored text
        // so an older selection cannot be applied to an unrelated buffer.
        let Some(index) = self
            .parked
            .iter()
            .rposition(|(saved, _)| same_snapshot(saved, text) || saved == text)
        else {
            return;
        };
        while self.parked.len() > index + 1 {
            self.bytes -= self.parked.pop_back().unwrap().0.len();
        }
        let (saved, selections) = self.parked.pop_back().unwrap();
        self.bytes -= saved.len();
        self.current = selections;
    }
}

struct Replay {
    undo: bool,
    // Observers can run between the deltas of a single GPUI undo group.
    before: Option<Rope>,
}

struct ReplacementCaret {
    before: Rope,
    after: Rope,
    stock_caret: usize,
    selection: Selection,
}

// A replacement can span tens of MiB. Keep its two content hashes instead
// of pinning the old and new editor ropes beyond GPUI's own undo history.
type TextHashes = [[u8; 32]; 2];

#[derive(Clone)]
enum ReplacementHashes {
    Ready(TextHashes),
    Pending(Arc<std::sync::LazyLock<TextHashes, Box<dyn FnOnce() -> TextHashes + Send + Sync>>>),
}

impl ReplacementHashes {
    fn get(&self) -> &TextHashes {
        match self {
            Self::Ready(hashes) => hashes,
            Self::Pending(hashes) => hashes,
        }
    }
}

#[derive(Clone)]
pub(super) struct LargeReplacement {
    lengths: [usize; 2],
    hashes: ReplacementHashes,
    stock_caret: usize,
}

impl LargeReplacement {
    pub(super) fn fingerprint(before: &Rope, edit: &ccmp_service::Utf8Edit) -> Option<Self> {
        use ccmp_service::text_tools::text_digest;
        let len = before.len() - (edit.to - edit.from) + edit.insert.len();
        (before.len() + len > REPLACEMENT_HISTORY_BYTES).then(|| Self {
            lengths: [before.len(), len],
            stock_caret: edit.from + edit.insert.len(),
            hashes: ReplacementHashes::Ready([
                text_digest(before.slice(..).chunks()),
                text_digest(
                    before
                        .slice(..edit.from)
                        .chunks()
                        .chain(std::iter::once(edit.insert.as_str()))
                        .chain(before.slice(edit.to..).chunks()),
                ),
            ]),
        })
    }
}

struct LargeRedo {
    before: Rope,
    after: Rope,
    stock_caret: usize,
    candidates: Vec<(LargeReplacement, Selection)>,
}

impl LargeRedo {
    fn verify(self) -> Option<Selection> {
        use ccmp_service::text_tools::text_digest;
        let hashes = [
            text_digest(self.before.slice(..).chunks()),
            text_digest(self.after.slice(..).chunks()),
        ];
        self.candidates
            .into_iter()
            .find(|(copy, _)| copy.hashes.get() == &hashes)
            .map(|(_, selection)| selection)
    }
}

impl ReplacementCaret {
    fn size(&self) -> usize {
        self.before.len() + self.after.len()
    }
}

#[derive(Default)]
pub(super) struct SelectionHistory {
    equal_replacements: Option<Box<equal_replace::EqualReplaceHistory>>,
    current: Selection,
    undo: Branch,
    redo: Branch,
    replay: Option<Replay>,
    replacement_carets: VecDeque<ReplacementCaret>,
    replacement_bytes: usize,
    large_replacements: VecDeque<(LargeReplacement, Selection)>,
    selection_revision: u64,
}

impl SelectionHistory {
    pub(super) fn remember_equal_replacement(
        &mut self,
        before: Range<usize>,
        before_reversed: bool,
        redo: Range<usize>,
        redo_reversed: bool,
    ) {
        self.equal_replacements
            .get_or_insert_with(Default::default)
            .record(
                Selection {
                    range: before,
                    reversed: before_reversed,
                },
                Selection {
                    range: redo,
                    reversed: redo_reversed,
                },
                None,
            );
    }

    pub(super) fn remember_ending_copy(
        &mut self,
        before: Range<usize>,
        before_reversed: bool,
        editor: &EditorState,
        receipt: EndingEditReceipt,
    ) {
        self.equal_replacements
            .get_or_insert_with(Default::default)
            .record(
                Selection {
                    range: before,
                    reversed: before_reversed,
                },
                Selection::read(editor),
                Some(receipt),
            );
    }

    pub(super) fn track_edit_order(
        &mut self,
        before: &Rope,
        edits: &[ccmp_service::Utf8Edit],
        event: Option<&gpui_kit::component::input::InputEditsEvent>,
        copy: Option<Arc<EndingEditReceipt>>,
    ) {
        if copy.is_some() {
            self.equal_replacements.get_or_insert_with(Default::default);
        }
        if let Some(history) = &mut self.equal_replacements {
            let undo = self.replay.as_ref().map(|replay| replay.undo);
            if let Some(event) = event {
                history.edits(before, event, undo);
            } else {
                history.recovered(edits, undo);
            }
            if let Some(receipt) = copy {
                history.attach_copy(receipt);
            }
        }
    }

    pub(super) fn copied_endings_to_replay(&self) -> Option<(Arc<EndingEditReceipt>, bool)> {
        let undo = self.replay.as_ref()?.undo;
        let ending = self.equal_replacements.as_ref()?.copy_to_replay(undo)?;
        Some((ending, undo))
    }
    pub(super) fn editor_history(&self) -> EditorHistory {
        match &self.replay {
            Some(replay) if replay.undo => EditorHistory::Undo,
            Some(_) => EditorHistory::Redo,
            None => EditorHistory::Edit,
        }
    }

    pub(super) fn reset(&mut self, editor: &EditorState) {
        *self = Self {
            current: Selection::read(editor),
            ..Self::default()
        };
    }

    pub(super) fn remember_replacement_caret(
        &mut self,
        before: Rope,
        after: Rope,
        stock_caret: usize,
        caret: usize,
    ) {
        self.remember_replacement_selection(before, after, stock_caret, caret..caret, false);
    }

    pub(super) fn remember_replacement_selection(
        &mut self,
        before: Rope,
        after: Rope,
        stock_caret: usize,
        range: Range<usize>,
        reversed: bool,
    ) {
        let item = ReplacementCaret {
            before,
            after,
            stock_caret,
            selection: Selection { range, reversed },
        };
        if item.size() > REPLACEMENT_HISTORY_BYTES {
            return;
        }
        while self.replacement_carets.len() >= PARKED_GROUPS
            || self.replacement_bytes + item.size() > REPLACEMENT_HISTORY_BYTES
        {
            self.replacement_bytes -= self.replacement_carets.pop_front().unwrap().size();
        }
        self.replacement_bytes += item.size();
        self.replacement_carets.push_back(item);
    }

    pub(super) fn remember_large_replacement(
        &mut self,
        copy: LargeReplacement,
        range: Range<usize>,
        reversed: bool,
    ) {
        if self.large_replacements.len() == PARKED_GROUPS {
            self.large_replacements.pop_front();
        }
        self.large_replacements
            .push_back((copy, Selection { range, reversed }));
    }

    pub(super) fn remember_edit_selection(
        &mut self,
        before: Rope,
        after: Rope,
        stock_caret: usize,
        range: Range<usize>,
        reversed: bool,
        cx: &App,
    ) {
        if range == (stock_caret..stock_caret) {
            return;
        }
        let lengths = [before.len(), after.len()];
        if lengths.iter().sum::<usize>() <= REPLACEMENT_HISTORY_BYTES {
            self.remember_replacement_selection(before, after, stock_caret, range, reversed);
            return;
        }
        // Register immediately so a quick undo/redo can use the same pending
        // hashes. Both computation paths run on the background executor.
        let hashes =
            ReplacementHashes::Pending(Arc::new(std::sync::LazyLock::new(Box::new(move || {
                use ccmp_service::text_tools::text_digest;
                [
                    text_digest(before.slice(..).chunks()),
                    text_digest(after.slice(..).chunks()),
                ]
            }))));
        let worker = hashes.clone();
        cx.background_spawn(async move {
            worker.get();
        })
        .detach();
        self.remember_large_replacement(
            LargeReplacement {
                lengths,
                hashes,
                stock_caret,
            },
            range,
            reversed,
        );
    }

    fn large_redo(&self, editor: &EditorState) -> Option<LargeRedo> {
        let replay = self.replay.as_ref()?;
        let before = replay.before.as_ref()?;
        let after = editor.text();
        let range = editor.selected_range();
        if replay.undo || !range.is_empty() {
            return None;
        }
        let lengths = [before.len(), after.len()];
        let candidates: Vec<_> = self
            .large_replacements
            .iter()
            .rev()
            .filter(|(copy, _)| copy.lengths == lengths && copy.stock_caret == range.start)
            .cloned()
            .collect();
        (!candidates.is_empty()).then(|| LargeRedo {
            before: before.clone(),
            after: after.clone(),
            stock_caret: range.start,
            candidates,
        })
    }

    fn observe(&mut self, next: Selection) {
        if self.replay.is_none() && self.current != next {
            self.selection_revision += 1;
            let previous = std::mem::replace(&mut self.current, next);
            self.undo.push(previous);
        }
    }

    pub(super) fn text_changed(&mut self, before: &Rope, editor: &EditorState) {
        self.current = Selection::read(editor);
        if let Some(replay) = &mut self.replay {
            replay.before.get_or_insert_with(|| before.clone());
            return;
        }
        self.undo.park(before);
        if !self.redo.current.is_empty() || !self.redo.parked.is_empty() {
            self.redo = Branch::default();
        }
    }

    fn branch(&mut self, undo: bool) -> (&mut Branch, &mut Branch) {
        if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        }
    }

    fn step_selection(&mut self, undo: bool) -> Option<Selection> {
        let current = self.current.clone();
        let (from, to) = self.branch(undo);
        let next = loop {
            let selection = from.current.pop_back()?;
            if selection != current {
                break selection;
            }
        };
        to.push(current);
        self.current = next.clone();
        Some(next)
    }

    fn finish_replay(&mut self, editor: &EditorState) -> Option<Selection> {
        self.current = Selection::read(editor);
        let Replay {
            undo,
            before: Some(before),
        } = self.replay.take()?
        else {
            return None;
        };
        let after = editor.text();
        let selection = (!undo && self.current.range.is_empty())
            .then(|| {
                self.replacement_carets.iter().rev().find_map(|item| {
                    (item.stock_caret == self.current.range.start
                        && (same_snapshot(&item.before, &before) || item.before == before)
                        && (same_snapshot(&item.after, after) || &item.after == after))
                        .then(|| item.selection.clone())
                })
            })
            .flatten();
        let (from, to) = self.branch(undo);
        to.park(&before);
        from.enter(after);
        if let Some(selection) = &selection {
            self.current = selection.clone();
        }
        selection
    }
}

impl Workspace {
    pub(super) fn focused_editor(&self, window: &Window, cx: &App) -> Option<Side> {
        self.visible.then_some(())?;
        self.sides().iter().copied().find(|&side| {
            let pane = self.pane(side);
            pane.doc.is_some() && pane.editor.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    pub(super) fn command_side(&self, window: &Window, cx: &App) -> Side {
        self.focused_editor(window, cx).unwrap_or(self.active)
    }

    pub(super) fn activate_pane(&mut self, side: Side, cx: &mut Context<Self>) {
        if self.active != side {
            self.active = side;
            cx.notify();
        }
    }

    pub(super) fn observe_selection(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.alignment.pointer_owns_selection(side)
            || self
                .mapped_selection
                .as_ref()
                .is_some_and(|drag| drag.side == side)
        {
            return;
        }
        let pane = &mut self.panes[side.index()];
        if pane.doc.is_none() || pane.desynced || pane.selections.replay.is_some() {
            return;
        }
        let editor = pane.editor.read(cx);
        let next = Selection::read(editor);
        if next != pane.selections.current
            && same_snapshot(editor.text(), &pane.committed)
            && !geometry::composing(&pane.editor, window, cx)
        {
            pane.selections.observe(next);
        }
    }

    pub(super) fn selection_undo_redo(
        &mut self,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(side) = self.focused_editor(window, cx) else {
            return;
        };
        let pane = &mut self.panes[side.index()];
        if pane.desynced
            || !pane.text_is_committed(cx)
            || geometry::composing(&pane.editor, window, cx)
        {
            return;
        }
        pane.selections
            .observe(Selection::read(pane.editor.read(cx)));
        if let Some(next) = pane.selections.step_selection(undo) {
            pane.cursors.mark(false);
            pane.editor.update(cx, |editor, cx| {
                editor.set_selected_range_with_direction(next.range, next.reversed, cx);
            });
            self.reset_occurrences(Some(side));
            return;
        }
        if pane.readonly() {
            return;
        }
        self.active = side;
        self.edit_action(if undo { &Undo } else { &Redo }, window, cx);
    }

    pub(super) fn capture_text_history(
        &mut self,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(side) = self.focused_editor(window, cx)
            && self.pane(side).selections.replay.is_none()
        {
            let pane = &mut self.panes[side.index()];
            if !pane.readonly()
                && !pane.desynced
                && pane.text_is_committed(cx)
                && !geometry::composing(&pane.editor, window, cx)
                && let Some(target) = pane
                    .selections
                    .equal_replacements
                    .as_mut()
                    .and_then(|history| history.replay(undo))
            {
                if let Some(target) = target {
                    if let Some(ending) = target.endings
                        && !self.apply_ending_receipt(
                            side,
                            (*ending).clone(),
                            Some(undo),
                            window,
                            cx,
                        )
                    {
                        if let Some(history) =
                            &mut self.panes[side.index()].selections.equal_replacements
                        {
                            history.replay(!undo);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    let pane = &mut self.panes[side.index()];
                    let target = target.selection;
                    pane.selections.current = target.clone();
                    pane.cursors.mark(false);
                    pane.editor.update(cx, |e, cx| {
                        e.set_selected_range_with_direction(target.range, target.reversed, cx)
                    });
                }
                cx.stop_propagation();
                return;
            }
            self.begin_text_history(side, undo, window, cx);
        }
        cx.propagate();
    }

    fn begin_text_history(
        &mut self,
        side: Side,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.panes[side.index()];
        pane.cursors.may_have_more |= pane.cursors.can_restore_more;
        pane.cursors.forget_projection();
        pane.selections.replay = Some(Replay { undo, before: None });
        let editor = pane.editor.entity_id();
        // An undo can emit several immutable deltas. Wait until all are
        // committed before advancing the selection branch once.
        cx.defer_in(window, move |_, window, cx| {
            cx.defer_in(window, move |view, window, cx| {
                let Some(side) = view.side_of_editor(editor) else {
                    return;
                };
                let pane = &mut view.panes[side.index()];
                let large = pane.selections.large_redo(pane.editor.read(cx));
                if let Some(selection) = pane.selections.finish_replay(pane.editor.read(cx)) {
                    pane.editor.update(cx, |editor, cx| {
                        editor.set_selected_range_with_direction(
                            selection.range,
                            selection.reversed,
                            cx,
                        )
                    });
                    pane.cursors.mark(false);
                } else if let Some(large) = large {
                    view.verify_large_redo(side, large, window, cx);
                }
            });
        });
    }

    fn verify_large_redo(
        &mut self,
        side: Side,
        redo: LargeRedo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        let editor = pane.editor.entity_id();
        let Some(version) = pane.doc.as_ref().map(ccmp_service::DocumentVersion::from) else {
            return;
        };
        let selection_revision = pane.selections.selection_revision;
        let expected = redo.after.clone();
        let stock = redo.stock_caret;
        let task = cx.background_spawn(async move { redo.verify() });
        cx.spawn_in(window, async move |view, cx| {
            let Some(selection) = task.await else { return };
            let _ = view.update_in(cx, |view, window, cx| {
                let Some(side) = view.side_of_editor(editor) else {
                    return;
                };
                let pane = &mut view.panes[side.index()];
                let current = pane.editor.read(cx);
                if pane.doc.as_ref().map(ccmp_service::DocumentVersion::from) != Some(version)
                    || pane.selections.selection_revision != selection_revision
                    || !same_snapshot(current.text(), &expected)
                    || current.selected_range() != (stock..stock)
                    || !current.focus_handle(cx).is_focused(window)
                    || geometry::composing(&pane.editor, window, cx)
                {
                    return;
                }
                pane.selections.current = selection.clone();
                pane.editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(
                        selection.range,
                        selection.reversed,
                        cx,
                    )
                });
                pane.cursors.mark(false);
            });
        })
        .detach();
    }

    pub(super) fn toggle_tab_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(side) = self.focused_editor(window, cx) else {
            cx.propagate();
            return;
        };
        let mode = &mut self.panes[side.index()].tab_focus;
        *mode = match mode {
            TabFocus::Navigate => TabFocus::Indent,
            _ => TabFocus::Navigate,
        };
        cx.notify();
    }

    pub(super) fn arm_tab_focus(&mut self, side: Side, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        if matches!(pane.tab_focus, TabFocus::Navigate) {
            return;
        }
        const DURATION: Duration = Duration::from_secs(2);
        let editor = pane.editor.entity_id();
        let focus = pane.editor.read(cx).focus_handle(cx);
        let executor = cx.background_executor();
        let until = executor.now() + DURATION;
        let timer = executor.timer(DURATION);

        // Cancel before action dispatch, including keys that move focus.
        let view = cx.weak_entity();
        let on_key = cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if matches!(key.key.as_str(), "tab" | "escape")
                || key.is_modifier_key()
                || !focus.is_focused(window)
            {
                return;
            }
            let _ = view.update(cx, |view, _| view.clear_temporary_tab_focus(editor, until));
        });
        let expiry = cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |view, _| view.clear_temporary_tab_focus(editor, until));
        });
        self.panes[side.index()].tab_focus = TabFocus::Temporary {
            until,
            _on_key: on_key,
            _expiry: expiry,
        };
    }

    fn clear_temporary_tab_focus(&mut self, editor: EntityId, until: Instant) {
        if let Some(side) = self.side_of_editor(editor) {
            let mode = &mut self.panes[side.index()].tab_focus;
            if matches!(mode, TabFocus::Temporary { until: current, .. } if *current == until) {
                *mode = TabFocus::Indent;
            }
        }
    }

    pub(super) fn move_tab_focus(&self, backward: bool, window: &mut Window, cx: &mut App) {
        if let Some(side) = self.focused_editor(window, cx) {
            let pane = self.pane(side);
            let moves_focus = match &pane.tab_focus {
                TabFocus::Indent => false,
                TabFocus::Navigate => true,
                TabFocus::Temporary { until, .. } => cx.background_executor().now() <= *until,
            };
            if !moves_focus {
                cx.propagate();
                return;
            }
            if !geometry::composing(&pane.editor, window, cx) {
                if backward {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            cx.stop_propagation();
        } else {
            cx.propagate();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{ops::Range, time::Duration};

    use gpui_kit::TestAppContext;

    use crate::{Replace, Side, search_workspace::SearchScope, workspace_tests::Harness};

    use super::TabFocus;

    const KEYS: [&str; 5] = if cfg!(target_os = "macos") {
        [
            "cmd-u",
            "cmd-shift-u",
            "alt-shift-m",
            "cmd-z",
            "cmd-shift-z",
        ]
    } else {
        ["ctrl-u", "alt-u", "ctrl-m", "ctrl-z", "ctrl-y"]
    };

    fn focus(
        h: &Harness,
        cx: &mut TestAppContext,
        side: Side,
        range: Range<usize>,
        reversed: bool,
    ) {
        h.update(cx, |view, window, cx| {
            view.pane(side).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(range, reversed, cx);
            });
        });
        cx.run_until_parked();
    }

    fn selection(
        h: &Harness,
        cx: &mut TestAppContext,
        side: Side,
        range: Range<usize>,
        reversed: bool,
    ) {
        h.update(cx, |view, _, cx| {
            let editor = view.pane(side).editor.read(cx);
            assert_eq!(editor.selected_range(), range);
            assert_eq!(editor.is_selection_reversed(), reversed);
        });
    }

    #[gpui_test_core::test]
    fn escape_follows_codemirror_selection_and_search_priority(cx: &mut TestAppContext) {
        let text = "甲🧪Z\n尾行";
        for aligned in [false, true] {
            let h = Harness::open(cx, text.as_bytes(), b"added\nabc\n");
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = aligned;
                view.apply_display(display, window, cx);
            });
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                assert_eq!(view.projected_rows(cx).is_some(), aligned)
            });

            focus(&h, cx, Side::Left, 3..7, true);
            h.press(cx, "escape");
            selection(&h, cx, Side::Left, 3..3, false);
            h.press(cx, KEYS[0]);
            selection(&h, cx, Side::Left, 3..7, true);

            h.update(cx, |view, _, cx| {
                view.add_editor_selection(Side::Left, 9..12, cx);
                assert!(view.pane(Side::Left).cursors.may_have_more);
            });
            let active = h.update(cx, |view, _, cx| {
                super::Selection::read(view.pane(Side::Left).editor.read(cx))
            });
            let head = if active.reversed {
                active.range.start
            } else {
                active.range.end
            };
            h.press(cx, "escape");
            selection(&h, cx, Side::Left, active.range, active.reversed);
            h.update(cx, |view, _, _| {
                assert!(!view.pane(Side::Left).cursors.may_have_more)
            });
            h.press(cx, "escape");
            selection(&h, cx, Side::Left, head..head, false);

            for scope in [SearchScope::Pane(Side::Left), SearchScope::All] {
                h.update(cx, |view, window, cx| {
                    view.open_search(scope, false, window, cx)
                });
                focus(&h, cx, Side::Left, 3..7, false);
                h.press(cx, "escape");
                if scope == SearchScope::All {
                    selection(&h, cx, Side::Left, 7..7, false);
                    h.update(cx, |view, _, _| assert!(view.search_open(scope)));
                    h.press(cx, "escape");
                } else {
                    selection(&h, cx, Side::Left, 3..7, false);
                }
                h.update(cx, |view, _, _| assert!(!view.search_open(scope)));
            }

            h.assert_text(cx, Side::Left, text);
            h.update(cx, |view, _, cx| assert!(!view.has_unsaved(cx)));
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), text.as_bytes());
        }
    }

    #[gpui_test_core::test]
    fn selection_keys_keep_utf8_direction_and_each_panes_history(cx: &mut TestAppContext) {
        let text = "甲🧪Z\n尾行";
        let h = Harness::open(cx, text.as_bytes(), b"abc\n");
        focus(&h, cx, Side::Left, 3..7, true);
        h.press(cx, "right");
        selection(&h, cx, Side::Left, 7..7, false);
        h.press(cx, KEYS[0]);
        selection(&h, cx, Side::Left, 3..7, true);
        h.press(cx, KEYS[0]);
        selection(&h, cx, Side::Left, 0..0, false);

        focus(&h, cx, Side::Right, 1..1, false);
        h.press(cx, KEYS[0]);
        selection(&h, cx, Side::Right, 0..0, false);
        focus(&h, cx, Side::Left, 0..0, false);
        h.press(cx, KEYS[1]);
        selection(&h, cx, Side::Left, 3..7, true);
        h.press(cx, KEYS[1]);
        selection(&h, cx, Side::Left, 7..7, false);
        h.assert_text(cx, Side::Left, text);
        h.assert_text(cx, Side::Right, "abc\n");
        h.update(cx, |view, _, cx| assert!(!view.pane(Side::Left).dirty(cx)));
    }

    #[gpui_test_core::test]
    fn selection_replay_follows_native_text_groups_and_blocks_edits_when_locked(
        cx: &mut TestAppContext,
    ) {
        let text = "甲🧪Z\n尾行";
        let edited = "甲xy🧪Z\n尾行";
        let h = Harness::open(cx, text.as_bytes(), b"abc\n");
        focus(&h, cx, Side::Left, 3..3, false);
        h.press(cx, "x");
        h.press(cx, "y");
        h.assert_text(cx, Side::Left, edited);
        h.press(cx, "right");
        h.press(cx, KEYS[0]);
        selection(&h, cx, Side::Left, 5..5, false);
        h.assert_text(cx, Side::Left, edited);
        h.press(cx, KEYS[0]);
        selection(&h, cx, Side::Left, 3..3, false);
        h.assert_text(cx, Side::Left, text);
        h.press(cx, KEYS[0]);
        selection(&h, cx, Side::Left, 0..0, false);
        h.press(cx, KEYS[1]);
        selection(&h, cx, Side::Left, 3..3, false);
        h.press(cx, KEYS[1]);
        selection(&h, cx, Side::Left, 5..5, false);
        h.assert_text(cx, Side::Left, edited);
        h.press(cx, KEYS[1]);
        selection(&h, cx, Side::Left, 9..9, false);

        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.press(cx, KEYS[0]);
        selection(&h, cx, Side::Left, 5..5, false);
        h.press(cx, KEYS[0]);
        h.assert_text(cx, Side::Left, edited);
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.press(cx, KEYS[3]);
        h.assert_text(cx, Side::Left, text);
        h.press(cx, KEYS[4]);
        h.assert_text(cx, Side::Left, edited);
    }

    #[gpui_test_core::test]
    fn tab_focus_mode_moves_in_both_directions_and_can_restore_indenting(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"left", b"right");
        focus(&h, cx, Side::Left, 0..0, false);
        h.press(cx, KEYS[2]);
        focus(&h, cx, Side::Right, 0..0, false);
        h.press(cx, "tab");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.focused_editor(window, cx), Some(Side::Right));
            assert!(matches!(view.pane(Side::Right).tab_focus, TabFocus::Indent));
            assert!(view.pane(Side::Right).doc.as_ref().unwrap().dirty);
        });
        h.press(cx, KEYS[3]);
        h.assert_text(cx, Side::Right, "right");
        focus(&h, cx, Side::Left, 0..0, false);
        let editor = h.update(cx, |view, window, cx| {
            assert!(matches!(
                view.pane(Side::Left).tab_focus,
                TabFocus::Navigate
            ));
            assert_eq!(view.focused_editor(window, cx), Some(Side::Left));
            window.focused(cx).unwrap()
        });
        h.press(cx, "tab");
        h.update(cx, |_, window, cx| {
            assert_ne!(window.focused(cx).unwrap(), editor);
        });
        // The next control can be the other editor with indentation enabled.
        focus(&h, cx, Side::Left, 0..0, false);
        h.press(cx, "shift-tab");
        h.update(cx, |_, window, cx| {
            assert_ne!(window.focused(cx).unwrap(), editor);
        });
        h.assert_text(cx, Side::Left, "left");
        h.assert_text(cx, Side::Right, "right");
        focus(&h, cx, Side::Left, 0..0, false);
        h.update(cx, |view, window, cx| view.swap_panes(window, cx));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.focused_editor(window, cx), Some(Side::Right));
            assert!(matches!(
                view.pane(Side::Right).tab_focus,
                TabFocus::Navigate
            ));
            assert!(matches!(view.pane(Side::Left).tab_focus, TabFocus::Indent));
        });
        h.press(cx, KEYS[2]);
        h.press(cx, "tab");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.focused_editor(window, cx), Some(Side::Right));
            let pane = view.pane(Side::Right);
            assert!(matches!(pane.tab_focus, TabFocus::Indent));
            assert!(pane.doc.as_ref().unwrap().dirty);
            assert!(pane.editor.read(cx).text().len() > "left".len());
        });
        h.press(cx, KEYS[3]);
        h.assert_text(cx, Side::Right, "left");
    }

    #[gpui_test_core::test]
    fn tab_focus_mode_survives_reload_and_resets_for_new_input(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"left", b"right");
        focus(&h, cx, Side::Right, 0..0, false);
        h.press(cx, KEYS[2]);
        let old_id = h.update(cx, |view, _, _| {
            view.pane(Side::Right).doc.as_ref().unwrap().doc_id
        });
        std::fs::write(&h.paths[1], "reloaded").unwrap();
        h.update(cx, |view, window, cx| {
            view.request_replace(Replace::Reload(Side::Right, None), window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "reloaded");
        h.update(cx, |view, _, _| {
            let pane = view.pane(Side::Right);
            assert_eq!(pane.doc.as_ref().unwrap().doc_id, old_id);
            assert!(matches!(pane.tab_focus, TabFocus::Navigate));
        });
        let replacement = h.paths[0].with_file_name("replacement.txt");
        std::fs::write(&replacement, "new file").unwrap();
        h.update(cx, |view, window, cx| {
            view.request_replace(Replace::Open(Side::Right, replacement), window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "new file");
        h.update(cx, |view, _, _| {
            let pane = view.pane(Side::Right);
            assert_ne!(pane.doc.as_ref().unwrap().doc_id, old_id);
            assert!(matches!(pane.tab_focus, TabFocus::Indent));
        });
    }

    #[gpui_test_core::test]
    fn escape_temporarily_moves_tab_focus_in_only_the_current_editor(cx: &mut TestAppContext) {
        for aligned in [false, true] {
            let text = "甲🧪\n尾行";
            let h = Harness::open(cx, text.as_bytes(), b"another\nright\n");
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = aligned;
                view.apply_display(display, window, cx);
            });
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                assert_eq!(view.projected_rows(cx).is_some(), aligned)
            });
            focus(&h, cx, Side::Left, 0..3, false);
            h.press(cx, "escape");
            selection(&h, cx, Side::Left, 3..3, false);

            let editor = h.update(cx, |view, window, cx| {
                assert!(matches!(
                    view.pane(Side::Left).tab_focus,
                    TabFocus::Temporary { .. }
                ));
                assert!(matches!(view.pane(Side::Right).tab_focus, TabFocus::Indent));
                window.focused(cx).unwrap()
            });
            focus(&h, cx, Side::Right, 0..0, false);
            h.press(cx, "right");
            focus(&h, cx, Side::Left, 3..3, false);
            h.press(cx, "tab");
            h.update(cx, |_, window, cx| {
                assert_ne!(window.focused(cx).unwrap(), editor)
            });
            h.press(cx, "shift-tab");
            h.update(cx, |view, window, cx| {
                assert_eq!(view.focused_editor(window, cx), Some(Side::Left));
            });
            h.assert_text(cx, Side::Left, text);

            h.press(cx, "right");
            h.update(cx, |view, _, _| {
                assert!(matches!(view.pane(Side::Left).tab_focus, TabFocus::Indent))
            });
            h.press(cx, "tab");
            h.update(cx, |view, _, _| {
                assert!(view.pane(Side::Left).doc.as_ref().unwrap().dirty)
            });
            h.press(cx, KEYS[3]);
            h.assert_text(cx, Side::Left, text);

            h.press(cx, "escape");
            cx.executor().advance_clock(Duration::from_millis(1100));
            h.press(cx, "escape");
            cx.executor().advance_clock(Duration::from_millis(1000));
            h.update(cx, |view, _, _| {
                assert!(matches!(
                    view.pane(Side::Left).tab_focus,
                    TabFocus::Temporary { .. }
                ))
            });
            cx.executor().advance_clock(Duration::from_millis(1001));
            cx.run_until_parked();
            h.update(cx, |view, _, _| {
                assert!(matches!(view.pane(Side::Left).tab_focus, TabFocus::Indent))
            });
            h.press(cx, "tab");
            h.update(cx, |view, window, cx| {
                assert_eq!(view.focused_editor(window, cx), Some(Side::Left));
                assert!(view.pane(Side::Left).doc.as_ref().unwrap().dirty);
            });
            h.press(cx, KEYS[3]);
            h.assert_text(cx, Side::Left, text);
            assert_eq!(std::fs::read(&h.paths[0]).unwrap(), text.as_bytes());
        }
    }
}

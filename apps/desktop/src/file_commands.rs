use std::{ops::Range, path::PathBuf, rc::Rc};

use ccmp_service::{
    AppState, ChunkView, CopyDirection, DocMeta, DocumentVersion, EndingCopyInput,
    EndingEditReceipt, Utf8Edit,
};
use gpui_kit::{component::input::RopeExt, *};

use crate::{Busy, ComparisonRevision, Notice, PairStamp, Side, Workspace, geometry};

const CHANGE_PREPARATION_BYTES: usize = 128 * 1024;

pub(super) struct ChangeEdit {
    pub(super) revision: ComparisonRevision,
    pub(super) source: (Side, Range<u32>),
    pub(super) target: (Side, Range<u32>),
    pub(super) unchanged: Option<&'static str>,
}

enum ChangeApplication {
    Text(Utf8Edit, Option<EndingEditReceipt>),
    Endings(EndingEditReceipt),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CopyFocus {
    Segment,
    FileStart,
    Preserve,
}

fn direction(side: Side) -> CopyDirection {
    match side {
        Side::Left => CopyDirection::LeftToRight,
        Side::Right => CopyDirection::RightToLeft,
        Side::Result => unreachable!(),
    }
}

// CodeMirror history maps the old selection across the full replacement on
// redo. The lower endpoint sticks right, the upper endpoint sticks left.
fn whole_copy_redo_selection(
    old_len: usize,
    new_len: usize,
    old: std::ops::Range<usize>,
    reversed: bool,
) -> (std::ops::Range<usize>, bool) {
    let start = if old.start > 0 || old_len == 0 {
        new_len
    } else {
        0
    };
    let end = if old.is_empty() {
        start
    } else if old.end == old_len {
        new_len
    } else {
        0
    };
    (start.min(end)..start.max(end), reversed ^ (start > end))
}

/// The backing filename can change on Save As without advancing the document
/// version. Menus that refer to a file must remember both.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct FileBinding {
    pub(super) version: DocumentVersion,
    pub(super) path: SharedString,
}

impl From<&DocMeta> for FileBinding {
    fn from(doc: &DocMeta) -> Self {
        Self {
            version: doc.into(),
            path: doc.path.clone().into(),
        }
    }
}

impl FileBinding {
    pub(super) fn matches(&self, doc: &DocMeta) -> bool {
        DocumentVersion::from(doc) == self.version && self.path.as_ref() == doc.path
    }
}

pub(super) struct FileConfirmationFocus {
    pub(super) trap: FocusHandle,
    pub(super) cancel: FocusHandle,
    return_to: Option<WeakFocusHandle>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct TrashConfirmation {
    pub(super) side: Side,
    pub(super) file: FileBinding,
    pub(super) id: u64,
}

struct TrashPreviewRequest {
    side: Side,
    file: FileBinding,
    focus: Option<FocusHandle>,
}

#[derive(Default)]
pub(super) struct TrashPreviewQueue {
    latest: Option<Rc<TrashPreviewRequest>>,
    running: bool,
}

impl TrashPreviewQueue {
    pub(super) fn cancel(&mut self) -> bool {
        self.latest.take().is_some()
    }
}

impl Workspace {
    pub(super) fn file_confirmation(&self) -> Option<&FileConfirmationFocus> {
        if matches!(self.notice, Some(Notice::Discard(_) | Notice::Trash(..))) {
            self.commands.file_confirmation.as_ref()
        } else {
            None
        }
    }

    pub(super) fn show_file_confirmation(
        &mut self,
        notice: Notice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commands.trash_preview.cancel();
        if self.file_confirmation().is_none() {
            self.commands.file_confirmation = Some(FileConfirmationFocus {
                trap: cx.focus_handle(),
                cancel: cx.focus_handle().tab_stop(true),
                return_to: window.focused(cx).map(|focus| focus.downgrade()),
            });
        }
        self.set_notice(notice, cx);
        if self.visible
            && let Some(confirmation) = self.file_confirmation()
        {
            confirmation.cancel.focus(window, cx);
        }
    }

    pub(super) fn dismiss_file_confirmation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.file_confirmation().is_none() {
            return false;
        }
        self.notice = None;
        self.restore_file_confirmation_focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn restore_file_confirmation_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_confirmation().is_some() {
            return;
        }
        let Some(confirmation) = self.commands.file_confirmation.take() else {
            return;
        };
        if self.visible
            && let Some(focus) = confirmation.return_to.and_then(|handle| handle.upgrade())
        {
            focus.focus(window, cx);
        } else {
            self.focus_active(window, cx);
        }
    }

    pub(super) fn edit_pair_change(
        &mut self,
        stamp: PairStamp,
        chunk: ChunkView,
        from: Side,
        unchanged: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = from.other();
        self.edit_change(
            ChangeEdit {
                revision: ComparisonRevision::Pair(stamp),
                source: (from, chunk.lines(from.pair_side())),
                target: (to, chunk.lines(to.pair_side())),
                unchanged,
            },
            move |state| {
                state.prepare_copy(stamp.docs.ids, stamp.docs.versions, &chunk, direction(from))
            },
            window,
            cx,
        );
    }

    pub(super) fn edit_change(
        &mut self,
        change: ChangeEdit,
        prepare: impl FnOnce(&AppState) -> Result<Option<Utf8Edit>, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = change.target.0;
        if self.pane(to).readonly() {
            self.fail(
                tr!("目标栏为只读。", "The destination pane is read-only."),
                cx,
            );
            return;
        }
        let bytes = |(side, lines): &(Side, Range<u32>)| {
            let text = &self.pane(*side).committed;
            text.line_start_offset(lines.end as usize)
                - text.line_start_offset(lines.start as usize)
        };
        let strict = match change.revision {
            ComparisonRevision::Pair(stamp) => stamp.docs.compare_eol,
            ComparisonRevision::Merge(stamp) => stamp.compare_eol,
        };
        let ending_source = |(side, lines): &(Side, Range<u32>)| {
            self.pane(*side)
                .doc
                .as_ref()
                .map(|doc| EndingCopyInput::new(doc.into(), lines.clone()))
        };
        let copy_endings = (strict && change.unchanged.is_some())
            .then(|| ending_source(&change.source).zip(ending_source(&change.target)))
            .flatten();
        let prepare = move |state: &AppState| -> Result<Option<ChangeApplication>, String> {
            if let Some((from, to)) = copy_endings {
                let change = state.prepare_strict_copy(from, to)?;
                return Ok(match change.edit {
                    Some(edit) => Some(ChangeApplication::Text(edit, change.receipt)),
                    None => change.receipt.map(ChangeApplication::Endings),
                });
            }
            Ok(prepare(state)?.map(|edit| ChangeApplication::Text(edit, None)))
        };
        let finish = move |view: &mut Self, result, window: &mut Window, cx: &mut Context<Self>| {
            match result {
                Ok(Some(ChangeApplication::Text(edit, endings))) => {
                    view.panes[to.index()].edit_endings.staged_copy =
                        endings.map(std::sync::Arc::new);
                    view.replace_range(to, edit, window, cx);
                }
                Ok(Some(ChangeApplication::Endings(receipt))) => {
                    view.finish_ending_copy(to, receipt, CopyFocus::Segment, window, cx);
                }
                Ok(None) => {
                    if let Some(message) = change.unchanged {
                        view.set_notice(Notice::Info(message.into()), cx);
                    }
                }
                Err(error) => view.fail(error, cx),
            }
        };
        if bytes(&change.source) + bytes(&change.target) <= CHANGE_PREPARATION_BYTES
            && (!strict
                || self
                    .pane(to)
                    .doc
                    .as_ref()
                    .is_none_or(|doc| doc.line_count <= 100_000))
        {
            let result = prepare(&self.state);
            finish(self, result, window, cx);
            return;
        }

        self.busy = Some(Busy::EditingLines);
        let state = self.state.clone();
        let work = cx.background_spawn(async move { prepare(&state) });
        self.change_job = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.change_job = None;
                this.busy = None;
                cx.notify();
                if !this.visible
                    || this.comparison_revision() != Some(change.revision)
                    || this.pane(to).readonly()
                    || !this.editors_committed(window, cx)
                {
                    this.fail(
                        tr!(
                            "文档或比较设置已变化，差异段操作已取消。",
                            "A document or comparison setting changed. The change action was canceled."
                        ),
                        cx,
                    );
                    return;
                }
                finish(this, result, window, cx);
            });
        }));
        cx.notify();
    }

    pub(super) fn finish_ending_copy(
        &mut self,
        side: Side,
        receipt: EndingEditReceipt,
        focus: CopyFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.apply_ending_receipt(side, receipt.clone(), None, window, cx) {
            return false;
        }
        if focus != CopyFocus::Preserve {
            self.activate_pane(side, cx);
        }
        let focus_editor = self.visible && focus != CopyFocus::Preserve;
        let pane = &mut self.panes[side.index()];
        let (before, reversed) = pane.editor.update(cx, |editor, cx| {
            if focus_editor {
                editor.focus(window, cx);
            }
            let selection = editor.selected_range();
            let reversed = editor.is_selection_reversed();
            let caret = editor.text().byte_to_utf16_idx(editor.cursor());
            // A public no-op breaks native typing coalescence without adding text.
            editor.replace_text_in_range(Some(caret..caret), "", window, cx);
            if focus == CopyFocus::FileStart {
                editor.set_selected_range(0..0, cx);
            } else {
                editor.set_selected_range_with_direction(selection.clone(), reversed, cx);
            }
            (selection, reversed)
        });
        pane.cursors.mark(false);
        pane.selections
            .remember_ending_copy(before, reversed, pane.editor.read(cx), receipt);
        true
    }

    pub(super) fn apply_ending_receipt(
        &mut self,
        side: Side,
        receipt: EndingEditReceipt,
        undo: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(doc) = self.pane(side).doc.as_ref() else {
            return false;
        };
        let version = DocumentVersion::from(doc);
        match self.state.edit_ending_copy(version, receipt, undo) {
            Ok(meta) => {
                if meta.version != version.version {
                    self.panes[side.index()].doc = Some(meta);
                    self.search_document_changed(Some(side), window, cx);
                    self.refresh_diff(true, window, cx);
                }
                true
            }
            Err(error) => {
                self.fail(error, cx);
                false
            }
        }
    }

    pub(super) fn copy_file(&mut self, from: Side, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stamp) = self.revision() else {
            return;
        };
        let target = from.other();
        if self.busy.is_some()
            || self.pane(target).readonly()
            || !self.editors_committed(window, cx)
        {
            return;
        }
        let chunk = ChunkView {
            kind: "replace",
            base_start: 0,
            target_start: 0,
            base_end: self.pane(Side::Left).doc.as_ref().unwrap().line_count,
            target_end: self.pane(Side::Right).doc.as_ref().unwrap().line_count,
        };
        let copy_endings = stamp.docs.compare_eol.then(|| {
            [from, target].map(|side| {
                let doc = self.pane(side).doc.as_ref().unwrap();
                EndingCopyInput::new(doc.into(), 0..doc.line_count)
            })
        });
        self.busy = Some(Busy::Replacing);
        let state = self.state.clone();
        let original = self.pane(target).committed.clone();
        let task = cx.background_spawn(async move {
            let (edit, endings) = if let Some([source, destination]) = copy_endings {
                let prepared = state.prepare_strict_copy(source, destination)?;
                (prepared.edit, prepared.receipt)
            } else {
                (
                    state.prepare_copy(
                        stamp.docs.ids,
                        stamp.docs.versions,
                        &chunk,
                        direction(from),
                    )?,
                    None,
                )
            };
            let signature = edit.as_ref().and_then(|edit| {
                crate::selection_history::LargeReplacement::fingerprint(&original, edit)
            });
            Ok::<_, String>((edit, endings, signature))
        });
        cx.spawn_in(window, async move |this, cx| {
            let edit = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                cx.notify();
                if this.revision() != Some(stamp)
                    || this.pane(target).readonly()
                    || !this.editors_committed(window, cx)
                {
                    this.fail(
                        tr!(
                            "文件已经变化或被锁定，未应用整份复制。",
                            "A file changed or is locked. The full copy was canceled."
                        ),
                        cx,
                    );
                    return;
                }
                let (edit, endings, signature) = match edit {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        this.fail(error, cx);
                        return;
                    }
                };
                let endings = match (edit.is_none(), endings) {
                    (true, Some(receipt)) => {
                        this.finish_ending_copy(target, receipt, CopyFocus::FileStart, window, cx);
                        return;
                    }
                    (_, endings) => endings,
                };
                this.activate_pane(target, cx);
                let visible = this.visible;
                let pane = &mut this.panes[target.index()];
                pane.cursors.mark(false);
                pane.edit_endings.staged_copy = endings.map(std::sync::Arc::new);
                let identical = edit.is_none();
                let redo = pane.editor.update(cx, |editor, cx| {
                    if visible {
                        editor.focus(window, cx);
                    }
                    if let Some(edit) = edit {
                        let (range, reversed) = whole_copy_redo_selection(
                            editor.text().len(),
                            edit.insert.len(),
                            editor.selected_range(),
                            editor.is_selection_reversed(),
                        );
                        // This records the original selection for undo and
                        // resets the viewport to the start of the new file.
                        editor.replace_all(edit.insert, window, cx);
                        let after = editor.text();
                        (signature.is_some() || range != (after.len()..after.len()))
                            .then(|| (after.clone(), range, reversed))
                    } else {
                        editor.set_selected_range(0..0, cx);
                        None
                    }
                });
                if identical {
                    this.set_notice(
                        Notice::Info(tr!("两份文本相同。", "The texts are identical.").into()),
                        cx,
                    );
                } else if let Some((after, range, reversed)) = redo {
                    if let Some(copy) = signature {
                        pane.selections
                            .remember_large_replacement(copy, range, reversed);
                    } else {
                        let end = after.len();
                        pane.selections.remember_replacement_selection(
                            pane.committed.clone(),
                            after,
                            end,
                            range,
                            reversed,
                        );
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn can_delete_change(&self, stamp: PairStamp, index: usize, side: Side) -> bool {
        self.visible
            && self.busy.is_none()
            && side != Side::Result
            && self.active == side
            && !self.pane(side).readonly()
            && self.diff.as_ref().is_some_and(|(shown, diff)| {
                *shown == stamp
                    && self.revision() == Some(stamp)
                    && diff
                        .chunks
                        .get(index)
                        .is_some_and(|chunk| !chunk.lines(side.pair_side()).is_empty())
            })
    }

    pub(super) fn delete_change(
        &mut self,
        stamp: PairStamp,
        index: usize,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_delete_change(stamp, index, side) || !self.editors_committed(window, cx) {
            return;
        }
        let mut chunk = self.diff.as_ref().unwrap().1.chunks[index].clone();
        let from = side.other();
        match from {
            Side::Left => chunk.base_end = chunk.base_start,
            Side::Right => chunk.target_end = chunk.target_start,
            Side::Result => return,
        }
        self.edit_pair_change(stamp, chunk, from, None, window, cx);
    }

    pub(super) fn request_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.command_side(window, cx);
        self.activate_pane(side, cx);
        self.request_pane_trash(side, window, cx);
    }

    pub(super) fn request_pane_trash(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_confirmation().is_some() || self.commands.patch_focus().is_some() {
            return;
        }
        let Some(doc) = self.trashable_file(side, window, cx) else {
            return;
        };
        self.commands.trash_preview.latest = Some(Rc::new(TrashPreviewRequest {
            side,
            file: doc.into(),
            focus: window.focused(cx),
        }));
        self.drive_trash_preview(window, cx);
    }

    fn trashable_file(&self, side: Side, window: &mut Window, cx: &mut App) -> Option<&DocMeta> {
        if !self.sides().contains(&side) {
            return None;
        }
        let pane = self.pane(side);
        if !self.visible
            || self.busy.is_some()
            || pane.readonly()
            || geometry::composing(&pane.editor, window, cx)
            || !pane.text_is_committed(cx)
        {
            return None;
        }
        pane.doc.as_ref().filter(|doc| doc.has_backing_file)
    }

    fn trash_preview_current(
        &self,
        request: &TrashPreviewRequest,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.file_confirmation().is_none()
            && self.commands.patch_focus().is_none()
            && request.focus == window.focused(cx)
            && self
                .trashable_file(request.side, window, cx)
                .is_some_and(|doc| request.file.matches(doc))
    }

    fn drive_trash_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commands.trash_preview.running {
            return;
        }
        let Some(request) = self.commands.trash_preview.latest.clone() else {
            return;
        };
        if !self.trash_preview_current(&request, window, cx) {
            self.commands.trash_preview.cancel();
            return;
        }
        // The service keeps one ticket per document. Run previews in order so a
        // discarded worker cannot supersede a newer ticket.
        self.commands.trash_preview.running = true;
        let state = self.state.clone();
        let version = request.file.version;
        let path = PathBuf::from(request.file.path.as_ref());
        let work = cx.background_spawn(async move { state.preview_trash(version, &path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.commands.trash_preview.running = false;
                if this
                    .commands
                    .trash_preview
                    .latest
                    .as_ref()
                    .is_some_and(|latest| Rc::ptr_eq(latest, &request))
                {
                    this.commands.trash_preview.cancel();
                    if this.trash_preview_current(&request, window, cx) {
                        match result {
                            Ok(id) => this.show_file_confirmation(
                                Notice::Trash(TrashConfirmation {
                                    side: request.side,
                                    file: request.file.clone(),
                                    id,
                                }),
                                window,
                                cx,
                            ),
                            Err(error) => this.fail(error, cx),
                        }
                    }
                }
                this.drive_trash_preview(window, cx);
            });
        })
        .detach();
    }

    pub(super) fn trash_confirmed(
        &mut self,
        confirmation: &TrashConfirmation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible
            || !matches!(&self.notice, Some(Notice::Trash(active)) if active == confirmation)
        {
            return;
        }
        let side = confirmation.side;
        if self
            .trashable_file(side, window, cx)
            .is_none_or(|doc| !confirmation.file.matches(doc))
        {
            self.fail(
                tr!(
                    "文件或编辑已变化，请重新确认目标。",
                    "The file or its edits changed. Confirm the target again."
                ),
                cx,
            );
            return;
        }
        self.busy = Some(Busy::Deleting);
        self.notice = None;
        let pane = &mut self.panes[side.index()];
        pane.frozen = true;
        pane.editor
            .update(cx, |editor, cx| editor.set_readonly(true, cx));
        let state = self.state.clone();
        let target = PathBuf::from(confirmation.file.path.as_ref());
        let version = confirmation.file.version;
        let id = confirmation.id;
        let work = cx.background_spawn(async move { state.trash_version(version, &target, id) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.busy = None;
                let pane = &mut this.panes[side.index()];
                pane.frozen = false;
                let notice = match result {
                    Ok(meta) => {
                        this.save_report.remove_document(meta.doc_id);
                        pane.doc = Some(meta);
                        Notice::Info(tr!("已移入回收站。编辑器仍可用于另存副本。", "Moved to the Recycle Bin. You can still save a copy from the editor.").into())
                    }
                    Err(error) => Notice::Error(error),
                };
                let readonly = pane.readonly();
                pane.editor
                    .update(cx, |editor, cx| editor.set_readonly(readonly, cx));
                this.set_notice(notice, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn external_file(
        &self,
        side: Side,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self
            .pane(side)
            .doc
            .as_ref()
            .filter(|doc| doc.has_backing_file)
        else {
            return;
        };
        let path = PathBuf::from(&doc.path);
        let work =
            cx.background_spawn(async move { ccmp_service::system::open_path(&path, reveal) });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = work.await {
                let _ = this.update_in(cx, |this, _, cx| this.fail(error, cx));
            }
        })
        .detach();
    }

    pub(super) fn copy_file_path(&mut self, side: Side, cx: &mut Context<Self>) {
        if let Some(doc) = &self.pane(side).doc {
            cx.write_to_clipboard(ClipboardItem::new_string(doc.path.clone()));
            self.set_notice(
                Notice::Info(tr!("文件路径已复制。", "File path copied.").into()),
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use crate::{Notice, Replace, Side, workspace_tests::Harness};

    #[gpui_test_core::test]
    fn file_confirmation_captures_keyboard_and_restores_open_text_tools(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"left\n", b"right\n");
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(Some(0..0), "draft ", window, cx);
        });
        h.update(cx, |view, window, cx| view.toggle_navigation(window, cx));
        let (find, save) = if cfg!(target_os = "macos") {
            ("cmd-shift-f", "cmd-s")
        } else {
            ("ctrl-shift-f", "ctrl-s")
        };
        h.press(cx, find);
        let find_focus = h.update(cx, |view, window, cx| {
            assert!(view.navigation_open() && view.find_all_open());
            let focus = window.focused(cx).unwrap();
            view.request_replace(Replace::Reload(Side::Left, None), window, cx);
            assert!(matches!(view.notice, Some(Notice::Discard(_))));
            assert!(view.file_confirmation().unwrap().cancel.is_focused(window));
            focus
        });

        h.press(cx, "tab");
        h.update(cx, |view, window, cx| {
            let confirmation = view.file_confirmation().unwrap();
            assert!(confirmation.trap.contains_focused(window, cx));
            assert!(!confirmation.cancel.is_focused(window));
        });
        h.press(cx, "tab");
        h.press(cx, save);
        h.update(cx, |view, window, _| {
            assert!(view.file_confirmation().unwrap().cancel.is_focused(window));
        });
        h.press(cx, "escape");
        h.update(cx, |view, window, _| {
            assert!(view.notice.is_none());
            assert!(view.navigation_open() && view.find_all_open());
            assert!(find_focus.is_focused(window));
        });
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
        h.assert_text(cx, Side::Left, "draft left\n");

        h.update(cx, |view, window, cx| {
            view.request_pane_trash(Side::Left, window, cx);
        });
        cx.run_until_parked();
        h.frame(cx);
        h.update(cx, |view, window, _| {
            assert!(matches!(view.notice, Some(Notice::Trash(..))));
            assert!(view.file_confirmation().unwrap().cancel.is_focused(window));
        });
        let mut visual = h.visual(cx);
        let keystroke = visual.update(|_, cx| {
            gpui_kit::Keystroke::parse_with_os("enter", cx.platform_info().os).unwrap()
        });
        visual.simulate_event(gpui_kit::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        visual.simulate_event(gpui_kit::KeyUpEvent { keystroke });
        h.frame(cx);
        h.update(cx, |view, window, _| {
            assert!(view.notice.is_none());
            assert!(view.navigation_open() && view.find_all_open());
            assert!(find_focus.is_focused(window));
        });
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
    }

    #[gpui_test_core::test]
    fn trash_preview_keeps_only_the_latest_request_in_the_visible_tab(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"left\n", b"right\n");
        h.update(cx, |view, window, cx| {
            view.request_pane_trash(Side::Left, window, cx);
            view.set_visible(false, cx);
            view.set_visible(true, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert!(view.file_confirmation().is_none());
            view.request_pane_trash(Side::Left, window, cx);
            view.request_pane_trash(Side::Right, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, _| {
            let Some(Notice::Trash(confirmation)) = &view.notice else {
                panic!("expected the latest trash confirmation");
            };
            assert_eq!(confirmation.side, Side::Right);
            assert_eq!(
                std::path::Path::new(confirmation.file.path.as_ref()),
                h.paths[1]
            );
            assert!(view.file_confirmation().unwrap().cancel.is_focused(window));
        });
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
        assert_eq!(fs::read(&h.paths[1]).unwrap(), b"right\n");
    }

    #[gpui_test_core::test]
    fn trash_confirmation_rejects_a_same_byte_replacement(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"left\n", b"right\n");
        h.update(cx, |view, window, cx| {
            view.request_pane_trash(Side::Left, window, cx)
        });
        h.frame(cx);
        let confirmation = h.update(cx, |view, _, _| match &view.notice {
            Some(Notice::Trash(confirmation)) => confirmation.clone(),
            _ => panic!("expected trash confirmation"),
        });
        let original = h.paths[0].with_extension("original");
        fs::rename(&h.paths[0], &original).unwrap();
        fs::write(&h.paths[0], b"left\n").unwrap();
        h.update(cx, |view, window, cx| {
            view.trash_confirmed(&confirmation, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, _| {
            assert!(matches!(&view.notice, Some(Notice::Error(error))
                if error.contains("file entry changed on disk")));
            assert!(!view.pane(Side::Left).readonly());
        });
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
        assert_eq!(fs::read(original).unwrap(), b"left\n");
        h.assert_text(cx, Side::Left, "left\n");
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    #[ignore = "uses the Windows Recycle Bin for a temporary file and restores it"]
    fn confirmed_text_trash_recycles_the_file_and_keeps_the_draft(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"original\r\n", b"other\n");
        let path = &h.paths[0];
        let parent = path.parent().unwrap().canonicalize().unwrap();
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(Some(0..0), "草稿 🧪 ", window, cx);
        });
        h.update(cx, |view, window, cx| {
            view.request_pane_trash(Side::Left, window, cx)
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let Some(Notice::Trash(confirmation)) = &view.notice else {
                panic!("expected the approved file entry");
            };
            let confirmation = confirmation.clone();
            view.trash_confirmed(&confirmation, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, _| {
            if let Some(Notice::Error(error)) = &view.notice {
                panic!("approved recycle failed: {error}");
            }
            assert!(matches!(&view.notice, Some(Notice::Info(_))));
            let doc = view.pane(Side::Left).doc.as_ref().unwrap();
            assert!(doc.dirty && doc.readonly && doc.protected && !doc.has_backing_file);
        });
        assert!(!path.exists());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), b"other\n");
        h.assert_text(cx, Side::Left, "草稿 🧪 original\n");

        let mut matches = trash::os_limited::list()
            .unwrap()
            .into_iter()
            .filter(|item| {
                Some(item.name.as_os_str()) == path.file_name()
                    && item.original_parent.canonicalize().ok().as_ref() == Some(&parent)
            });
        let entry = matches
            .next()
            .expect("the approved entry in the Recycle Bin");
        assert!(matches.next().is_none());
        trash::os_limited::restore_all([entry]).unwrap();

        let copy = path.with_extension("copy");
        let button = h.update(cx, |view, _, _| {
            view.test_layout.pane_save_as[Side::Left.index()]
                .get()
                .center()
        });
        h.visual(cx).simulate_click(button, Modifiers::default());
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| Some(copy.clone()));
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let saved = view.pane(Side::Left).doc.as_ref().unwrap();
            assert!(saved.has_backing_file && !saved.dirty && !saved.protected && !saved.readonly);
        });
        assert_eq!(fs::read(&copy).unwrap(), "草稿 🧪 original\r\n".as_bytes());
        h.input(cx, Side::Left, |editor, window, cx| {
            editor.replace_text_in_range(Some(0..0), "新", window, cx);
        });
        h.update(cx, |view, window, cx| {
            view.save(Side::Left, false, false, window, cx)
        });
        h.frame(cx);
        assert_eq!(fs::read(copy).unwrap(), "新草稿 🧪 original\r\n".as_bytes());
        assert_eq!(fs::read(path).unwrap(), b"original\r\n");
    }

    #[gpui_test_core::test]
    fn strict_copy_moves_text_and_endings_in_one_undo(cx: &mut TestAppContext) {
        let source = "头\r\n新🧪\n新增\r锚\r\n尾";
        let original = "\u{feff}头\r\n旧🙂\r\n锚\r\n尾";
        let h = Harness::open(cx, source.as_bytes(), original.as_bytes());
        h.update(cx, |view, window, cx| {
            view.strict_eol = true;
            view.refresh_diff(true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let (stamp, diff) = view.diff.as_ref().unwrap();
            assert_eq!(diff.chunks.len(), 1);
            view.copy(*stamp, 0, Side::Left, window, cx);
        });
        h.frame(cx);
        let copied = "头\n新🧪\n新增\n锚\n尾";
        let before = "头\n旧🙂\n锚\n尾";
        h.assert_text(cx, Side::Right, copied);
        let save = |cx: &mut TestAppContext, expected: &str| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            assert_eq!(fs::read(&h.paths[1]).unwrap(), expected.as_bytes());
        };
        let raw = format!("\u{feff}{source}");
        save(cx, &raw);
        h.input(cx, Side::Right, |input, window, cx| {
            input.replace_text_in_range(None, "Z", window, cx)
        });
        let (undo, redo) = if cfg!(target_os = "macos") {
            ("cmd-z", "cmd-shift-z")
        } else {
            ("ctrl-z", "ctrl-y")
        };
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, copied);
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, before);
        save(cx, original);
        h.press(cx, redo);
        h.assert_text(cx, Side::Right, copied);
        save(cx, &raw);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), source.as_bytes());
    }

    #[gpui_test_core::test]
    fn strict_copy_clears_the_final_ending_change_with_one_action(cx: &mut TestAppContext) {
        let source = "头\r\n尾🧪\r";
        let original = "\u{feff}头\r\n尾🧪";
        let h = Harness::open(cx, source.as_bytes(), original.as_bytes());
        h.update(cx, |view, window, cx| {
            view.strict_eol = true;
            view.refresh_diff(true, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let (stamp, diff) = view.diff.as_ref().unwrap();
            assert_eq!(diff.chunks.len(), 1);
            view.copy(*stamp, 0, Side::Left, window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "头\n尾🧪\n");
        h.update(cx, |view, window, cx| {
            view.refresh_diff(true, window, cx);
            assert!(view.save_all(window, cx));
        });
        h.frame(cx);
        h.update(cx, |view, _, _| {
            assert!(view.diff.as_ref().unwrap().1.chunks.is_empty())
        });
        assert_eq!(
            fs::read(&h.paths[1]).unwrap(),
            format!("\u{feff}{source}").as_bytes()
        );
        let undo = if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        };
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, "头\n尾🧪");
        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        assert_eq!(fs::read(&h.paths[1]).unwrap(), original.as_bytes());
        assert_eq!(fs::read(&h.paths[0]).unwrap(), source.as_bytes());
    }

    #[gpui_test_core::test]
    fn strict_copy_changes_only_physical_endings_and_undoes_between_typing_groups(
        cx: &mut TestAppContext,
    ) {
        let left = "头\r\n甲🧪\n锚\r\n尾";
        let right = "\u{feff}头\r\n甲🧪\r\n锚\r\n尾";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            assert!(view.diff.as_ref().unwrap().1.chunks.is_empty());
            view.strict_eol = true;
            view.refresh_diff(true, window, cx);
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let end = editor.text().len();
                editor.set_selected_range(end..end, cx);
            });
        });
        h.input(cx, Side::Right, |input, window, cx| {
            input.replace_text_in_range(None, "A", window, cx)
        });
        h.update(cx, |view, window, cx| view.refresh_diff(true, window, cx));
        h.frame(cx);
        let stamp = h.update(cx, |view, window, cx| {
            let stamp = view.diff.as_ref().unwrap().0;
            assert_eq!(view.diff.as_ref().unwrap().1.chunks[0].base_start, 1);
            view.toggle_lock(Side::Right, window, cx);
            view.copy(stamp, 0, Side::Left, window, cx);
            assert!(!view.pane(Side::Right).doc.as_ref().unwrap().mixed_eol);
            view.toggle_lock(Side::Right, window, cx);
            view.copy(stamp, 0, Side::Left, window, cx);
            assert!(view.pane(Side::Right).doc.as_ref().unwrap().mixed_eol);
            stamp
        });
        h.assert_text(cx, Side::Right, "头\n甲🧪\n锚\n尾A");
        h.input(cx, Side::Right, |input, window, cx| {
            input.replace_text_in_range(None, "B", window, cx)
        });
        let undo = if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        };
        let redo = if cfg!(target_os = "macos") {
            "cmd-shift-z"
        } else {
            "ctrl-y"
        };
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, "头\n甲🧪\n锚\n尾A");
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, "头\n甲🧪\n锚\n尾A");
        h.update(cx, |view, window, cx| {
            view.copy(stamp, 0, Side::Left, window, cx);
            assert!(!view.pane(Side::Right).doc.as_ref().unwrap().mixed_eol);
        });
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, "头\n甲🧪\n锚\n尾");
        h.press(cx, redo);
        h.press(cx, redo);
        h.update(cx, |view, window, cx| {
            assert!(view.pane(Side::Right).doc.as_ref().unwrap().mixed_eol);
            assert!(view.save_all(window, cx));
        });
        h.frame(cx);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
        assert_eq!(
            fs::read(&h.paths[1]).unwrap(),
            format!("\u{feff}{left}A").as_bytes()
        );
    }
    use gpui_kit::{Focusable, Modifiers, TestAppContext};

    #[gpui_test_core::test]
    fn change_delete_rechecks_the_side_lock_revision_and_empty_ranges(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"head\ntail\n", b"head\nextra\ntail\n");
        h.update(cx, |view, _, cx| {
            assert_eq!(view.toolbar_change, None);
            view.active = Side::Right;
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(5..5, cx));
        });
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.toolbar_change, Some(0));
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.toolbar_change, None);
            let stamp = view.diff.as_ref().unwrap().0;
            view.jump_to_change(0, window, cx);
            assert_eq!(view.change_for_action(cx), Some(0));
            view.active = Side::Left;
            assert!(!view.can_delete_change(stamp, 0, Side::Left));
            view.delete_change(stamp, 0, Side::Left, window, cx);
            view.delete_change(stamp, 0, Side::Right, window, cx);
            view.active = Side::Right;
            view.toggle_lock(Side::Right, window, cx);
            assert!(!view.can_delete_change(stamp, 0, Side::Right));
            view.delete_change(stamp, 0, Side::Right, window, cx);
            view.toggle_lock(Side::Right, window, cx);
            view.strict_eol = !view.strict_eol;
            assert!(!view.can_delete_change(stamp, 0, Side::Right));
            view.delete_change(stamp, 0, Side::Right, window, cx);
            view.strict_eol = !view.strict_eol;
            assert!(view.can_delete_change(stamp, 0, Side::Right));
        });
        h.assert_text(cx, Side::Left, "head\ntail\n");
        h.assert_text(cx, Side::Right, "head\nextra\ntail\n");
        h.update(cx, |view, window, cx| {
            let stamp = view.diff.as_ref().unwrap().0;
            view.delete_change(stamp, 0, Side::Right, window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "head\ntail\n");
        assert_eq!(fs::read(&h.paths[1]).unwrap(), b"head\nextra\ntail\n");
    }

    #[gpui_test_core::test]
    fn whole_copy_and_change_delete_are_undoable_and_trash_checks_disk(cx: &mut TestAppContext) {
        let h = Harness::open(cx, "A\n左".as_bytes(), "A\n右".as_bytes());
        h.update(cx, |view, window, cx| {
            // Alt+arrow is a comparison command when the editor does not own focus.
            view.toggle_navigation(window, cx);
            view.toggle_lock(Side::Right, window, cx);
        });
        h.press(cx, "alt-right");
        h.assert_text(cx, Side::Right, "A\n右");
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Right, window, cx));
        h.press(cx, "alt-right");
        h.assert_text(cx, Side::Right, "A\n左");
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Undo, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "A\n右");
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.active, Side::Right);
            let stamp = view.diff.as_ref().unwrap().0;
            view.delete_change(stamp, 0, Side::Right, window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "A");
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Undo, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, "A\n右");
        #[cfg(not(target_os = "macos"))]
        h.press(cx, "alt-delete");
        #[cfg(target_os = "macos")]
        h.update(cx, |view, window, cx| view.request_trash(window, cx));
        h.frame(cx);
        let confirmation = h.update(cx, |view, _, _| match &view.notice {
            Some(Notice::Trash(confirmation)) => confirmation.clone(),
            _ => panic!("trash must prompt before acting"),
        });
        assert_eq!(
            std::path::Path::new(confirmation.file.path.as_ref()),
            h.paths[1]
        );
        fs::write(&h.paths[1], "changed externally").unwrap();
        h.update(cx, |view, window, cx| {
            view.trash_confirmed(&confirmation, window, cx)
        });
        h.frame(cx);
        assert_eq!(
            fs::read_to_string(&h.paths[1]).unwrap(),
            "changed externally"
        );
        h.update(cx, |view, _, _| {
            assert!(matches!(view.notice, Some(Notice::Error(_))))
        });
        h.assert_text(cx, Side::Right, "A\n右");
    }
    #[gpui_test_core::test]
    fn strict_whole_copy_preserves_the_destination_bom_and_replays_endings(
        cx: &mut TestAppContext,
    ) {
        let original = "\u{feff}头🧪\n旧\n尾\n";
        let original_text = original.trim_start_matches('\u{feff}');
        let selected = "头".len().."头🧪".len();
        let (undo, redo) = if cfg!(target_os = "macos") {
            ("cmd-z", "cmd-shift-z")
        } else {
            ("ctrl-z", "ctrl-y")
        };
        // With identical normalized text, there is only separator history.
        // In the other direction, text and separators share one undo step.
        for (from, source) in [
            (Side::Left, "头🧪\r\n旧\r尾\n"),
            (Side::Right, "头🧪\r\n新\n新增\r尾"),
        ] {
            let target = from.other();
            let inputs = if from == Side::Left {
                [source, original]
            } else {
                [original, source]
            };
            let h = Harness::open(cx, inputs[0].as_bytes(), inputs[1].as_bytes());
            h.update(cx, |view, window, cx| {
                view.strict_eol = true;
                view.refresh_diff(true, window, cx);
                view.pane(target).editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(selected.clone(), true, cx)
                });
                view.copy_file(from, window, cx);
            });
            h.frame(cx);
            let copied_text = source.replace("\r\n", "\n").replace('\r', "\n");
            let copied_bytes = format!("\u{feff}{source}");
            h.assert_text(cx, target, &copied_text);
            h.update(cx, |view, window, cx| {
                assert_eq!(view.active, target);
                let editor = view.pane(target).editor.read(cx);
                assert!(editor.focus_handle(cx).is_focused(window));
                assert_eq!(editor.selected_range(), 0..0);
                view.refresh_diff(true, window, cx);
            });
            h.frame(cx);
            h.update(cx, |view, _, _| {
                assert!(view.diff.as_ref().unwrap().1.chunks.is_empty());
            });
            let save = |cx: &mut TestAppContext, expected: &str| {
                h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
                h.frame(cx);
                let index = if target == Side::Left { 0 } else { 1 };
                assert_eq!(fs::read(&h.paths[index]).unwrap(), expected.as_bytes());
            };
            save(cx, &copied_bytes);
            h.press(cx, undo);
            h.assert_text(cx, target, original_text);
            h.update(cx, |view, _, cx| {
                let editor = view.pane(target).editor.read(cx);
                assert_eq!(editor.selected_range(), selected);
                assert!(editor.is_selection_reversed());
            });
            save(cx, original);
            h.press(cx, redo);
            h.assert_text(cx, target, &copied_text);
            save(cx, &copied_bytes);
            let source_index = if from == Side::Left { 0 } else { 1 };
            assert_eq!(fs::read(&h.paths[source_index]).unwrap(), source.as_bytes());
        }
    }

    #[gpui_test_core::test]
    fn whole_copy_focuses_the_start_and_undo_restores_the_original_selection(
        cx: &mut TestAppContext,
    ) {
        let source = "源🧪\n第三行\n";
        let original = "abc🧪剩余";
        let h = Harness::open(cx, source.as_bytes(), original.as_bytes());
        h.update(cx, |view, window, cx| {
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(1..7, cx));
            view.copy_file(Side::Left, window, cx);
        });
        h.frame(cx);
        let selection = |h: &Harness, cx: &mut TestAppContext, side| {
            h.update(cx, |view, window, cx| {
                let editor = view.pane(side).editor.read(cx);
                assert!(editor.focus_handle(cx).is_focused(window));
                assert_eq!(view.active, side);
                editor.selected_range()
            })
        };
        h.assert_text(cx, Side::Right, source);
        assert_eq!(selection(&h, cx, Side::Right), 0..0);
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Undo, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, original);
        assert_eq!(selection(&h, cx, Side::Right), 1..7);
        h.update(cx, |view, window, cx| {
            view.edit_action(&gpui_kit::component::input::Redo, window, cx)
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, source);
        assert_eq!(selection(&h, cx, Side::Right), 0..source.len());
        let version = h.update(cx, |view, window, cx| {
            assert!(
                view.pane(Side::Right)
                    .editor
                    .read(cx)
                    .is_selection_reversed()
            );
            let left = view.pane(Side::Left);
            let version = left.doc.as_ref().unwrap().version;
            left.editor
                .update(cx, |editor, cx| editor.set_selected_range(3..7, cx));
            view.copy_file(Side::Right, window, cx);
            version
        });
        h.frame(cx);
        assert_eq!(selection(&h, cx, Side::Left), 0..0);
        h.update(cx, |view, _, _| {
            assert_eq!(view.pane(Side::Left).doc.as_ref().unwrap().version, version)
        });
        assert_eq!(fs::read(&h.paths[1]).unwrap(), original.as_bytes());
    }

    #[gpui_test_core::test]
    fn large_whole_copy_restores_a_directional_selection_after_redo(cx: &mut TestAppContext) {
        let lines = format!("{}\n", "1234567890".repeat(7)).repeat(60_000);
        let original = format!("abc🧪右侧\n{lines}");
        let source = format!("abc🧪左侧\n{lines}");
        assert!(source.len() > 4 * 1024 * 1024);
        let h = Harness::open(cx, source.as_bytes(), original.as_bytes());
        h.update(cx, |view, window, cx| {
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(1..7, cx));
            view.copy_file(Side::Left, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(
                view.pane(Side::Right).editor.read(cx).selected_range(),
                0..0
            );
            view.edit_action(&gpui_kit::component::input::Undo, window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, &original);
        h.update(cx, |view, window, cx| {
            assert_eq!(
                view.pane(Side::Right).editor.read(cx).selected_range(),
                1..7
            );
            view.edit_action(&gpui_kit::component::input::Redo, window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Right, &source);
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Right).editor.read(cx);
            assert_eq!(editor.selected_range(), 0..source.len());
            assert!(editor.is_selection_reversed());
        });
        assert_eq!(fs::read(&h.paths[1]).unwrap(), original.as_bytes());
    }

    #[gpui_test_core::test]
    fn copy_and_trash_shortcuts_do_not_treat_text_fields_as_comparison_commands(
        cx: &mut TestAppContext,
    ) {
        let left = "左栏\n和右栏不同";
        let right = "右栏\n还有🧪";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        let check = |h: &Harness, cx: &mut TestAppContext| {
            h.press(cx, "alt-left alt-right alt-delete");
            h.assert_text(cx, Side::Left, left);
            h.assert_text(cx, Side::Right, right);
            h.update(cx, |view, _, _| assert!(view.notice.is_none()));
        };
        h.update(cx, |view, window, cx| {
            view.open_search(
                crate::search_workspace::SearchScope::Pane(Side::Left),
                true,
                window,
                cx,
            );
        });
        check(&h, cx);
        h.press(cx, "escape");

        h.update(cx, |view, window, cx| {
            view.open_goto(window, cx);
            assert!(view.commands.input_has_focus(window, cx));
        });
        check(&h, cx);
        h.press(cx, "escape");

        h.update(cx, |view, window, cx| {
            view.open_filters(window, cx);
            assert!(view.commands.input_has_focus(window, cx));
        });
        check(&h, cx);
        h.press(cx, "escape");

        h.update(cx, |view, window, cx| view.toggle_navigation(window, cx));
        h.press(cx, "alt-right");
        h.assert_text(cx, Side::Right, left);
    }

    #[gpui_test_core::test]
    fn pane_actions_bind_the_selected_file_and_a_trash_prompt_cannot_follow_save_as(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open(cx, b"left\n", "右侧🧪\n".as_bytes());
        let save_copy = h.paths[1].with_file_name("right-copy.txt");
        let after_confirm = h.paths[1].with_file_name("right-renamed.txt");
        let (more, save) = h.update(cx, |view, _, _| {
            let slot = Side::Right.index();
            let menu = view.test_pane_menus[slot][2].get();
            let save = view.test_layout.pane_save_as[slot].get();
            assert!(menu.size.width > gpui_kit::px(0.) && save.size.width > gpui_kit::px(0.));
            (menu.center(), save.center())
        });
        h.visual(cx).simulate_click(more, Modifiers::default());
        h.frame(cx);
        h.press(cx, "down enter"); // Copy the right path, with the left pane active.
        h.update(cx, |view, _, cx| {
            assert_eq!(view.active, Side::Left);
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some(h.paths[1].to_string_lossy().into_owned())
            );
            view.notice = None;
            cx.notify();
        });
        h.frame(cx);
        h.visual(cx).simulate_click(save, Modifiers::default());
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| Some(save_copy.clone()));
        h.frame(cx);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), b"left\n");
        assert_eq!(fs::read(&save_copy).unwrap(), "右侧🧪\n".as_bytes());
        let pos = h.update(cx, |view, _, cx| {
            view.pane(Side::Right)
                .editor
                .read(cx)
                .input_bounds()
                .center()
        });
        h.visual(cx).simulate_click(pos, Modifiers::default());
        h.update(cx, |view, window, cx| {
            assert_eq!(view.active, Side::Right);
            assert!(
                view.pane(Side::Right)
                    .editor
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            // Simulate a delayed pane activation notification.
            view.active = Side::Left;
        });
        #[cfg(not(target_os = "macos"))]
        h.press(cx, "alt-delete");
        #[cfg(target_os = "macos")]
        h.update(cx, |view, window, cx| view.request_trash(window, cx));
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let confirmation = match &view.notice {
                Some(Notice::Trash(confirmation)) => confirmation.clone(),
                _ => panic!("expected the confirmed target and its path"),
            };
            let stamp = confirmation.file.version;
            assert_eq!(confirmation.side, Side::Right);
            assert_eq!(
                std::path::Path::new(confirmation.file.path.as_ref()),
                save_copy
            );
            // The UI still shows the original confirmation. A completed
            // asynchronous Save As in the registry cannot authorize the new path.
            let saved = view
                .state
                .save(stamp.id, Some(after_confirm.clone()), false)
                .unwrap();
            assert_eq!(saved.version, stamp.version);
            view.trash_confirmed(&confirmation, window, cx);
        });
        h.frame(cx);
        h.update(cx, |view, _, _| {
            assert!(
                matches!(&view.notice, Some(Notice::Error(error)) if error.contains("confirm"))
            );
            assert!(!view.pane(Side::Right).readonly());
        });
        h.assert_text(cx, Side::Right, "右侧🧪\n");
        for path in [h.paths[1].clone(), save_copy, after_confirm] {
            assert_eq!(fs::read(path).unwrap(), "右侧🧪\n".as_bytes());
        }
    }
}

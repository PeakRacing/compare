use std::{collections::VecDeque, path::PathBuf, sync::Arc};

use ccmp_service::{
    DocView, MergeOperation, MergePane, MergeRevision, MergeSide, TripleDiff, prepare_merge,
};
use gpui_kit::*;

use crate::{
    Busy, ComparisonRevision, Notice, SaveProblem, Side, Workspace,
    file_commands::{ChangeEdit, CopyFocus},
    geometry::{self, GutterGeometry},
};

const MERGE_LOG_LIMIT: usize = 200;

#[derive(Default)]
pub(super) struct MergeWorkspace {
    pub(super) diff: Option<(MergeRevision, Arc<TripleDiff>)>,
    pub(super) conflict_indices: Vec<usize>,
    pub(super) gutters: [GutterGeometry; 2],
    pub(super) log: VecDeque<(bool, SharedString)>,
    pub(super) show_log: bool,
}

impl Side {
    pub(super) const fn merge_pane(self) -> MergePane {
        match self {
            Self::Left => MergePane::Local,
            Self::Result => MergePane::Result,
            Self::Right => MergePane::Remote,
        }
    }

    pub(super) const fn merge_source(self) -> Option<MergeSide> {
        match self {
            Self::Left => Some(MergeSide::Local),
            Self::Right => Some(MergeSide::Remote),
            Self::Result => None,
        }
    }
}

impl Workspace {
    pub(super) fn install_merge(
        &mut self,
        docs: [DocView; 3],
        decoders: [usize; 3],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for ((side, doc), decoder) in Side::MERGE.into_iter().zip(docs).zip(decoders) {
            self.install(side, doc, decoder, None, window, cx);
        }
        self.active = Side::Result;
        self.refresh_diff(true, window, cx);
    }

    pub(super) fn merge_revision(&self) -> Option<MergeRevision> {
        if self.merge.is_none() || self.panes.iter().any(|pane| pane.desynced) {
            return None;
        }
        let [Some(local), Some(result), Some(remote)] =
            Side::MERGE.map(|side| self.pane(side).doc.as_ref())
        else {
            return None;
        };
        let docs = [local, result, remote];
        Some(MergeRevision {
            ids: docs.map(|doc| doc.doc_id),
            versions: docs.map(|doc| doc.version),
            compare_eol: self.strict_eol,
        })
    }

    pub(super) fn merge_copy(
        &mut self,
        expected: MergeRevision,
        index: usize,
        side: MergeSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((stamp, diff)) = self.merge.as_ref().and_then(|merge| merge.diff.as_ref()) else {
            return;
        };
        if !self.visible
            || self.busy.is_some()
            || *stamp != expected
            || self.merge_revision() != Some(expected)
        {
            return;
        }
        if !self.editors_committed(window, cx) {
            self.fail(
                tr!(
                    "编辑尚未提交，当前差异段不能合并。",
                    "Finish composing text before merging this change."
                ),
                cx,
            );
            return;
        }
        let Some(chunk) = diff.chunks.get(index) else {
            return;
        };
        let from = match side {
            MergeSide::Local => Side::Left,
            MergeSide::Remote => Side::Right,
        };
        let change = ChangeEdit {
            revision: ComparisonRevision::Merge(expected),
            source: (from, chunk.lines(from.merge_pane())),
            target: (Side::Result, chunk.lines(MergePane::Result)),
            unchanged: Some(tr!(
                "结果栏已经包含此侧内容。",
                "The result already contains the text from this side."
            )),
        };
        let diff = Arc::clone(diff);
        self.edit_change(
            change,
            move |state| state.prepare_merge_copy(expected, &diff.chunks[index], side),
            window,
            cx,
        );
    }

    pub(super) fn start_merge(
        &mut self,
        operation: MergeOperation,
        output: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(stamp) = self.merge_revision() else {
            return;
        };
        if !self.editors_committed(window, cx) {
            self.merge_message(
                tr!(
                    "请先完成正在输入的文本。",
                    "Finish composing the text first."
                )
                .into(),
                true,
                cx,
            );
            return;
        }
        self.busy = Some(Busy::Merging);
        self.notice = None;
        let state = self.state.clone();
        let work = cx.background_spawn(async move { prepare_merge(&state, stamp, operation) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let prepared = result.and_then(|plan| {
                    if this.merge_revision() != Some(stamp) || !this.editors_committed(window, cx) {
                        return Err(tr!(
                            "合并期间有输入发生变化，请重新合并。",
                            "An input changed during the merge. Run the merge again."
                        )
                        .into());
                    }
                    this.state.validate_merge_target(stamp)?;
                    Ok(plan)
                });
                let plan = match prepared {
                    Ok(plan) => plan,
                    Err(error) => {
                        this.busy = None;
                        this.merge_message(error, true, cx);
                        return;
                    }
                };
                let message = trf!(
                    "{}：应用 {} 段，剩余 {} 处冲突。",
                    "{}: Applied {} changes. Conflicts remaining: {}.",
                    merge_label(operation),
                    plan.applied,
                    plan.unresolved
                );
                let mut committed = stamp;
                if let Some(edit) = plan.edit {
                    committed.versions[1] += 1;
                    let endings = &mut this.panes[Side::Result.index()].edit_endings;
                    endings.stage(plan.endings);
                    endings.staged_copy = plan.ending_receipt.map(Arc::new);
                    this.apply_block_edit(Side::Result, edit, true, window, cx);
                } else if let Some(receipt) = plan.ending_receipt {
                    if !this.finish_ending_copy(
                        Side::Result,
                        receipt,
                        CopyFocus::Preserve,
                        window,
                        cx,
                    ) {
                        this.busy = None;
                        cx.notify();
                        return;
                    }
                    committed.versions[1] += 1;
                }
                // Run after the native editor delivers its edit event. Only
                // the committed result of this operation can reach --output.
                cx.defer_in(window, move |this, window, cx| {
                    this.busy = None;
                    if this.merge_revision() != Some(committed)
                        || !this.editors_committed(window, cx)
                    {
                        this.merge_message(
                            tr!(
                                "合并结果未能同步。请检查结果栏内容。",
                                "Could not sync the merge result. Check the result pane."
                            )
                            .into(),
                            true,
                            cx,
                        );
                        return;
                    }
                    this.merge_message(message, false, cx);
                    if let Some(path) = output {
                        this.write_targets(
                            [(Side::Result, Some(path), false, Some(committed.versions[1]))],
                            window,
                            cx,
                        );
                    }
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn append_merge_log(&mut self, message: &str, error: bool) {
        if let Some(merge) = &mut self.merge {
            if merge.log.len() == MERGE_LOG_LIMIT {
                merge.log.pop_front();
            }
            let time = chrono::Local::now().format("%H:%M:%S");
            merge
                .log
                .push_back((error, format!("[{time}] {message}").into()));
            merge.show_log = true;
        }
    }

    fn merge_message(&mut self, message: String, error: bool, cx: &mut Context<Self>) {
        self.append_merge_log(&message, error);
        self.set_notice(
            if error {
                Notice::Error(message)
            } else {
                Notice::Info(message)
            },
            cx,
        );
    }

    pub(super) fn log_result_saved(&mut self, side: Side, meta: &ccmp_service::DocMeta) {
        if side != Side::Result || self.merge.is_none() {
            return;
        }
        let path = &meta.path;
        let message = if meta.dirty {
            trf!(
                "已写入结果快照：{path}。后续编辑仍未保存。",
                "Saved the result snapshot to {path}. Later edits remain unsaved."
            )
        } else {
            trf!("已保存合并结果：{path}", "Saved merge result: {path}")
        };
        self.append_merge_log(&message, false);
    }

    pub(super) fn log_result_save_issue(&mut self, side: Side, problem: &SaveProblem) {
        if side != Side::Result || self.merge.is_none() {
            return;
        }
        let reason = problem.message();
        self.append_merge_log(
            &trf!(
                "未能保存合并结果：{reason}",
                "Merge result was not saved: {reason}"
            ),
            true,
        );
    }

    pub(super) fn copy_merge_log(&mut self, cx: &mut Context<Self>) {
        let Some(merge) = self.merge.as_ref().filter(|merge| !merge.log.is_empty()) else {
            return;
        };
        let text = merge
            .log
            .iter()
            .map(|(_, line)| line.as_ref())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_notice(
            Notice::Info(tr!("合并日志已复制。", "Merge log copied.").into()),
            cx,
        );
    }

    pub(super) fn clear_merge_log(&mut self, cx: &mut Context<Self>) {
        if let Some(merge) = &mut self.merge {
            merge.log.clear();
            cx.notify();
        }
    }

    pub(super) fn next_conflict(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_pane(self.command_side(window, cx), cx);
        if self
            .panes
            .iter()
            .any(|pane| geometry::composing(&pane.editor, window, cx))
        {
            return;
        }
        let Some(merge) = &self.merge else { return };
        let Some(&first) = merge.conflict_indices.first() else { return };
        let start = self.selected_change_for_step(cx).map_or_else(
            || self.partition_changes(self.cursor_line(cx).0, false),
            |i| i + 1,
        );
        let position = merge.conflict_indices.partition_point(|&index| index < start);
        let index = merge.conflict_indices.get(position).copied().unwrap_or(first);
        self.jump_to_change(index, window, cx);
    }

    pub(super) fn update_merge_geometry(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((_, diff)) = self.merge.as_ref().and_then(|merge| merge.diff.as_ref()) else {
            return;
        };
        let gutters = [[Side::Left, Side::Result], [Side::Result, Side::Right]].map(|sides| {
            let outside = sides.iter().find_map(|side| side.merge_source()).unwrap();
            geometry::visible_bands_with(
                sides.map(|side| self.pane(side).editor.read(cx)),
                window,
                &diff.chunks,
                |chunk, index| chunk.lines(sides[index].merge_pane()),
                |chunk| chunk.changed_on(outside).then_some(chunk.kind),
            )
        });
        let merge = self.merge.as_mut().unwrap();
        if merge.gutters != gutters {
            merge.gutters = gutters;
            cx.notify();
        }
    }
}

pub(super) fn merge_label(operation: MergeOperation) -> &'static str {
    match operation {
        MergeOperation::Auto => tr!("自动合并", "Auto-merge"),
        MergeOperation::Pull(MergeSide::Local) => {
            tr!("合入本地非冲突差异", "Merge non-conflicting local changes")
        }
        MergeOperation::Pull(MergeSide::Remote) => {
            tr!("合入远端非冲突差异", "Merge non-conflicting remote changes")
        }
        MergeOperation::Resolve(MergeSide::Local) => tr!("全部采用本地", "Use local everywhere"),
        MergeOperation::Resolve(MergeSide::Remote) => tr!("全部采用远端", "Use remote everywhere"),
    }
}

use std::sync::Arc;

use ccmp_service::SaveError;
use gpui_kit::{
    component::{StyledExt, button::ButtonVariants, tooltip::Tooltip},
    prelude::FluentBuilder,
    *,
};

use crate::{
    Notice, Replace, Side, Workspace, temporary_destination_message,
    ui::{Palette, action, encoding_display_name},
};

#[derive(Default)]
pub(super) struct SaveReport {
    pub(super) saved: usize,
    pub(super) issues: Vec<Arc<SaveIssue>>,
}

impl SaveReport {
    pub(super) fn remove_document(&mut self, id: u64) {
        self.issues.retain(|issue| issue.doc_id != id);
    }
}

pub(super) struct SaveIssue {
    doc_id: u64,
    pub(super) problem: SaveProblem,
}

pub(super) enum SaveProblem {
    Write(SaveError),
    Recovery(String),
    Message(String),
}

impl SaveProblem {
    pub(super) fn message(&self) -> String {
        match self {
            Self::Write(SaveError::ExternalChange { path }) => trf!(
                "磁盘上的文件已变化。编辑仍保留：{path}",
                "The file changed on disk. Your edits are still here: {path}"
            ),
            Self::Write(SaveError::DestinationChange { path, .. }) => trf!(
                "副本目标已变化，请重新选择：{path}",
                "The copy destination changed. Choose a destination again: {path}"
            ),
            Self::Write(SaveError::TemporaryDestination { path, .. }) => {
                temporary_destination_message(path)
            }
            Self::Write(SaveError::EncodingLoss { encoding }) => {
                let encoding = encoding_display_name(encoding);
                trf!(
                    "{encoding} 无法表示当前编辑。可以另存为 UTF-8。",
                    "{encoding} cannot represent your edits. You can save a UTF-8 copy."
                )
            }
            Self::Write(SaveError::LossySource) => tr!(
                "读取时有字节无法解码。请选择其他解码器，或另存为 UTF-8。",
                "Some bytes could not be decoded. Choose another encoding or save as UTF-8."
            )
            .into(),
            Self::Write(SaveError::ReadOnly) => tr!(
                "此文件已锁定。可以另存为副本。",
                "This file is locked. You can save a copy."
            )
            .into(),
            Self::Recovery(reason) => trf!(
                "编辑器与文档未同步。文本仍在，可恢复为 UTF-8 副本。{reason}",
                "The editor is out of sync. Your text is still here and can be recovered to a UTF-8 copy. {reason}"
            ),
            Self::Write(SaveError::Io { message }) | Self::Message(message) => message.clone(),
        }
    }

    fn copy_options(&self) -> Option<(&'static str, bool)> {
        Some(match self {
            Self::Write(SaveError::ExternalChange { .. } | SaveError::ReadOnly) => {
                (tr!("另存为…", "Save as…"), false)
            }
            Self::Write(SaveError::EncodingLoss { .. } | SaveError::LossySource) => {
                (tr!("另存为 UTF-8…", "Save as UTF-8…"), true)
            }
            Self::Write(
                SaveError::DestinationChange { utf8, .. }
                | SaveError::TemporaryDestination { utf8, .. },
            ) => (tr!("重新选择文件…", "Choose a file…"), *utf8),
            Self::Recovery(_) => (tr!("恢复为 UTF-8 副本…", "Recover to a UTF-8 copy…"), true),
            _ => return None,
        })
    }
}

impl Workspace {
    pub(super) fn save_issue_at(&self, side: Side) -> Option<&Arc<SaveIssue>> {
        let id = self.pane(side).doc.as_ref()?.doc_id;
        self.save_report
            .issues
            .iter()
            .find(|issue| issue.doc_id == id)
    }

    pub(super) fn record_save_issue(&mut self, side: Side, problem: SaveProblem) {
        let Some(doc) = self.panes[side.index()].doc.as_ref() else {
            return;
        };
        self.save_report.remove_document(doc.doc_id);
        self.save_report.issues.push(Arc::new(SaveIssue {
            doc_id: doc.doc_id,
            problem,
        }));
    }

    pub(super) fn show_save_issues(
        &mut self,
        saved: usize,
        issues: impl IntoIterator<Item = (Side, SaveProblem)>,
        cx: &mut Context<Self>,
    ) {
        self.save_report.saved = saved;
        for (side, problem) in issues {
            self.log_result_save_issue(side, &problem);
            // Edits can lose synchronization while an earlier save is running.
            // Keep recovery for the current editor contents available in that case.
            let problem =
                if self.pane(side).desynced && !matches!(problem, SaveProblem::Recovery(_)) {
                    SaveProblem::Recovery(problem.message())
                } else {
                    problem
                };
            self.record_save_issue(side, problem);
        }
        cx.notify();
    }

    pub(super) fn save_recovery_side(&self, issue: &Arc<SaveIssue>) -> Option<Side> {
        if !self.visible || self.busy.is_some() || self.confirming_file_action() {
            return None;
        }
        self.sides().iter().copied().find(|&side| {
            self.save_issue_at(side)
                .is_some_and(|current| Arc::ptr_eq(current, issue))
        })
    }

    fn confirming_file_action(&self) -> bool {
        matches!(self.notice, Some(Notice::Discard(_) | Notice::Trash(..)))
    }

    pub(super) fn render_save_report(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.save_report.issues.is_empty() || self.confirming_file_action() {
            return None;
        }
        let issues: Vec<_> = self
            .sides()
            .iter()
            .filter_map(|&side| Some((side, self.save_issue_at(side)?.clone())))
            .collect();
        let count = issues.len();
        if count == 0 {
            return None;
        }
        let saved = self.save_report.saved;
        let displayed: Vec<_> = issues.iter().map(|(_, issue)| issue.clone()).collect();
        Some(
            div()
                .flex()
                .flex_col()
                .bg(p.paper)
                .border_b_1()
                .border_color(p.line)
                .when(saved > 0 || count > 1, |report| {
                    report.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .py_1()
                            .child(trf!(
                                "已写入 {saved} 栏，{count} 栏需要处理。",
                                "Wrote {saved} panes. {count} need attention."
                            ))
                            .when(count > 1, |header| {
                                header.child(
                                    action("dismiss-save-report", tr!("关闭", "Close"), true)
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.save_report.issues.retain(|current| {
                                                !displayed
                                                    .iter()
                                                    .any(|issue| Arc::ptr_eq(current, issue))
                                            });
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                })
                .children(
                    issues
                        .into_iter()
                        .map(|(side, issue)| self.render_save_issue(side, issue, p, cx)),
                ),
        )
    }

    fn render_save_issue(
        &self,
        side: Side,
        issue: Arc<SaveIssue>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let doc = self
            .pane(side)
            .doc
            .as_ref()
            .expect("save issue has a document");
        let label = format!("{} · {}", self.side_label(side), doc.name);
        let path: SharedString = doc.path.clone().into();
        let enabled = self.busy.is_none();
        let mut row = div()
            .id(("save-issue", side.index()))
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(p.text)
                    .child(
                        div()
                            .id("save-issue-path")
                            .truncate()
                            .text_xs()
                            .font_semibold()
                            .child(label)
                            .tooltip(move |window, cx| {
                                Tooltip::new(path.clone()).build(window, cx)
                            }),
                    )
                    .child(issue.problem.message()),
            );
        if matches!(
            issue.problem,
            SaveProblem::Write(SaveError::ExternalChange { .. })
        ) {
            let target = issue.clone();
            let reload = action(
                "recover-reload",
                tr!("重新载入…", "Reload…"),
                enabled && self.can_reload(side),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(side) = this.save_recovery_side(&target) {
                    this.request_replace(Replace::Reload(side, None), window, cx);
                }
            }));
            #[cfg(test)]
            let reload = crate::ui::measure_control(
                reload,
                self.test_layout.recovery_reload[side.index()].clone(),
            );
            row = row.child(reload);
        }
        if let Some((label, utf8)) = issue.problem.copy_options() {
            let target = issue.clone();
            let copy = action("recover-copy", label, enabled).on_click(cx.listener(
                move |this, _, window, cx| {
                    if let Some(side) = this.save_recovery_side(&target) {
                        this.save(side, true, utf8, window, cx);
                    }
                },
            ));
            #[cfg(test)]
            let copy = crate::ui::measure_control(
                copy,
                self.test_layout.recovery_copy[side.index()].clone(),
            );
            row = row.child(copy);
        }
        row.child(
            action("dismiss-save-issue", tr!("取消", "Cancel"), true)
                .ghost()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.save_report
                        .issues
                        .retain(|current| !Arc::ptr_eq(current, &issue));
                    cx.notify();
                })),
        )
    }
}

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::Arc,
};

use ccmp_service::RemovalSnapshot;
use ccmp_service::repository::{self, EntryState, VcAction, VcCommand, VcEntry, VcStatus};
use gpui_kit::{
    component::{
        StyledExt,
        button::ButtonVariants,
        input::{InputEvent as TextEvent, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};

use crate::{
    ui::{Palette, action},
    workbench::{OpenRequest, OpenTabs, WorkspacePicker},
};

#[cfg(test)]
#[path = "repository_view_tests.rs"]
mod tests;

enum Job {
    Refresh,
    File {
        action: VcAction,
        entry: VcEntry,
        confirmed: Option<FileSnapshot>,
    },
    Commit {
        message: String,
        revision: u64,
    },
    Remote(VcCommand),
}

struct FileSnapshot {
    worktree: RemovalSnapshot,
    git_index: Option<Vec<u8>>,
}

struct Confirmation {
    id: u64,
    revision: u64,
    index: usize,
    action: VcAction,
    snapshot: FileSnapshot,
}

#[derive(Default)]
struct JobResult {
    message: Option<(bool, String)>,
    log: Option<CommandLog>,
    committed: Option<u64>,
}

struct CommandLog {
    command: VcCommand,
    success: bool,
    output: String,
}

struct CommandConsole {
    log: CommandLog,
    preview: Entity<TextareaState>,
    page: Option<usize>,
}

impl CommandConsole {
    fn page_count(&self) -> usize {
        self.log.output.len().div_ceil(OUTPUT_PAGE_BYTES)
    }
}

pub(crate) struct RepositoryView {
    status: Arc<VcStatus>,
    visible: Arc<[usize]>,
    filters: [bool; 3],
    selected: Option<usize>,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    revision: u64,
    busy: bool,
    valid: bool,
    confirmation: Option<Confirmation>,
    confirmation_generation: u64,
    notice: Option<(bool, String)>,
    console: Option<CommandConsole>,
    message: Entity<TextareaState>,
    message_revision: u64,
    _watch_message: Subscription,
    #[cfg(test)]
    refresh_gate: Option<async_channel::Receiver<()>>,
    #[cfg(test)]
    compare_focus: Option<[FocusHandle; 3]>,
}

impl EventEmitter<OpenTabs> for RepositoryView {}
impl EventEmitter<WorkspacePicker> for RepositoryView {}

pub(crate) fn verify_snapshot_root(root: &Path, adapter: &str) -> Result<(), String> {
    if repository::kind_at(root).is_some_and(|kind| kind.as_str() == adapter) {
        Ok(())
    } else {
        Err(trf!(
            "原版本库已不可用：{}。恢复后可刷新，或重新打开版本库。",
            "The original repository is unavailable: {}. Restore it and refresh, or reopen the repository.",
            root.display()
        ))
    }
}

impl RepositoryView {
    pub(crate) fn relabel_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.message.update(cx, |input, cx| {
            input.set_placeholder(tr!("输入提交说明", "Enter commit message"), window, cx)
        });
    }

    pub(crate) fn new(status: VcStatus, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr!("输入提交说明", "Enter commit message"))
                .auto_grow(2, 4)
        });
        let watch_message = cx.subscribe(&message, |this, _, event: &TextEvent, cx| {
            if matches!(event, TextEvent::Change) {
                this.message_revision = this.message_revision.wrapping_add(1);
                cx.notify();
            }
        });
        let mut view = Self {
            status: Arc::new(status),
            visible: Arc::from([]),
            filters: [true; 3],
            selected: None,
            list_focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::default(),
            revision: 0,
            busy: false,
            valid: true,
            confirmation: None,
            confirmation_generation: 0,
            notice: None,
            console: None,
            message,
            message_revision: 0,
            _watch_message: watch_message,
            #[cfg(test)]
            refresh_gate: None,
            #[cfg(test)]
            compare_focus: None,
        };
        view.rebuild_visible();
        view
    }

    pub(crate) fn root(&self) -> &str {
        &self.status.root
    }
    pub(crate) fn busy(&self) -> bool {
        self.busy
    }

    fn interactive(&self) -> bool {
        self.valid && !self.busy && self.confirmation.is_none()
    }

    pub(crate) fn list_focus_handle(&self) -> FocusHandle {
        self.list_focus.clone()
    }

    pub(crate) fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.confirmation_generation = self.confirmation_generation.wrapping_add(1);
        if self.confirmation.take().is_some() {
            cx.notify();
        }
    }

    fn selected_row(&self) -> Option<usize> {
        self.selected
            .and_then(|index| self.visible.binary_search(&index).ok())
    }

    fn actionable_entry(&self, revision: u64, index: usize) -> Option<&VcEntry> {
        if !self.interactive()
            || self.revision != revision
            || self.visible.binary_search(&index).is_err()
        {
            return None;
        }
        self.status.entries.get(index)
    }

    fn list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.list_focus.is_focused(window)
            || event.keystroke.modifiers != Modifiers::default()
            || !self.interactive()
        {
            return;
        }
        let Some(last) = self.visible.len().checked_sub(1) else {
            return;
        };
        let current = self.selected_row();
        let key = event.keystroke.key.as_str();
        let row = match key {
            "home" => 0,
            "end" => last,
            "up" => current.unwrap_or(0).saturating_sub(1),
            "down" => current.map_or(0, |row| (row + 1).min(last)),
            "pageup" | "pagedown" => {
                let height = self.scroll.0.borrow().base_handle.bounds().size.height;
                let page = (height / VC_ROW_HEIGHT).floor().max(1.) as usize;
                current.map_or(0, |row| {
                    if key == "pageup" {
                        row.saturating_sub(page)
                    } else {
                        row.saturating_add(page).min(last)
                    }
                })
            }
            "enter" => {
                if !event.is_held
                    && let Some(row) = current
                {
                    self.compare(self.revision, self.visible[row], cx);
                }
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.selected = Some(self.visible[row]);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    fn rebuild_visible(&mut self) {
        self.visible = self
            .status
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| {
                let show = match entry.state {
                    EntryState::Ignored => false,
                    EntryState::New | EntryState::Unversioned => self.filters[1],
                    EntryState::Conflict => self.filters[2],
                    _ => self.filters[0],
                };
                show.then_some(i)
            })
            .collect();
        if let Some(row) = self.selected_row() {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        if self
            .confirmation
            .as_ref()
            .is_some_and(|preview| self.visible.binary_search(&preview.index).is_err())
        {
            self.confirmation = None;
        }
    }

    pub(crate) fn compare(&mut self, revision: u64, index: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self
            .actionable_entry(revision, index)
            .filter(|entry| has_file_target(entry))
        {
            cx.emit(OpenTabs(vec![OpenRequest::repository_file(
                PathBuf::from(&self.status.root),
                self.status.vcs.clone(),
                entry.clone(),
            )]));
        }
    }

    pub(crate) fn file_action(
        &mut self,
        revision: u64,
        index: usize,
        action: VcAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.actionable_entry(revision, index) else {
            return;
        };
        if !file_actions(entry, &self.status).any(|(choice, _)| choice == action) {
            return;
        }
        if matches!(action, VcAction::Discard | VcAction::Remove) {
            self.preview_file_action(revision, index, action, window, cx);
        } else {
            self.run(
                Job::File {
                    action,
                    entry: entry.clone(),
                    confirmed: None,
                },
                window,
                cx,
            );
        }
    }

    fn preview_file_action(
        &mut self,
        revision: u64,
        index: usize,
        action: VcAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = PathBuf::from(&self.status.root);
        let adapter = self.status.vcs.clone();
        let entry = &self.status.entries[index];
        let path = entry.path.clone();
        let was_missing = entry.state == EntryState::Missing;
        self.busy = true;
        self.notice = None;
        self.confirmation_generation = self.confirmation_generation.wrapping_add(1);
        let id = self.confirmation_generation;
        let work = cx.background_spawn(async move {
            verify_snapshot_root(&root, &adapter)?;
            let snapshot = snapshot_target(&root, &adapter, &path)?;
            if was_missing && snapshot.worktree.exists() {
                return Err(entry_changed(&snapshot.worktree.display_path()));
            }
            Ok(Confirmation {
                id,
                revision,
                index,
                action,
                snapshot,
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.busy = false;
                if this.confirmation_generation == id
                    && this.actionable_entry(revision, index).is_some()
                {
                    match result {
                        Ok(preview) => this.confirmation = Some(preview),
                        Err(error) => this.notice = Some((true, error)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .confirmation
            .as_ref()
            .is_none_or(|preview| preview.id != id)
        {
            return;
        }
        let confirmation = self.confirmation.take().unwrap();
        let Some(entry) = self.actionable_entry(confirmation.revision, confirmation.index) else {
            cx.notify();
            return;
        };
        self.run(
            Job::File {
                action: confirmation.action,
                entry: entry.clone(),
                confirmed: Some(confirmation.snapshot),
            },
            window,
            cx,
        );
    }

    fn commit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive()
            || !self.status.capabilities.commit
            || self.message.update(cx, |state, cx| {
                state.marked_text_range(window, cx).is_some()
            })
        {
            return;
        }
        let message = self.message.read(cx).value();
        if !message.trim().is_empty() {
            self.run(
                Job::Commit {
                    message: message.to_string(),
                    revision: self.message_revision,
                },
                window,
                cx,
            );
        }
    }

    fn show_command_output(
        &mut self,
        log: CommandLog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preview = cx.new(|cx| {
            let text = if log.output.is_empty() {
                tr!("（无输出）", "(no output)").into()
            } else {
                output_preview(&log.output)
            };
            let mut state = TextareaState::new(window, cx).default_value(text.into_owned());
            state.set_readonly(true, cx);
            state
        });
        self.console = Some(CommandConsole {
            log,
            preview,
            page: None,
        });
    }

    fn show_command_page(
        &mut self,
        page: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(console) = &mut self.console else {
            return;
        };
        let pages = console.page_count();
        if pages <= 2 || page == console.page || page.is_some_and(|page| page >= pages) {
            return;
        }
        let output = console.log.output.as_str();
        let text = match page {
            Some(page) => {
                let start = output_page_boundary(output, page * OUTPUT_PAGE_BYTES);
                let end = output_page_boundary(output, (page + 1) * OUTPUT_PAGE_BYTES);
                Cow::Borrowed(&output[start..end])
            }
            None => output_preview(output),
        };
        console
            .preview
            .update(cx, |state, cx| state.set_value(text.as_ref(), window, cx));
        console.page = page;
        cx.notify();
    }

    fn copy_command_output(&self, cx: &mut App) {
        if let Some(console) = &self.console {
            cx.write_to_clipboard(ClipboardItem::new_string(console.log.output.clone()));
        }
    }

    fn run(&mut self, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || (!matches!(job, Job::Refresh) && !self.interactive()) {
            return;
        }
        if let Job::Remote(command) = &job {
            let caps = self.status.capabilities;
            if !match command {
                VcCommand::Update => caps.update,
                VcCommand::Push => caps.push,
            } {
                return;
            }
            self.console = None;
        }
        self.busy = true;
        self.confirmation = None;
        self.notice = None;
        let root = PathBuf::from(&self.status.root);
        let adapter = self.status.vcs.clone();
        let command = (!matches!(job, Job::Refresh)).then(|| {
            let root = root.clone();
            let adapter = adapter.clone();
            cx.background_spawn(async move { run_job(job, &root, &adapter) })
        });
        #[cfg(test)]
        let refresh_gate = self.refresh_gate.take();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(command) = command {
                let result = command.await;
                let applied = this.update_in(cx, |this, window, cx| {
                    this.notice = result.message;
                    if let Some(log) = result.log {
                        this.show_command_output(log, window, cx);
                    }
                    if result.committed == Some(this.message_revision) {
                        this.message.update(cx, |state, cx| {
                            if state.marked_text_range(window, cx).is_none() {
                                state.set_value("", window, cx);
                            }
                        });
                    }
                    cx.notify();
                });
                if applied.is_err() {
                    return;
                }
            }
            // A failing command can still change the working copy, so refresh
            // once and keep controls disabled until the new snapshot arrives.
            let status: Result<VcStatus, String> = cx
                .background_spawn(async move {
                    #[cfg(test)]
                    if let Some(gate) = refresh_gate {
                        let _ = gate.recv().await;
                    }
                    verify_snapshot_root(&root, &adapter)?;
                    let status = repository::status_at(&root).map_err(|error| error.to_string())?;
                    if status.vcs != adapter {
                        return Err(tr!(
                            "版本库类型已变化，请重新打开。",
                            "The repository type changed. Reopen the repository."
                        )
                        .into());
                    }
                    Ok(status)
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.busy = false;
                match status {
                    Ok(status) => {
                        let selected = this.selected.and_then(|i| this.status.entries.get(i));
                        this.selected = selected.and_then(|old| {
                            status
                                .entries
                                .iter()
                                .position(|entry| entry.path == old.path)
                        });
                        this.status = Arc::new(status);
                        this.revision += 1;
                        this.valid = true;
                        this.rebuild_visible();
                    }
                    Err(error) => {
                        this.valid = false;
                        this.notice = Some((
                            true,
                            if let Some((_, message)) = this.notice.take() {
                                trf!(
                                    "{message} · 无法刷新：{error}",
                                    "{message} · Refresh failed: {error}"
                                )
                            } else {
                                trf!("无法刷新：{error}", "Could not refresh: {error}")
                            },
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn file_tools(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let entry = &self.status.entries[index];
        let revision = self.revision;
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .child(
                action(
                    "vc-compare-selected",
                    tr!("比较选中文件", "Compare selected file"),
                    self.interactive() && has_file_target(entry),
                )
                .primary()
                .on_click(cx.listener(move |this, _, _, cx| this.compare(revision, index, cx))),
            )
            .children(file_actions(entry, &self.status).enumerate().map(
                |(i, (action_id, label))| {
                    action(("vc-file-action", i), label, self.interactive())
                        .ghost()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.file_action(revision, index, action_id, window, cx)
                        }))
                },
            ))
    }
}

fn run_job(job: Job, root: &Path, adapter: &str) -> JobResult {
    let mut result = JobResult::default();
    let verified = verify_snapshot_root(root, adapter);
    match job {
        Job::Refresh => {}
        Job::File {
            action,
            entry,
            confirmed,
        } => {
            let rename_from = if action == VcAction::Unstage
                && entry.staged
                && entry.state == EntryState::Removed
            {
                entry.old_path.as_deref()
            } else {
                None
            };
            let answer = verified.and_then(|()| {
                if matches!(action, VcAction::Discard | VcAction::Remove) {
                    let Some(preview) = confirmed else {
                        return Err(tr!(
                            "请重新预览并确认此操作。",
                            "Preview and confirm this action again."
                        )
                        .into());
                    };
                    let actual = snapshot_target(root, adapter, &entry.path)?;
                    if actual.worktree != preview.worktree {
                        return Err(entry_changed(&preview.worktree.display_path()));
                    }
                    if actual.git_index != preview.git_index {
                        let path = preview.worktree.display_path();
                        return Err(trf!(
                            "Git 暂存内容已变化，请确认当前状态后重试：{path}",
                            "The Git index entry changed. Review its current state and try again: {path}"
                        ));
                    }
                }
                repository::action_for_selection(
                    root,
                    action,
                    std::slice::from_ref(&entry.path),
                    rename_from,
                )
                .map_err(|error| error.to_string())
            });
            result.message = Some(match answer {
                Ok(()) => (false, format!("{}：{}", action_label(action), entry.path)),
                Err(error) => (true, error),
            });
        }
        Job::Commit { message, revision } => {
            let answer = verified.and_then(|()| {
                repository::commit(root, &message).map_err(|error| error.to_string())
            });
            result.committed = answer.is_ok().then_some(revision);
            result.message = Some(match answer {
                Ok(()) => (false, tr!("提交完成。", "Commit complete.").into()),
                Err(error) => (true, error),
            });
        }
        Job::Remote(command) => {
            let answer = verified.and_then(|()| {
                repository::command(root, command).map_err(|error| error.to_string())
            });
            let (success, output) = match answer {
                Ok(out) => (out.success, out.output),
                Err(error) => (false, error),
            };
            result.log = Some(CommandLog {
                command,
                success,
                output,
            });
        }
    }
    result
}

fn snapshot_target(root: &Path, adapter: &str, path: &str) -> Result<FileSnapshot, String> {
    let relative = repository::checked_relative(path).map_err(|error| error.to_string())?;
    let git_index = if adapter == "git" {
        Some(repository::git_index_entries(root, path).map_err(|error| error.to_string())?)
    } else {
        None
    };
    let worktree = RemovalSnapshot::capture(root, relative)?;
    Ok(FileSnapshot {
        worktree,
        git_index,
    })
}

fn entry_changed(path: &str) -> String {
    trf!(
        "目标已变化，请确认当前状态后重试：{path}",
        "The entry changed. Review its current state and try again: {path}"
    )
}

fn has_file_target(entry: &VcEntry) -> bool {
    entry.path != "." && entry.state != EntryState::Error
}

fn file_actions(
    entry: &VcEntry,
    status: &VcStatus,
) -> impl Iterator<Item = (VcAction, &'static str)> {
    let caps = status.capabilities;
    let state = entry.state;
    let available = has_file_target(entry) && state != EntryState::NeedsUpdate;
    let tracked_change = matches!(state, EntryState::Modified | EntryState::Removed);
    [
        (
            caps.add
                && !(state == EntryState::Conflict && status.vcs == "cvs")
                && matches!(
                    state,
                    EntryState::Conflict
                        | EntryState::New
                        | EntryState::Unversioned
                        | EntryState::Modified
                        | EntryState::Removed
                ),
            if state == EntryState::Conflict && status.vcs == "svn" {
                VcAction::Resolve
            } else {
                VcAction::Add
            },
            if state == EntryState::Conflict {
                tr!("标记已解决", "Mark resolved")
            } else {
                tr!("添加 / 暂存", "Add / stage")
            },
        ),
        (
            caps.unstage && entry.staged && state != EntryState::Conflict,
            VcAction::Unstage,
            tr!("取消暂存", "Unstage"),
        ),
        (
            caps.discard && tracked_change,
            VcAction::Discard,
            tr!("放弃工作区修改…", "Discard working tree changes…"),
        ),
        (
            caps.remove && (tracked_change || state == EntryState::Missing),
            VcAction::Remove,
            tr!("移除…", "Remove…"),
        ),
    ]
    .into_iter()
    .filter_map(move |(enabled, action, label)| (available && enabled).then_some((action, label)))
}

fn row_actions(
    owner: WeakEntity<RepositoryView>,
    revision: u64,
    index: usize,
    enabled: bool,
    name: &str,
) -> impl IntoElement {
    action(
        ("vc-row-actions", index),
        tr!("操作 ▾", "Actions ▾"),
        enabled,
    )
    .ghost()
    .compact()
    .accessibility_id(trf!("{}的版本库操作", "Repository actions for {}", name))
    .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, cx| {
        let Some(view) = owner.upgrade() else {
            return menu;
        };
        let view = view.read(cx);
        let Some(entry) = view.actionable_entry(revision, index) else {
            return menu;
        };
        for (choice, label) in file_actions(entry, &view.status) {
            let owner = owner.clone();
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let owner = owner.clone();
                window.defer(cx, move |window, cx| {
                    let _ = owner.update(cx, |view, cx| {
                        view.file_action(revision, index, choice, window, cx)
                    });
                });
            }));
        }
        menu
    })
}

fn action_label(action: VcAction) -> &'static str {
    match action {
        VcAction::Add => tr!("已添加或暂存", "Added or staged"),
        VcAction::Resolve => tr!("已标记解决", "Marked resolved"),
        VcAction::Unstage => tr!("已取消暂存", "Unstaged"),
        VcAction::Discard => tr!("放弃修改", "Discard changes"),
        VcAction::Remove => tr!("移除文件", "Remove file"),
    }
}

fn state_label(entry: &VcEntry, p: Palette) -> (&'static str, Rgba) {
    if entry.old_path.is_some() {
        match entry.state {
            EntryState::Modified | EntryState::Removed => return (tr!("↪ 重命名", "↪ Renamed"), p.changed),
            EntryState::New => return (tr!("↪ 已复制", "↪ Copied"), p.added),
            _ => {}
        }
    }
    match entry.state {
        EntryState::Modified => (tr!("≠ 修改", "≠ Modified"), p.changed),
        EntryState::NeedsUpdate => (tr!("↓ 待更新", "↓ Needs update"), p.teal),
        EntryState::New => (tr!("＋ 新增", "+ Added"), p.added),
        EntryState::Missing => (tr!("− 缺失", "− Missing"), p.removed),
        EntryState::Removed => (tr!("− 已移除", "− Removed"), p.removed),
        EntryState::Conflict => (tr!("! 冲突", "! Conflict"), p.conflict),
        EntryState::Unversioned => (tr!("? 未跟踪", "? Untracked"), p.teal),
        EntryState::Error => (tr!("! 错误", "! Error"), p.removed),
        EntryState::Same => (tr!("= 相同", "= Same"), p.muted),
        EntryState::Ignored => (tr!("· 忽略", "· Ignored"), p.muted),
    }
}

const OUTPUT_PAGE_BYTES: usize = 64 * 1024;

fn output_page_boundary(output: &str, offset: usize) -> usize {
    let offset = output.floor_char_boundary(offset.min(output.len()));
    // Keep a Windows line ending in the same page.
    if output.as_bytes().get(offset) == Some(&b'\n')
        && offset > 0
        && output.as_bytes()[offset - 1] == b'\r'
    {
        offset - 1
    } else {
        offset
    }
}

fn output_preview(output: &str) -> Cow<'_, str> {
    if output.len() <= 2 * OUTPUT_PAGE_BYTES {
        return Cow::Borrowed(output);
    }
    let mut head = OUTPUT_PAGE_BYTES;
    let mut tail = output.len() - OUTPUT_PAGE_BYTES;
    while !output.is_char_boundary(head) {
        head -= 1;
    }
    while !output.is_char_boundary(tail) {
        tail += 1;
    }
    let marker = tr!(
        "\n…（仅显示开头和末尾，可分页查看完整输出）…\n",
        "\n… (showing the beginning and end; view the full output by page) …\n"
    );
    let mut preview = String::with_capacity(head + marker.len() + output.len() - tail);
    preview.push_str(&output[..head]);
    preview.push_str(marker);
    preview.push_str(&output[tail..]);
    Cow::Owned(preview)
}

const VC_ROW_HEIGHT: Pixels = px(32.);

impl Render for RepositoryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let visible = self.visible.clone();
        let status = self.status.clone();
        let selected = self.selected_row().map(|row| self.visible[row]);
        let revision = self.revision;
        let enabled = self.interactive();
        let weak = cx.entity().downgrade();
        #[cfg(test)]
        let compare_focus = self.compare_focus.clone();
        let list_focus = self.list_focus.clone();
        let list = uniform_list("vc-file-list", visible.len(), move |range, window, _| {
            range
                .map(|row| {
                    let index = visible[row];
                    let entry = &status.entries[index];
                    let (label, color) = state_label(entry, p);
                    let path: SharedString = match &entry.old_path {
                        Some(old) => format!("{}  ←  {old}", entry.path),
                        None => entry.path.clone(),
                    }
                    .into();
                    let weak_row = weak.clone();
                    let weak_compare = weak.clone();
                    let compare_enabled = enabled && has_file_target(entry);
                    let compare_button = action(
                        ("vc-compare-row", index),
                        tr!("比较", "Comparison"),
                        compare_enabled,
                    )
                    .ghost()
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let _ =
                            weak_compare.update(cx, |this, cx| this.compare(revision, index, cx));
                    });
                    #[cfg(test)]
                    let compare_button = compare_button.when_some(
                        compare_focus.as_ref().and_then(|focus| focus.get(index)),
                        |button, focus| button.track_focus(focus),
                    );
                    let compare_control = div()
                        .id(("vc-compare-control", index))
                        .flex_shrink_0()
                        .when(compare_enabled, |control| {
                            let weak_compare = weak.clone();
                            control.on_key_down(move |event, window, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    window.prevent_default();
                                    if !event.is_held {
                                        let _ = weak_compare.update(cx, |this, cx| {
                                            this.compare(revision, index, cx);
                                        });
                                    }
                                }
                            })
                        })
                        .child(compare_button);
                    div()
                        .id(("vc-row", index))
                        .when(window.is_a11y_active(), |row| {
                            let staged = if entry.staged { tr!("，已暂存", ", Staged") } else { "" };
                            row.role(Role::ListBoxOption)
                                .aria_label(format!("{path}, {label}{staged}"))
                                .aria_selected(selected == Some(index))
                                .when(selected == Some(index) && list_focus.is_focused(window), |row| {
                                    row.aria_active_descendant()
                                })
                        })
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(VC_ROW_HEIGHT)
                        .px_3()
                        .bg(if selected == Some(index) {
                            p.inset
                        } else {
                            p.paper
                        })
                        .border_b_1()
                        .border_color(p.line)
                        .hover(|row| row.bg(p.inset))
                        .cursor_pointer()
                        .on_click(move |event, window, cx| {
                            let _ = weak_row.update(cx, |this, cx| {
                                if this.actionable_entry(revision, index).is_none() {
                                    return;
                                }
                                this.list_focus.focus(window, cx);
                                this.selected = Some(index);
                                if event.click_count() == 2 {
                                    this.compare(revision, index, cx);
                                }
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .w(px(78.))
                                .flex_shrink_0()
                                .text_color(color)
                                .text_xs()
                                .font_semibold()
                                .child(label),
                        )
                        .child(
                            div()
                                .id(("vc-path", index))
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .child(path.clone())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(path.clone()).build(window, cx)
                                }),
                        )
                        .when(entry.staged, |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(p.teal)
                                    .child(tr!("已暂存", "Staged")),
                            )
                        })
                        .child(compare_control)
                        .when(file_actions(entry, &status).next().is_some(), |row| {
                            row.child(row_actions(
                                weak.clone(),
                                revision,
                                index,
                                enabled,
                                &entry.path,
                            ))
                        })
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();

        let selected_label = selected
            .map(|i| self.status.entries[i].path.clone())
            .unwrap_or_else(|| tr!("未选择文件", "No file selected").into());
        let branch = self
            .status
            .branch
            .as_deref()
            .unwrap_or(tr!("当前版本", "Current revision"));
        let title = format!("{} · {branch}", self.status.vcs);
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(p.paper)
            .text_color(p.text)
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(div().font_semibold().child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(self.status.root.clone()),
                            ),
                    )
                    .child(
                        action(
                            "vc-open",
                            tr!("打开版本库…", "Open repository…"),
                            !self.busy && self.confirmation.is_none(),
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(WorkspacePicker::Repository))),
                    )
                    .child(
                        action(
                            "vc-refresh",
                            if self.busy {
                                tr!("处理中…", "Working…")
                            } else {
                                tr!("刷新", "Refresh")
                            },
                            !self.busy,
                        )
                        .ghost()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.run(Job::Refresh, window, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(tr!("显示", "Display")),
                    )
                    .children(
                        [
                            tr!("已修改", "Modified"),
                            tr!("新增 / 未跟踪", "Added / untracked"),
                            tr!("冲突", "Conflicts"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, label)| {
                            let selected = self.filters[i];
                            let button = action(("vc-filter", i), label, true);
                            (if selected {
                                button.primary()
                            } else {
                                button.ghost()
                            })
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.filters[i] = !this.filters[i];
                                    this.rebuild_visible();
                                    cx.notify();
                                },
                            ))
                        }),
                    )
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(p.muted).child(trf!(
                        "{} / {} 项 · {} ms",
                        "{} / {} entries · {} ms",
                        self.visible.len(),
                        self.status.entries.len(),
                        self.status.elapsed_ms
                    ))),
            )
            .children(self.notice.as_ref().map(|(error, message)| {
                div()
                    .px_3()
                    .py_1()
                    .text_color(if *error { p.removed } else { p.teal })
                    .child(message.clone())
            }))
            .children(self.confirmation.as_ref().map(|confirm| {
                let id = confirm.id;
                let target = confirm.snapshot.worktree.display_path();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(p.inset)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(p.removed)
                            .child(format!("{}：{target}", action_label(confirm.action))),
                    )
                    .child(
                        action(("vc-confirm", id), tr!("确认", "Confirm"), true)
                            .danger()
                            .on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.confirm(id, window, cx)
                                }),
                            ),
                    )
                    .child(
                        action(("vc-cancel", id), tr!("取消", "Cancel"), true)
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this
                                    .confirmation
                                    .as_ref()
                                    .is_some_and(|preview| preview.id == id)
                                {
                                    this.confirmation = None;
                                    cx.notify();
                                }
                            })),
                    )
            }))
            .child(
                div()
                    .id("vc-list")
                    .role(Role::ListBox)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .track_focus(&self.list_focus)
                    .aria_label(tr!("版本库文件列表", "Repository files"))
                    .on_key_down(cx.listener(Self::list_key))
                    .when_else(
                        self.visible.is_empty(),
                        |area| {
                            area.child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(p.muted)
                                    .child(tr!(
                                        "当前筛选下没有文件。 ",
                                        "No files match the current filter."
                                    )),
                            )
                        },
                        |area| {
                            area.pr(px(12.))
                                .child(list)
                                .vertical_scrollbar(&self.scroll)
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(selected_label),
                            )
                            .children(selected.map(|index| self.file_tools(index, cx))),
                    )
                    .child(Textarea::new(&self.message))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_1()
                            .child(
                                action(
                                    "vc-update",
                                    tr!("更新", "Update"),
                                    enabled && self.status.capabilities.update,
                                )
                                .ghost()
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.run(Job::Remote(VcCommand::Update), window, cx)
                                    },
                                )),
                            )
                            .children(self.status.capabilities.push.then(|| {
                                action("vc-push", tr!("推送", "Push"), enabled)
                                    .ghost()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run(Job::Remote(VcCommand::Push), window, cx)
                                    }))
                            }))
                            .child(
                                action(
                                    "vc-commit",
                                    tr!("提交", "Commit"),
                                    enabled
                                        && self.status.capabilities.commit
                                        && !self.message.read(cx).value().trim().is_empty(),
                                )
                                .primary()
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.commit_draft(window, cx)
                                    }),
                                ),
                            ),
                    ),
            )
            .children(self.console.as_ref().map(|console| {
                let page = console.page;
                let pages = console.page_count();
                let label = match console.log.command {
                    VcCommand::Update => tr!("更新", "Update"),
                    VcCommand::Push => tr!("推送", "Push"),
                };
                let title = if console.log.success {
                    trf!("{label}完成", "{label} succeeded")
                } else {
                    trf!("{label}失败", "{label} failed")
                };
                div()
                    .bg(p.inset)
                    .border_t_1()
                    .border_color(p.line)
                    .px_3()
                    .py_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .font_semibold()
                                    .text_color(if console.log.success {
                                        p.teal
                                    } else {
                                        p.removed
                                    })
                                    .child(title),
                            )
                            .when(pages > 2, |row| {
                                row.child(
                                    action(
                                        "vc-console-toggle-pages",
                                        if page.is_some() {
                                            tr!("返回预览", "Show preview")
                                        } else {
                                            tr!("查看完整输出", "View full output")
                                        },
                                        true,
                                    )
                                    .ghost()
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.show_command_page(
                                                page.is_none().then_some(0),
                                                window,
                                                cx,
                                            )
                                        },
                                    )),
                                )
                            })
                            .child(
                                action(
                                    "vc-console-copy",
                                    tr!("复制全部", "Copy all"),
                                    !console.log.output.is_empty(),
                                )
                                .ghost()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.copy_command_output(cx)),
                                ),
                            )
                            .child(
                                action("vc-console-close", tr!("关闭", "Close"), true)
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.console = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(page.map(|page| {
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_1()
                            .text_xs()
                            .text_color(p.muted)
                            .child(trf!("第 {} / {pages} 页", "Page {} of {pages}", page + 1))
                            .child(
                                action("vc-console-back", tr!("上一页", "Previous page"), page > 0)
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(previous) = page.checked_sub(1) {
                                            this.show_command_page(Some(previous), window, cx);
                                        }
                                    })),
                            )
                            .child(
                                action(
                                    "vc-console-next",
                                    tr!("下一页", "Next page"),
                                    page + 1 < pages,
                                )
                                .ghost()
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.show_command_page(Some(page + 1), window, cx)
                                    },
                                )),
                            )
                    }))
                    .child(
                        Textarea::new(&console.preview)
                            .readonly(true)
                            .appearance(false)
                            .bordered(false)
                            .h(px(108.))
                            .w_full()
                            .font_family("Consolas")
                            .text_size(px(12.))
                            .aria_label(tr!("版本库命令输出", "Repository command output")),
                    )
            }))
    }
}

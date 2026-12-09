//! Switch the active representation of a file pair without replacing its tab.

use std::path::PathBuf;

use ccmp_config::native::{RecentComparison, RecentKind};
use ccmp_service::{BinaryComparison, DocMeta};
use gpui_kit::{App, AppContext, Context, EntityId, Window};

use super::{
    HexView, OpenMode, OpenRequest, PendingText, Side, Tab, TabView, Workbench, Workspace,
    path_name, prepare_text_pair,
};
use crate::{Busy, geometry};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PairFormat {
    Text,
    Hex,
}

impl PairFormat {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Text => tr!("切换到文本", "Switch to text"),
            Self::Hex => tr!("查看十六进制", "View hex"),
        }
    }

    pub(super) fn new_tab_label(self) -> &'static str {
        match self {
            Self::Text => tr!("在新标签按文本打开", "Open as text in new tab"),
            Self::Hex => tr!("在新标签查看十六进制", "Open as hex in new tab"),
        }
    }

    fn kind(self) -> RecentKind {
        match self {
            Self::Text => RecentKind::Text,
            Self::Hex => RecentKind::Hex,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Text(EntityId, [u64; 2]),
    Hex(EntityId),
}

enum Prepared {
    Text(PendingText<2>),
    Hex(BinaryComparison),
}

fn pair_docs(workspace: &Workspace) -> Option<[&DocMeta; 2]> {
    if workspace.merge.is_some() {
        return None;
    }
    let [Some(left), Some(right)] = Side::ALL.map(|side| workspace.pane(side).doc.as_ref()) else {
        return None;
    };
    (left.has_backing_file && right.has_backing_file).then_some([left, right])
}

fn is_composing(workspace: &Workspace, window: &mut Window, cx: &mut App) -> bool {
    Side::ALL
        .into_iter()
        .any(|side| geometry::composing(&workspace.pane(side).editor, window, cx))
}

fn wait_for_composition() -> &'static str {
    tr!(
        "请先完成输入法组合，再切换格式。",
        "Finish composing text before switching formats."
    )
}

fn text_request(
    workspace: &Workspace,
    docs: [&DocMeta; 2],
) -> Result<(OpenRequest, [PathBuf; 2]), String> {
    let disk = |meta: &DocMeta| {
        workspace.state.with_doc(meta.doc_id, |doc| {
            let (backing, _) = doc.origin.as_ref().ok_or_else(|| {
                tr!(
                    "此文档已没有磁盘文件。",
                    "This document no longer has a backing file."
                )
                .to_owned()
            })?;
            Ok((
                doc.path.clone(),
                backing.clone(),
                ccmp_service::InputAccess::from_document(doc),
            ))
        })
    };
    let [left, right] = docs;
    let (left, left_backing, left_access) = disk(left)?;
    let (right, right_backing, right_access) = disk(right)?;
    let mut request = OpenRequest::new(vec![left, right], OpenMode::Hex);
    request.access = [left_access, right_access, Default::default()];
    request.restore_encodings(&workspace.pane_encodings());
    request.labels = Side::ALL
        .into_iter()
        .map(|side| workspace.labels[side.index()].clone().unwrap_or_default())
        .collect();
    Ok((request, [left_backing, right_backing]))
}

impl Tab {
    fn format_origin(&self, cx: &App) -> Option<Origin> {
        match &self.view {
            TabView::Text(view) => Some(Origin::Text(
                view.entity_id(),
                pair_docs(view.read(cx))?.map(|meta| meta.doc_id),
            )),
            TabView::Hex(view) if view.read(cx).comparison().is_some() => {
                Some(Origin::Hex(view.entity_id()))
            }
            _ => None,
        }
    }

    pub(super) fn format_destination(&self, cx: &App) -> Option<PairFormat> {
        match self.format_origin(cx)? {
            Origin::Text(..) => Some(PairFormat::Hex),
            Origin::Hex(..) => Some(PairFormat::Text),
        }
    }
}

impl Workbench {
    pub(super) fn open_pair_format_in_new_tab(
        &mut self,
        id: usize,
        destination: PairFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) || !self.can_launch_from_menu() {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        if tab.busy(cx) || tab.format_destination(cx) != Some(destination) {
            return;
        }
        let request = match &tab.view {
            TabView::Text(text) => {
                let workspace = text.read(cx);
                text_request(
                    workspace,
                    pair_docs(workspace).expect("validated text pair"),
                )
                .map(|(request, _)| request)
            }
            TabView::Hex(hex) => Ok(hex.read(cx).text_request().expect("validated hex pair")),
            _ => unreachable!(),
        };
        match request {
            Ok(request) => self.open_from_tab(id, &super::OpenTabs(vec![request]), window, cx),
            Err(error) => self.report(error, cx),
        }
    }

    pub(super) fn switch_pair_format(
        &mut self,
        id: usize,
        destination: PairFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id)
            || self.settings.has_overlay()
            || self.confirm_close.is_some()
            || self.saving_close.is_some()
        {
            return;
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = &self.tabs[index];
        if tab.busy(cx) || tab.format_destination(cx) != Some(destination) {
            return;
        }

        let origin = tab.format_origin(cx).expect("validated file pair");
        let (request, backing) = match &tab.view {
            TabView::Hex(hex) => {
                let Some(mut request) = hex.read(cx).text_request() else {
                    return;
                };
                if let Some(text) = &tab.parked_text {
                    let workspace = text.read(cx);
                    if !workspace.force_text {
                        request.mode = OpenMode::AutoFiles;
                    }
                    request.restore_encodings(&workspace.pane_encodings());
                    if self.resume_parked_text(id, cx) {
                        self.remember_format(&request, destination, window, cx);
                        self.select(Some(id), window, cx);
                    }
                    return;
                }
                let [left, right] = request.paths.as_slice() else {
                    return;
                };
                let backing = [left.clone(), right.clone()];
                (request, backing)
            }
            TabView::Text(view) => {
                let view = view.clone();
                let workspace = view.read(cx);
                let result = text_request(
                    workspace,
                    pair_docs(workspace).expect("validated text pair"),
                );
                let prepared = match result {
                    Ok(request) => request,
                    Err(error) => {
                        self.report(error, cx);
                        return;
                    }
                };
                let composing = view.update(cx, |view, cx| {
                    if is_composing(view, window, cx) {
                        return true;
                    }
                    view.busy = Some(Busy::ChangingFormat);
                    cx.notify();
                    false
                });
                if composing {
                    self.report(wait_for_composition(), cx);
                    return;
                }
                prepared
            }
            _ => return,
        };
        self.tabs[index].switching = true;
        self.error = None;
        let state = self.state.clone();
        let work = cx.background_spawn(async move {
            let result = match destination {
                PairFormat::Text => {
                    prepare_text_pair(state, backing.each_ref(), &request).map(Prepared::Text)
                }
                PairFormat::Hex => BinaryComparison::open(backing).map(Prepared::Hex),
            };
            (request, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let ready = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_format_switch(id, origin, destination, ready, window, cx)
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_format_switch(
        &mut self,
        id: usize,
        origin: Origin,
        destination: PairFormat,
        (request, result): (OpenRequest, Result<Prepared, String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.id == id && tab.switching)
        else {
            return;
        };
        self.tabs[index].switching = false;
        let current = self.tabs[index].format_origin(cx);
        if let (Origin::Text(expected, _), TabView::Text(view)) = (origin, &self.tabs[index].view) {
            if view.entity_id() == expected {
                view.update(cx, |view, cx| {
                    if matches!(view.busy, Some(Busy::ChangingFormat)) {
                        view.busy = None;
                    }
                    cx.notify();
                });
            }
        }
        if current != Some(origin) {
            self.report(
                tr!(
                    "比较对象已改变，请重新切换格式。",
                    "The comparison inputs changed. Switch formats again."
                ),
                cx,
            );
            return;
        }
        let prepared = match result {
            Ok(value) => value,
            Err(error) => {
                self.report(error, cx);
                return;
            }
        };
        let visible = self.active == Some(id);
        match prepared {
            Prepared::Hex(data) => {
                let TabView::Text(text) = &self.tabs[index].view else {
                    unreachable!()
                };
                let text = text.clone();
                if text.update(cx, |view, cx| is_composing(view, window, cx)) {
                    cx.background_spawn(async move {
                        drop(data);
                    })
                    .detach();
                    self.report(wait_for_composition(), cx);
                    return;
                }
                let hex = cx.new(|cx| HexView::new(data, request.clone(), window, cx));
                if visible && !self.settings.has_overlay() {
                    self.focus.focus(window, cx);
                }
                text.update(cx, |text, cx| {
                    text.suspend_window_search(cx);
                    text.set_visible(false, cx);
                    text.clear_inline(cx);
                    text.clear_search_marks(cx);
                });
                let tab = &mut self.tabs[index];
                tab.title = request
                    .paths
                    .iter()
                    .map(|path| path_name(path))
                    .collect::<Vec<_>>()
                    .join(" ↔ ");
                tab.parked_text = Some(text);
                tab.view = TabView::Hex(hex);
            }
            Prepared::Text(pending) => {
                let (text, subscriptions) =
                    self.build_text_pair(id, &request, pending, visible, window, cx);
                let tab = &mut self.tabs[index];
                let old = std::mem::replace(&mut tab.view, TabView::Text(text));
                if let TabView::Hex(hex) = old {
                    hex.update(cx, |hex, cx| hex.release(cx));
                }
                tab._watches = subscriptions;
            }
        }
        self.remember_format(&request, destination, window, cx);
        if visible {
            self.select(Some(id), window, cx);
        }
        cx.notify();
    }

    pub(super) fn resume_parked_text(&mut self, id: usize, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.id == id && !tab.switching)
        else {
            return false;
        };
        let Some(text) = tab.parked_text.take() else {
            return false;
        };
        text.update(cx, |view, cx| view.set_visible(self.active == Some(id), cx));
        let old = std::mem::replace(&mut tab.view, TabView::Text(text));
        if let TabView::Hex(hex) = old {
            hex.update(cx, |hex, cx| hex.release(cx));
        }
        cx.notify();
        true
    }

    fn remember_format(
        &mut self,
        request: &OpenRequest,
        format: PairFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.requires_protection() {
            self.remember_recent(
                RecentComparison {
                    kind: format.kind(),
                    auto_detect: format == PairFormat::Text && request.mode != OpenMode::Text,
                    encodings: request.recent_encodings(format.kind()),
                    paths: request.paths.clone(),
                    labels: request.labels.clone(),
                },
                window,
                cx,
            );
        }
    }
}

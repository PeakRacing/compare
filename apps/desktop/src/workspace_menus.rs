use gpui_kit::{
    assets::IconName,
    component::menu::{DropdownMenu, PopupMenuItem},
    *,
};

use crate::{
    PairStamp, Replace, Side, Workspace, file_commands::FileBinding, ui::toolbar_icon,
    workbench::ViewHex,
};

#[derive(Clone, Copy)]
enum MoreAction {
    SaveAll,
    Find,
    Goto,
    Reload,
    Open,
    Reveal,
    CopyPath,
    Trash,
    Swap,
    Hex,
    CopyFile(Side),
}

impl MoreAction {
    fn label(self) -> &'static str {
        match self {
            Self::SaveAll => tr!("全部保存", "Save all"),
            Self::Find => tr!("在当前栏查找", "Find in current pane"),
            Self::Goto => tr!("转到行…", "Go to line…"),
            Self::Reload => tr!("从磁盘重新载入", "Reload from disk"),
            Self::Open => tr!("打开原文件", "Open original"),
            Self::Reveal => tr!("打开所在位置", "Show in folder"),
            Self::CopyPath => tr!("复制文件路径", "Copy file path"),
            Self::Trash => tr!("移入回收站…", "Move to Recycle Bin…"),
            Self::Swap => tr!("交换左右栏", "Swap sides"),
            Self::Hex => tr!("查看十六进制", "View hex"),
            Self::CopyFile(Side::Left) => {
                tr!("将左栏整份复制到右栏", "Copy entire left file to right")
            }
            Self::CopyFile(Side::Right) => {
                tr!("将右栏整份复制到左栏", "Copy entire right file to left")
            }
            Self::CopyFile(Side::Result) => unreachable!(),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::SaveAll => IconName::Save,
            Self::Find => IconName::Search,
            Self::Goto | Self::Hex => IconName::Hash,
            Self::Reload => IconName::RefreshCw,
            Self::Open => IconName::FileText,
            Self::Reveal => IconName::FolderOpen,
            Self::CopyPath => IconName::Copy,
            Self::Trash => IconName::Trash,
            Self::Swap => IconName::ArrowLeftRight,
            Self::CopyFile(Side::Left) => IconName::ArrowRight,
            Self::CopyFile(Side::Right) => IconName::ArrowLeft,
            Self::CopyFile(Side::Result) => unreachable!(),
        }
    }

    fn enabled(self, view: &Workspace, side: Side, cx: &App) -> bool {
        let pane = view.pane(side);
        let Some(doc) = pane.doc.as_ref() else {
            return false;
        };
        if !view.visible || view.busy.is_some() {
            return false;
        }
        match self {
            Self::SaveAll => view.has_unsaved(cx),
            Self::Find | Self::Goto | Self::CopyPath => true,
            Self::Reload => view.can_reload(side),
            Self::Open | Self::Reveal => doc.has_backing_file,
            Self::Trash => doc.has_backing_file && !pane.readonly(),
            Self::Swap => view.revision().is_some(),
            Self::Hex => {
                view.merge.is_none()
                    && Side::ALL.into_iter().all(|side| {
                        view.pane(side)
                            .doc
                            .as_ref()
                            .is_some_and(|doc| doc.has_backing_file)
                    })
            }
            Self::CopyFile(from) => {
                view.revision().is_some() && !view.pane(from.other()).readonly()
            }
        }
    }
}

// Pin the selected pane and comparison at the moment the menu opens. Focus
// and documents can change while the popup is waiting for a click.
#[derive(Clone)]
struct FileTarget {
    side: Side,
    doc: FileBinding,
    pair: Option<PairStamp>,
}

impl FileTarget {
    fn current(view: &Workspace, side: Side) -> Option<Self> {
        Some(Self {
            side,
            doc: view.pane(side).doc.as_ref()?.into(),
            pair: view.revision(),
        })
    }

    fn still_current(&self, view: &Workspace, live: Side, action: MoreAction) -> bool {
        view.pane(self.side).doc.as_ref().is_some_and(|current| {
            self.side == live
                && self.doc.matches(current)
                && (!matches!(
                    action,
                    MoreAction::Swap | MoreAction::Hex | MoreAction::CopyFile(_)
                ) || self.pair == view.revision())
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ChangeTarget {
    revision: PairStamp,
    side: Side,
    index: Option<usize>,
    before_cursor: usize,
}

impl ChangeTarget {
    fn current(view: &Workspace, cx: &App) -> Option<Self> {
        let (revision, diff) = view.diff.as_ref()?;
        if !view.visible
            || view.busy.is_some()
            || diff.chunks.is_empty()
            || view.revision() != Some(*revision)
        {
            return None;
        }
        let index = view.change_for_action(cx);
        Some(Self {
            revision: *revision,
            side: view.active,
            index,
            before_cursor: index.unwrap_or_else(|| {
                let (row, _) = view.cursor_line(cx);
                view.partition_changes(row, false)
            }),
        })
    }

    fn nearby(self, view: &Workspace, offset: isize) -> Option<usize> {
        let index = match (self.index, offset) {
            (Some(index), _) => index.checked_add_signed(offset)?,
            (None, -1) => self.before_cursor.checked_sub(1)?,
            (None, 1) => self.before_cursor,
            (None, _) => return None,
        };
        (index < view.change_count()).then_some(index)
    }
}

impl Workspace {
    pub(super) fn more_menu(
        &self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let owner = cx.entity().downgrade();
        toolbar_icon(
            "text-more",
            tr!("更多操作", "More actions"),
            IconName::Ellipsis,
            enabled,
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, window, cx| {
            let Some(view) = owner.upgrade() else {
                return menu;
            };
            let view = view.read(cx);
            let side = view.command_side(window, cx);
            let Some(target) = FileTarget::current(view, side) else {
                return menu;
            };
            let item = |action: MoreAction| {
                let owner = owner.clone();
                let target = target.clone();
                PopupMenuItem::new(action.label())
                    .icon(action.icon())
                    .disabled(!action.enabled(view, side, cx))
                    .on_click(move |_, window, cx| {
                        let owner = owner.clone();
                        let target = target.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                view.run_more_action(target, action, window, cx)
                            });
                        });
                    })
            };
            menu = menu
                .min_w(px(216.))
                .item(item(MoreAction::SaveAll))
                .item(item(MoreAction::Find))
                .item(item(MoreAction::Goto))
                .separator();
            for action in [
                MoreAction::Reload,
                MoreAction::Open,
                MoreAction::Reveal,
                MoreAction::CopyPath,
                MoreAction::Trash,
            ] {
                menu = menu.item(item(action));
            }
            if view.merge.is_none() {
                menu = menu.separator();
                for action in [
                    MoreAction::Swap,
                    MoreAction::Hex,
                    MoreAction::CopyFile(Side::Left),
                    MoreAction::CopyFile(Side::Right),
                ] {
                    menu = menu.item(item(action));
                }
            }
            menu
        })
    }

    fn run_more_action(
        &mut self,
        target: FileTarget,
        action: MoreAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !target.still_current(self, self.command_side(window, cx), action)
            || !action.enabled(self, target.side, cx)
        {
            return;
        }
        let side = target.side;
        match action {
            MoreAction::SaveAll => {
                self.save_all(window, cx);
            }
            MoreAction::Find => self.find(false, window, cx),
            MoreAction::Goto => self.open_goto(window, cx),
            MoreAction::Reload => self.request_replace(Replace::Reload(side, None), window, cx),
            MoreAction::Open | MoreAction::Reveal => {
                self.external_file(side, matches!(action, MoreAction::Reveal), window, cx)
            }
            MoreAction::CopyPath => self.copy_file_path(side, cx),
            MoreAction::Trash => self.request_pane_trash(side, window, cx),
            MoreAction::Swap => self.swap_panes(window, cx),
            MoreAction::Hex => cx.emit(ViewHex),
            MoreAction::CopyFile(from) => self.copy_file(from, window, cx),
        }
    }

    pub(super) fn change_actions_menu(
        &self,
        changes: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let owner = cx.entity().downgrade();
        let menu = toolbar_icon(
            "text-change-actions",
            tr!("差异段操作", "Change actions"),
            IconName::List,
            changes && self.busy.is_none(),
        )
        .dropdown_menu(move |mut menu, _, cx| {
            let Some(view) = owner.upgrade() else {
                return menu;
            };
            let view = view.read(cx);
            let Some(target) = ChangeTarget::current(view, cx) else {
                return menu;
            };
            menu = menu.min_w(px(216.));
            for (offset, right, left, delete) in [
                (
                    -1,
                    tr!("将上一段复制到右栏", "Copy previous change to right"),
                    tr!("将上一段复制到左栏", "Copy previous change to left"),
                    tr!("删除上一段", "Delete previous change"),
                ),
                (
                    0,
                    tr!("将当前段复制到右栏", "Copy current change to right"),
                    tr!("将当前段复制到左栏", "Copy current change to left"),
                    tr!("删除当前段", "Delete current change"),
                ),
                (
                    1,
                    tr!("将下一段复制到右栏", "Copy next change to right"),
                    tr!("将下一段复制到左栏", "Copy next change to left"),
                    tr!("删除下一段", "Delete next change"),
                ),
            ] {
                if offset != -1 {
                    menu = menu.separator();
                }
                let index = target.nearby(view, offset);
                for (from, label, icon) in [
                    (Some(Side::Left), right, IconName::ArrowRight),
                    (Some(Side::Right), left, IconName::ArrowLeft),
                    (None, delete, IconName::Trash),
                ] {
                    let enabled = index.is_some_and(|index| {
                        from.map_or_else(
                            || view.can_delete_change(target.revision, index, target.side),
                            |from| !view.pane(from.other()).readonly(),
                        )
                    });
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .icon(icon)
                            .disabled(!enabled)
                            .on_click(move |_, window, cx| {
                                let owner = owner.clone();
                                window.defer(cx, move |window, cx| {
                                    let _ = owner.update(cx, |view, cx| {
                                        view.run_nearby_action(target, offset, from, window, cx)
                                    });
                                });
                            }),
                    );
                }
            }
            menu
        });
        #[cfg(test)]
        let menu = crate::ui::measure_control(menu, self.test_layout.change_actions.clone());
        menu
    }

    fn run_nearby_action(
        &mut self,
        target: ChangeTarget,
        offset: isize,
        from: Option<Side>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ChangeTarget::current(self, cx) != Some(target) {
            return;
        }
        let Some(index) = target.nearby(self, offset) else {
            return;
        };
        match from {
            Some(from) if !self.pane(from.other()).readonly() => {
                self.copy(target.revision, index, from, window, cx)
            }
            None => self.delete_change(target.revision, index, target.side, window, cx),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui_kit::{Focusable, Modifiers, TestAppContext};

    use super::ChangeTarget;
    use crate::{Side, workspace_tests::Harness};

    #[gpui_test_core::test]
    fn adjacent_actions_follow_the_caret_without_a_selected_change(cx: &mut TestAppContext) {
        let left = "头\n旧一\n同甲\n同乙\n旧二🧪\n锚甲\n锚乙\n旧三\n结尾";
        let right = "头\n新一\n同甲\n同乙\n新二\n锚甲\n锚乙\n新三\n结尾";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        let focus_gap = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                view.activate_pane(Side::Left, cx);
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    let caret = left.find("锚甲").unwrap();
                    editor.set_selected_range(0..caret, cx);
                });
                let target = ChangeTarget::current(view, cx).unwrap();
                assert_eq!(target.nearby(view, -1), Some(1));
                assert_eq!(target.nearby(view, 0), None);
                assert_eq!(target.nearby(view, 1), Some(2));
                target
            })
        };
        let captured = focus_gap(cx);
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
            view.run_nearby_action(captured, -1, None, window, cx);
        });
        h.assert_text(cx, Side::Left, left);

        let captured = focus_gap(cx);
        h.update(cx, |view, window, cx| {
            view.toggle_lock(Side::Right, window, cx);
            view.run_nearby_action(captured, 1, Some(Side::Left), window, cx);
            view.toggle_lock(Side::Right, window, cx);
            view.run_nearby_action(captured, -1, None, window, cx);
        });
        h.assert_text(cx, Side::Left, &left.replacen("旧二🧪\n", "", 1));
        h.assert_text(cx, Side::Right, right);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, left);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }

    #[gpui_test_core::test]
    fn toolbar_popups_leave_editor_in_place_and_apply_only_the_selected_change(
        cx: &mut TestAppContext,
    ) {
        let left = "前言\n旧一\n锚甲\n锚乙\n旧二\n锚丙\n锚丁\n旧三\n结尾\n";
        let right = "前言\n新一\n锚甲\n锚乙\n新二\n锚丙\n锚丁\n新三\n结尾\n";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.resize(cx, 540., 600.);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.change_count(), 3);
            view.jump_to_change(1, window, cx);
        });
        h.frame(cx);
        let editor_bounds = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.read(cx).input_bounds()
            })
        };
        let click = |cx: &mut TestAppContext, changes: bool| {
            let hit = h.update(cx, |view, _, _| {
                if changes {
                    view.test_layout.change_actions.get()
                } else {
                    view.test_layout.toolbar_end.get()
                }
            });
            assert!(hit.size.width > gpui_kit::px(0.));
            h.visual(cx)
                .simulate_click(hit.center(), Modifiers::default());
            h.frame(cx);
        };
        let before = editor_bounds(cx);
        assert!(before.size.height > gpui_kit::px(300.));
        click(cx, false);
        assert_eq!(editor_bounds(cx), before);
        h.press(cx, "down down down down down down enter"); // Copy file path.
        h.update(cx, |view, window, cx| {
            let pane = view.pane(Side::Left);
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some(pane.doc.as_ref().unwrap().path.clone())
            );
            assert!(pane.editor.read(cx).focus_handle(cx).is_focused(window));
            // Remove the action feedback before comparing menu geometry.
            view.notice = None;
            cx.notify();
        });
        h.frame(cx);
        click(cx, true);
        assert_eq!(editor_bounds(cx), before);
        // A popup opened for the second change cannot later act on the third.
        h.update(cx, |view, _, cx| {
            let row = view.change_lines(2, Side::Left).start as usize;
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                use gpui_kit::component::input::RopeExt;
                let offset = editor.text().line_start_offset(row);
                editor.set_selected_range(offset..offset, cx);
            });
        });
        h.press(cx, "down enter");
        h.assert_text(cx, Side::Right, right);

        h.update(cx, |view, window, cx| view.jump_to_change(0, window, cx));
        h.frame(cx);
        click(cx, true);
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
            });
        });
        h.press(cx, "down down down enter"); // The old Delete current item.
        h.assert_text(cx, Side::Left, left);

        h.update(cx, |view, window, cx| view.jump_to_change(1, window, cx));
        h.frame(cx);
        click(cx, true);
        h.press(cx, "down enter"); // Copy previous change to the right.
        h.assert_text(cx, Side::Left, left);
        h.assert_text(cx, Side::Right, &right.replacen("新一", "旧一", 1));
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Right, right);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }
}

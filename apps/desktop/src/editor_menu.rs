//! Text commands keep the editor as the action owner. A menu captures the
//! pane and document version it was opened on, including its selection.

use std::{ops::Range, rc::Rc};

use ccmp_service::DocumentVersion;
use gpui_kit::{
    base::{
        POPUP_PRIORITY,
        input::{Copy, Cut, Paste, SelectAll},
    },
    component::{
        input::{EditorState, Rope},
        menu::{PopupMenu, PopupMenuItem},
    },
    *,
};

use crate::{Side, Workspace, delta, geometry};

pub(super) struct OpenMenu {
    popup: Entity<PopupMenu>,
    editor: WeakEntity<EditorState>,
    position: Point<Pixels>,
    _dismiss: Subscription,
    _blur: Subscription,
}

struct Target {
    side: Side,
    editor: EntityId,
    doc: DocumentVersion,
    text: Rope,
    selection: Range<usize>,
    reversed: bool,
}

#[derive(Clone, Copy)]
enum Command {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl Command {
    fn label(self) -> &'static str {
        match self {
            Self::Cut => tr!("剪切", "Cut"),
            Self::Copy => tr!("复制", "Copy"),
            Self::Paste => tr!("粘贴", "Paste"),
            Self::SelectAll => tr!("全选", "Select all"),
        }
    }

    fn action(self) -> Box<dyn Action> {
        match self {
            Self::Cut => Box::new(Cut),
            Self::Copy => Box::new(Copy),
            Self::Paste => Box::new(Paste),
            Self::SelectAll => Box::new(SelectAll),
        }
    }

    fn enabled(self, workspace: &Workspace, side: Side, state: &EditorState) -> bool {
        let editable = workspace.busy.is_none()
            && !workspace.pane(side).readonly()
            && state.presentation().is_editable();
        let copyable = state.is_copyable()
            || (!state.context_menu_capabilities().is_masked()
                && !workspace.pane(side).cursors.may_have_more);
        match self {
            Self::Cut => editable && copyable,
            Self::Copy => copyable,
            Self::Paste => editable,
            Self::SelectAll => state.text().len() != 0,
        }
    }
}

impl Target {
    fn editor_for(
        &self,
        workspace: &Workspace,
        command: Command,
        window: &Window,
        cx: &App,
    ) -> Option<(Entity<EditorState>, FocusHandle)> {
        if !workspace.visible || workspace.active != self.side {
            return None;
        }
        let pane = workspace.pane(self.side);
        let state = pane.editor.read(cx);
        let focus = state.focus_handle(cx);
        (pane.editor.entity_id() == self.editor
            && pane.doc.as_ref().map(DocumentVersion::from) == Some(self.doc)
            && delta::same_snapshot(&self.text, state.text())
            && state.selected_range() == self.selection
            && state.is_selection_reversed() == self.reversed
            && focus.is_focused(window)
            && command.enabled(workspace, self.side, state))
        .then(|| (pane.editor.clone(), focus))
    }
}

impl Workspace {
    pub(super) fn open_editor_menu_at_caret(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        let state = self.pane(side).editor.read(cx);
        let position = self
            .projected_menu_anchor(side, state, window, cx)
            .unwrap_or_else(|| {
                let bounds = state.input_bounds();
                let caret = state.cursor();
                state
                    .range_to_bounds(&(caret..caret))
                    .map(|rect| rect.bottom_left())
                    .filter(|position| bounds.contains(position))
                    .unwrap_or_else(|| bounds.center())
            });
        self.show_editor_menu(side, position, window, cx)
    }

    pub(super) fn show_editor_menu(
        &mut self,
        side: Side,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = self.pane(side);
        let Some(doc) = pane.doc.as_ref().map(DocumentVersion::from) else {
            return false;
        };
        let editor = pane.editor.clone();
        if !self.visible || !pane.text_is_committed(cx) || geometry::composing(&editor, window, cx)
        {
            return false;
        }
        self.active = side;
        let state = editor.read(cx);
        let focus = state.focus_handle(cx);
        let target = Rc::new(Target {
            side,
            editor: editor.entity_id(),
            doc,
            text: state.text().clone(),
            selection: state.selected_range(),
            reversed: state.is_selection_reversed(),
        });
        let owner = cx.weak_entity();
        let items = [
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::SelectAll,
        ]
        .map(|cmd| {
            let owner = owner.clone();
            let target = target.clone();
            PopupMenuItem::new(cmd.label())
                .disabled(!cmd.enabled(self, side, state))
                .action(cmd.action())
                .on_click(move |_, window, cx| {
                    let (owner, target) = (owner.clone(), target.clone());
                    // The popup dismisses and restores focus before the command runs.
                    window.defer(cx, move |window, cx| {
                        let Some((editor, focus)) = owner
                            .upgrade()
                            .and_then(|owner| target.editor_for(owner.read(cx), cmd, window, cx))
                        else {
                            return;
                        };
                        if !geometry::composing(&editor, window, cx) {
                            focus.dispatch_action(&*cmd.action(), window, cx);
                        }
                    });
                })
        });
        let [cut, copy, paste, select_all] = items;
        let popup = PopupMenu::build(window, cx, |menu, _, _| {
            menu.action_context(focus)
                .item(cut)
                .item(copy)
                .item(paste)
                .separator()
                .item(select_all)
        });
        let popup_focus = popup.focus_handle(cx);
        let id = popup.entity_id();
        let dismiss = cx.subscribe_in(
            &popup,
            window,
            move |view, _, _: &DismissEvent, window, cx| {
                view.dismiss_editor_menu(id, window, cx);
            },
        );
        let blur = cx.on_focus_out(&popup_focus, window, move |view, _, window, cx| {
            view.dismiss_editor_menu(id, window, cx);
        });
        editor.update(cx, |state, cx| {
            state.set_selection_focus(Some(popup_focus.clone()), cx)
        });
        popup_focus.focus(window, cx);
        self.editor_menu = Some(OpenMenu {
            popup,
            editor: editor.downgrade(),
            position,
            _dismiss: dismiss,
            _blur: blur,
        });
        cx.notify();
        true
    }

    fn dismiss_editor_menu(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .editor_menu
            .as_ref()
            .is_some_and(|open| open.popup.entity_id() == id)
            && let Some(open) = self.editor_menu.take()
        {
            // A menu can outlive the editable surface it was opened on.
            // Only redirect a restored focus, never a click in another pane.
            if let Some(original) = open.editor.upgrade()
                && original.read(cx).focus_handle(cx).is_focused(window)
                && let Some(pane) = self.panes.iter().find(|pane| {
                    pane.parked
                        .as_ref()
                        .is_some_and(|old| old.editor == original)
                })
            {
                pane.editor.read(cx).focus_handle(cx).focus(window, cx);
            }
            let _ = open
                .editor
                .update(cx, |editor, cx| editor.set_selection_focus(None, cx));
            cx.notify();
        }
    }

    pub(super) fn discard_unfocused_editor_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The focus can leave before the popup has painted once, so GPUI may
        // not have a rendered focus path to send to its focus-out listener.
        if let Some(id) = self
            .editor_menu
            .as_ref()
            .filter(|open| !open.popup.focus_handle(cx).is_focused(window))
            .map(|open| open.popup.entity_id())
        {
            self.dismiss_editor_menu(id, window, cx);
        }
    }

    pub(super) fn render_editor_menu(&self) -> Option<impl IntoElement> {
        let menu = self.editor_menu.as_ref()?;
        Some(
            div().absolute().inset_0().child(
                deferred(
                    anchored()
                        .position(menu.position)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu.popup.clone()),
                )
                .with_priority(POPUP_PRIORITY),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{ClipboardItem, TestAppContext};

    use crate::{Side, workspace_tests::Harness};

    #[gpui_test_core::test]
    fn keyboard_menu_lock_after_edit_keeps_focus_and_undo(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"left", b"right");
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(0..0, cx);
            });
        });
        h.press(cx, "x");
        h.press(cx, "shift-f10");
        h.update(cx, |view, window, cx| {
            view.toggle_lock(Side::Left, window, cx)
        });
        h.press(cx, "escape");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.focused_editor(window, cx), Some(Side::Left));
            view.toggle_lock(Side::Left, window, cx);
        });
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, "left");
    }

    #[gpui_test_core::test]
    fn keyboard_menu_restores_focus_and_rechecks_selection_and_writability(
        cx: &mut TestAppContext,
    ) {
        let left = "甲🧪 local\n";
        let right = "right\n";
        let selection = 0.."甲🧪".len();
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range_with_direction(selection.clone(), true, cx);
                editor.focus(window, cx);
            });
        });
        h.press(cx, "shift-f10");
        h.update(cx, |view, _, _| assert!(view.editor_menu.is_some()));
        h.press(cx, "down down enter");
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("甲🧪")
        );
        h.update(cx, |view, window, cx| {
            assert!(view.editor_menu.is_none());
            assert_eq!(view.focused_editor(window, cx), Some(Side::Left));
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), selection);
            assert!(editor.is_selection_reversed());
        });

        // Cut was enabled when opened. Moving the selection before invoking it must not edit.
        h.press(cx, "shift-f10");
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(selection.end + 1..left.len() - 1, cx);
            });
        });
        cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into()));
        h.press(cx, "down enter");
        h.assert_text(cx, Side::Left, left);
        h.assert_text(cx, Side::Right, right);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("sentinel")
        );

        // The menu's enabled item cannot bypass a lock set after it opened.
        h.press(cx, "shift-f10");
        h.update(cx, |view, window, cx| {
            view.toggle_lock(Side::Left, window, cx)
        });
        h.press(cx, "down enter");
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("sentinel")
        );
        h.press(cx, "shift-f10");
        h.press(cx, "down enter"); // Disabled Cut and Paste still leave Copy available.
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("local")
        );
        h.press(cx, "shift-f10");
        h.press(cx, "escape");
        h.update(cx, |view, window, cx| {
            assert!(view.editor_menu.is_none());
            assert_eq!(view.focused_editor(window, cx), Some(Side::Left));
        });
        h.press(cx, "shift-f10");
        h.update(cx, |view, window, cx| {
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            assert!(view.editor_menu.is_none());
            assert_eq!(view.focused_editor(window, cx), Some(Side::Right));
        });
        h.assert_text(cx, Side::Left, left);
        h.assert_text(cx, Side::Right, right);
    }
}

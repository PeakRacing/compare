use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gpui_kit::{App, Entity, Global, WeakEntity, Window, component::input::EditorState};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::{WM_IME_ENDCOMPOSITION, WM_NCDESTROY},
};

use super::{Composition, CompositionState, ProjectedInput};

type SubclassProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;
// GPUI clears the token on commit or reload. A queued end can only cancel
// the original editor's still-active composition.
pub(super) type EndToken = Rc<Cell<bool>>;

#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(hwnd: HWND, proc: SubclassProc, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(hwnd: HWND, proc: SubclassProc, id: usize) -> i32;
    fn DefSubclassProc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
}

struct PendingComposition {
    editor: WeakEntity<EditorState>,
    composition: Weak<RefCell<Composition>>,
    token: EndToken,
}

impl PendingComposition {
    fn cancel(self, window: &mut Window, cx: &mut App) {
        let (Some(editor), Some(state)) = (self.editor.upgrade(), self.composition.upgrade())
        else {
            return;
        };
        let matches = state
            .borrow()
            .end
            .as_ref()
            .is_some_and(|end| Rc::ptr_eq(end, &self.token));
        if matches {
            ProjectedInput::stock(editor, cx)
                .with_composition_state(CompositionState(state))
                .cancel_ended_composition(window, cx);
        }
    }
}

#[derive(Default)]
struct Registration {
    attached: Cell<bool>,
    armed: RefCell<Option<PendingComposition>>,
}

struct WindowIme {
    hwnd: HWND,
    registration: Rc<Registration>,
}

impl Global for WindowIme {}

struct Subclass {
    registration: Rc<Registration>,
    ended: async_channel::Sender<PendingComposition>,
}

pub(super) fn watch(
    editor: &Entity<EditorState>,
    composition: &CompositionState,
    window: &mut Window,
    cx: &mut App,
) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get() as HWND;
    if !cx
        .try_global::<WindowIme>()
        .is_some_and(|ime| ime.hwnd == hwnd && ime.registration.attached.get())
    {
        let Some(ime) = install(hwnd, window, cx) else {
            return;
        };
        cx.set_global(ime);
    }
    let token = composition
        .0
        .borrow_mut()
        .end
        .get_or_insert_with(EndToken::default)
        .clone();
    let ime = cx.global::<WindowIme>();
    *ime.registration.armed.borrow_mut() = Some(PendingComposition {
        editor: editor.downgrade(),
        composition: Rc::downgrade(&composition.0),
        token,
    });
}

fn install(hwnd: HWND, window: &Window, cx: &App) -> Option<WindowIme> {
    let registration = Rc::new(Registration::default());
    let (ended, receiver) = async_channel::unbounded();
    let subclass = Box::into_raw(Box::new(Subclass {
        registration: registration.clone(),
        ended,
    }));
    // This is the owning GPUI window thread. A successful registration
    // transfers the Box to the subclass, which releases it on destruction.
    if unsafe { SetWindowSubclass(hwnd, window_proc, 0, subclass as usize) } == 0 {
        drop(unsafe { Box::from_raw(subclass) });
        return None;
    }
    registration.attached.set(true);
    window
        .spawn(cx, async move |cx| {
            while let Ok(ended) = receiver.recv().await {
                if cx.update(|window, cx| ended.cancel(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    Some(WindowIme { hwnd, registration })
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // Callbacks run on the owning thread. Forward every message to GPUI,
    // and defer editor changes until the GPUI context is available.
    let subclass = data as *mut Subclass;
    if message == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(hwnd, window_proc, id) };
        let subclass = unsafe { Box::from_raw(subclass) };
        subclass.registration.attached.set(false);
        subclass.registration.armed.borrow_mut().take();
    } else if message == WM_IME_ENDCOMPOSITION {
        let subclass = unsafe { &*subclass };
        let armed = subclass.registration.armed.borrow_mut().take();
        if let Some(armed) = armed {
            armed.token.set(true);
            let _ = subclass.ended.try_send(armed);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

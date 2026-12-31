//! Window procedures for the registered classes and the notification
//! routing they share. Every procedure runs inside [`guarded`], so a panic
//! (in the backend or in an app's event handler, which runs inside
//! `UiCore::handle_event`) never unwinds into Windows: it is recorded, the
//! loop stops, and `run` returns an error.

use std::any::Any;
use std::cell::RefCell;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::Event;

use super::appearance::on_setting_change;
use super::dialogs::{dialog_message, show_pending};
use super::dispatch::{dispatch_event, WINDOW_EX_STYLE_TOP_LEVEL};
use super::state::Shared;
use super::surface_acc;
use super::util::{hiword_l, hiword_w, key, loword_l, loword_w, signed_x, signed_y};
use super::widget_procs::{
    control_message, erase_with_background, on_top_level_wheel, refresh_window_widgets,
};
use crate::logic::to_px;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::UI::Controls::{BST_CHECKED, NMHDR, UDN_DELTAPOS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetCapture, GetFocus, IsWindowEnabled, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetWindowLongPtrW, GetWindowLongW, IsChild, IsWindow,
    PostMessageW, RegisterWindowMessageW, SendMessageW, SetWindowLongPtrW, SetWindowPos,
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_TYPEMASK, CBN_SELCHANGE,
    CREATESTRUCTW, GA_PARENT, GA_ROOT, GWLP_USERDATA, GWL_STYLE, HTCLIENT, HTTRANSPARENT,
    MINMAXINFO, MSGF_MENU, SC_CLOSE, SC_KEYMENU, SC_MAXIMIZE, SC_MINIMIZE, SC_SIZE, SIZE_MINIMIZED,
    SWP_NOACTIVATE, SWP_NOZORDER, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLORMSGBOX, WM_CTLCOLORSTATIC, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ENABLE, WM_ENTERIDLE, WM_ENTERMENULOOP, WM_ENTERSIZEMOVE, WM_ERASEBKGND,
    WM_EXITMENULOOP, WM_GETMINMAXINFO, WM_GETOBJECT, WM_HSCROLL, WM_KEYFIRST, WM_KEYLAST,
    WM_KILLFOCUS, WM_MENUSELECT, WM_MOUSEFIRST, WM_MOUSEHWHEEL, WM_MOUSELAST, WM_MOUSEWHEEL,
    WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_NOTIFY, WM_NULL, WM_PAINT, WM_PRINTCLIENT,
    WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_TIMER, WM_VSCROLL,
    WS_CHILD, WS_VISIBLE,
};

// ---------------------------------------------------------------------------
// Panic containment
// ---------------------------------------------------------------------------

thread_local! {
    /// A panic caught where no session could be identified (a window's
    /// creation/destruction bookkeeping, which runs no app code). The next
    /// session to look for its own panic takes it.
    static ORPHAN_PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Take the panic caught in `shared`'s procedures since the last call, or
/// one the core contained (its default policy turns an app panic into a
/// `Quit` batch and keeps the message), or, failing both, one no session
/// owns, if any.
pub(super) fn take_panic(shared: &Shared) -> Option<String> {
    shared
        .panic
        .borrow_mut()
        .take()
        .or_else(|| shared.core.take_panic())
        .or_else(|| ORPHAN_PANIC.with(|p| p.borrow_mut().take()))
}

/// Whether a panic caught in `shared`'s procedures is waiting for its loop.
/// That session's procedures then skip everything but the default handling
/// (and the `Rc` bookkeeping in `handle_lifecycle`), since its core and
/// backend state may be half-way through an update; other sessions on the
/// thread carry on.
pub(super) fn panicked(shared: &Shared) -> bool {
    shared.panic.borrow().is_some()
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".into())
}

/// Run a window or subclass procedure body. A panic is caught at this
/// boundary (unwinding into a Windows frame would abort the process),
/// recorded in `owner`'s panic slot, and `owner`'s loop is asked to stop
/// ([`wake_loop`]); the message itself gets `0`.
pub(super) fn guarded(owner: Option<&Shared>, body: impl FnOnce() -> LRESULT) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(payload) => {
            let text = panic_text(payload.as_ref());
            match owner {
                Some(shared) => {
                    shared.panic.borrow_mut().get_or_insert(text);
                    wake_loop(shared);
                }
                None => ORPHAN_PANIC.with(|p| {
                    p.borrow_mut().get_or_insert(text);
                }),
            }
            LRESULT(0)
        }
    }
}

// ---------------------------------------------------------------------------
// Stopping a session
// ---------------------------------------------------------------------------

/// The private message that wakes a session's loop after a stop request.
/// Registered (`RegisterWindowMessageW`), so it cannot collide with a
/// host's own messages; `WM_NULL` if registration fails.
pub(super) fn wake_message() -> u32 {
    static WAKE: OnceLock<u32> = OnceLock::new();
    *WAKE.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.SessionWake")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// Wake `shared`'s message loop so it notices a stop request, or events that
/// wait in `Shared::pending` with no message left to deliver them after (a
/// modal loop of Windows' delivers them too, `handle_top_level`). The backend
/// never posts `WM_QUIT` (that is always the host's): a session stops on
/// its own `Shared::quit` flag, which every loop checks after each message
/// (callers set it, or `absorb_panic` does), and this posts a private
/// message to the session's message-only window so a loop blocked in
/// `GetMessageW` sees it. That window is destroyed when the session ends,
/// and Windows discards a destroyed window's posted messages, so nothing is
/// left in a host's queue.
pub(super) fn wake_loop(shared: &Shared) {
    let hwnd = shared
        .state
        .try_borrow()
        .map(|st| st.shell.timer_hwnd)
        .unwrap_or_default();
    if !hwnd.0.is_null() {
        // SAFETY: posts a private message to this session's live
        // message-only window.
        unsafe {
            let _ = PostMessageW(Some(hwnd), wake_message(), WPARAM(0), LPARAM(0));
        }
    }
}

// ---------------------------------------------------------------------------
// Window procedures
// ---------------------------------------------------------------------------

/// Recover the shared state stashed in a window's GWLP_USERDATA as an owned
/// `Rc` (strong count bumped), so it stays valid even if handling this very
/// message destroys the window.
pub(super) unsafe fn shared_from(hwnd: HWND) -> Option<Rc<Shared>> {
    // SAFETY: caller guarantees hwnd belongs to one of our classes; the slot
    // holds either null or a live `Rc<Shared>` raw pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: ptr came from Rc::into_raw and its strong count is > 0 (the
    // window itself holds one reference until WM_NCDESTROY).
    unsafe {
        Rc::increment_strong_count(ptr);
        Some(Rc::from_raw(ptr))
    }
}

/// Stash/release the `Rc<Shared>` carried in `CREATESTRUCTW.lpCreateParams`
/// on WM_NCCREATE / WM_NCDESTROY. Shared by both registered classes; the
/// caller forwards the message to `DefWindowProcW` afterwards either way.
pub(super) unsafe fn handle_lifecycle(hwnd: HWND, msg: u32, lparam: LPARAM) {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            // SAFETY: for WM_NCCREATE, lparam points at this window's
            // CREATESTRUCTW; lpCreateParams is the raw Rc<Shared> that
            // create_window/create_widget passed to CreateWindowExW.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            }
        }
    } else if msg == WM_NCDESTROY {
        // A heading surface may have handed UIA a provider.
        super::uia_provider::disconnect(hwnd);
        // SAFETY: take back the pointer stored at WM_NCCREATE (if any).
        let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *const Shared;
        if !ptr.is_null() {
            // SAFETY: ptr came from Rc::into_raw; this releases the
            // window's strong reference.
            unsafe { drop(Rc::from_raw(ptr)) };
        }
    }
}

/// A message handler for one of the registered classes. `None` falls
/// through to `DefWindowProcW`.
pub(super) type Handler = fn(&Rc<Shared>, HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>;

/// The body shared by every registered class: `Rc` bookkeeping on
/// creation and destruction, then `handler`, then the default procedure,
/// all inside [`guarded`] (a panic in `handler` is charged to the window's
/// own session).
///
/// # Safety
/// `hwnd` must belong to a class whose `GWLP_USERDATA` follows the
/// `handle_lifecycle` protocol.
pub(super) unsafe fn class_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    handler: Handler,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        // No session to charge a panic to here: releasing the window's
        // reference may drop the last `Rc<Shared>`.
        return guarded(None, || {
            // SAFETY: forwarded from the caller; then standard forwarding.
            unsafe {
                handle_lifecycle(hwnd, msg, lparam);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        });
    }
    // SAFETY: forwarded from the caller.
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    guarded(Some(&shared), || {
        if panicked(&shared) {
            // SAFETY: standard forwarding.
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        // What had to wait: the focus or the pointer is gone, unless it is
        // back by now.
        let (msg, wparam, lparam) = match msg == later_message() && msg != WM_NULL {
            true if still_so(hwnd, wparam.0 as u32) => (wparam.0 as u32, WPARAM(0), LPARAM(0)),
            true => return LRESULT(0),
            false => (msg, wparam, lparam),
        };
        // Borrowed for a change: what is behind a dialog cannot be told.
        let told = match shared.state.try_borrow() {
            Ok(_) => None,
            Err(_) => refuse_untold(hwnd, msg, wparam, lparam),
        };
        match told.unwrap_or_else(|| handler(&shared, hwnd, msg, wparam, lparam)) {
            Some(result) => result,
            // SAFETY: standard forwarding.
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    })
}

/// The message that has a container put back what control `WPARAM` shows, when
/// its state can be read again ([`refuse_untold`]).
pub(super) fn put_back_message() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.PutBack")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// The message for a window whose state was borrowed as it got message
/// `WPARAM`: to see to that now ([`later`]).
pub(super) fn later_message() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.Later")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// `hwnd` was told by `msg` of the focus or the pointer while the state is
/// borrowed: it is told again when it can do something about it.
pub(super) fn later(hwnd: HWND, msg: u32) {
    // SAFETY: a message posted to a live window of this thread.
    let _ = unsafe { PostMessageW(Some(hwnd), later_message(), WPARAM(msg as usize), LPARAM(0)) };
}

/// Whether what `msg` told `hwnd` ([`later`]) is still so.
pub(super) fn still_so(hwnd: HWND, msg: u32) -> bool {
    // SAFETY: plain queries.
    let (focus, capture) = unsafe { (GetFocus(), GetCapture()) };
    match msg {
        WM_SETFOCUS => focus == hwnd,
        WM_KILLFOCUS => focus != hwnd,
        WM_CAPTURECHANGED => capture != hwnd,
        _ => false,
    }
}

/// What `msg` comes to, sent from outside while the state is borrowed for a
/// change: whether a dialog is over `hwnd` cannot be told, so what the user
/// does, or a control says they did, is refused, and the control shows again
/// what it showed. `Some(None)`: the default procedure has it; `None`: it is
/// no such message.
fn refuse_untold(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<Option<LRESULT>> {
    let done = Some(Some(LRESULT(0)));
    match msg {
        // SAFETY: a plain query.
        WM_NCHITTEST => Some(
            (unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_CHILD.0 != 0)
                .then_some(LRESULT(HTTRANSPARENT as isize)),
        ),
        WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYFIRST..=WM_KEYLAST => done,
        WM_CONTEXTMENU | WM_SETCURSOR => done,
        // What is not drawn now is invalid still, and asked for again.
        WM_PAINT | WM_ERASEBKGND => done,
        WM_GETOBJECT | WM_PRINTCLIENT | WM_CTLCOLORMSGBOX..=WM_CTLCOLORSTATIC => Some(None),
        // Not refused: it is so. The core is told when it can be.
        WM_SETFOCUS | WM_KILLFOCUS | WM_CAPTURECHANGED => {
            later(hwnd, msg);
            Some(None)
        }
        WM_COMMAND | WM_HSCROLL | WM_VSCROLL if lparam.0 == 0 => done,
        WM_COMMAND | WM_HSCROLL => {
            let control = HWND(lparam.0 as *mut c_void);
            // SAFETY: plain messages to live windows of this thread, none of
            // which raises a notification.
            unsafe {
                let kind = GetWindowLongW(control, GWL_STYLE) as u32 & BS_TYPEMASK as u32;
                match (msg, hiword_w(wparam)) {
                    // Itself read at once: it flipped before it reported.
                    (WM_COMMAND, BN_CLICKED) if kind == BS_AUTOCHECKBOX as u32 => {
                        flip_back(control)
                    }
                    (WM_COMMAND, CBN_SELCHANGE) | (WM_HSCROLL, _) => {
                        let control = WPARAM(lparam.0 as usize);
                        let _ = PostMessageW(Some(hwnd), put_back_message(), control, LPARAM(0));
                    }
                    _ => {}
                }
            }
            done
        }
        WM_NOTIFY if lparam.0 != 0 => {
            // SAFETY: for WM_NOTIFY, lparam points at a live NMHDR.
            let code = unsafe { (*(lparam.0 as *const NMHDR)).code };
            // Nonzero: the arrows' control does not move.
            Some((code == UDN_DELTAPOS).then_some(LRESULT(1)))
        }
        _ if msg == super::uia_provider::set_value_message()
            || msg == surface_acc::invoke_message() =>
        {
            done
        }
        _ => None,
    }
}

/// Check box `control` flipped itself before it reported a press that is
/// refused.
///
/// # Safety
/// `control` must be a live check box of this thread.
pub(super) unsafe fn flip_back(control: HWND) {
    // SAFETY: plain messages, neither of which raises a notification.
    unsafe {
        let checked = SendMessageW(control, BM_GETCHECK, None, None).0 as usize;
        let other = usize::from(checked != BST_CHECKED.0 as usize);
        SendMessageW(control, BM_SETCHECK, Some(WPARAM(other)), None);
    }
}

/// Window procedure for top-level Aluminium windows.
pub(super) unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the top-level class.
    unsafe { class_proc(hwnd, msg, wparam, lparam, handle_top_level) }
}

/// Whether `hwnd`'s window shows keyboard focus cues (`WM_QUERYUISTATE`):
/// Fluent shows its focus visual for keyboard focus, not after a click.
pub(super) fn focus_cues_shown(hwnd: HWND) -> bool {
    const UISF_HIDEFOCUS: isize = 0x1;
    // SAFETY: a plain query on a live window of this thread.
    let state = unsafe {
        SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_QUERYUISTATE,
            None,
            None,
        )
    };
    state.0 & UISF_HIDEFOCUS == 0
}

/// Whether input may reach `hwnd`: it is enabled, and so is its window,
/// which an alert or a file dialog disables. Windows keeps only the pointer
/// and the keyboard from a disabled window. What an assistive app asks for
/// (MSAA's default action, say) arrives by message, so it is refused here.
pub(super) fn usable(hwnd: HWND) -> bool {
    // SAFETY: plain queries on a live window.
    unsafe {
        IsWindowEnabled(hwnd).as_bool() && IsWindowEnabled(GetAncestor(hwnd, GA_ROOT)).as_bool()
    }
}

/// Top-level window messages. `None` falls through to `DefWindowProcW`.
pub(super) fn handle_top_level(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // An accessibility object's work, from another thread.
    if msg == super::ui_thread::run_message() {
        return Some(super::ui_thread::run(hwnd, wparam, lparam));
    }
    let broadcast = shared.state.borrow().shell.broadcast_hwnd;
    if hwnd == broadcast {
        if let Some(result) = super::lifecycle::broadcast_message(shared, msg, wparam, lparam) {
            return Some(result);
        }
    }
    // A custom title band's frame, hit tests and caption buttons.
    if let Some(result) = super::chrome::handle(shared, hwnd, msg, wparam, lparam) {
        return Some(result);
    }
    // A command bar's search field reports to its bar.
    if let Some(result) = super::command_bar::search_message(shared, msg, wparam, lparam) {
        return Some(result);
    }
    match msg {
        m if m == dialog_message() => {
            show_pending(shared);
            Some(LRESULT(0))
        }
        m if m == super::alerts::alert_message() => {
            super::alerts::show_pending(shared);
            Some(LRESULT(0))
        }
        m if m == super::menus::context_message() => {
            super::menus::open_pending(shared);
            Some(LRESULT(0))
        }
        m if m == super::menus::release_message() => {
            super::menus::release(shared, wparam.0, lparam.0);
            Some(LRESULT(0))
        }
        // A menu of the bar (wParam: whether it is a shortcut menu).
        WM_ENTERMENULOOP => {
            // One menu at a time: the one the backend draws goes.
            super::drawn_menu::dismiss(shared);
            if wparam.0 == 0 {
                super::menus::bar_opened(shared, hwnd);
            }
            None
        }
        WM_EXITMENULOOP => {
            super::menus::bar_closed(shared, hwnd);
            None
        }
        // Where a drawn bar's native popup has its highlight.
        WM_MENUSELECT => {
            super::drawn_menu_bar::menu_selected(wparam, lparam);
            None
        }
        // The cursor of the widget under the pointer, passed up by the
        // default procedure of each window from it to here.
        WM_SETCURSOR if super::drawn_menu::is_open(shared) => {
            super::drawn_menu::arrow();
            Some(LRESULT(1))
        }
        WM_SETCURSOR if loword_l(lparam) as u32 == HTCLIENT => {
            super::pointer::set_cursor(shared, HWND(wparam.0 as *mut _))
        }
        // A menu bar item (lParam 0, notification code 0).
        WM_COMMAND if lparam.0 == 0 && hiword_w(wparam) == 0 => {
            super::menus::bar_command(shared, hwnd, loword_w(wparam) as u16);
            Some(LRESULT(0))
        }
        m if m == super::lifecycle::posted_work_message() => {
            super::lifecycle::on_posted_work(shared);
            Some(LRESULT(0))
        }
        WM_ERASEBKGND => {
            let erased = erase_with_background(shared, hwnd, wparam);
            // SAFETY: plain query.
            let active = unsafe { GetActiveWindow() } == hwnd;
            super::chrome::paint_band(shared, hwnd, HDC(wparam.0 as *mut c_void), active);
            erased
        }
        WM_SETTINGCHANGE => {
            on_setting_change(shared, hwnd, wparam.0 as u32, lparam);
            // A drawn alert follows the window's palette, and a drawn menu.
            super::drawn_alert::owner_changed(shared, hwnd);
            super::drawn_menu::refresh(shared);
            None
        }
        WM_MOVE => {
            // Web views in the window learn their new screen position.
            super::web_view::moved(shared, hwnd);
            // An alert drawn inside it moves with it; a menu goes.
            super::drawn_alert::owner_changed(shared, hwnd);
            super::drawn_menu::owner_changed(shared, hwnd);
            None
        }
        // What the window's controls leave out is refused on every path to
        // it: the title bar's buttons and double click, the system menu,
        // Alt+F4, the taskbar and Win+arrow all arrive as these.
        // Alt or F10 alone, or Alt and a letter, for a drawn menu bar.
        WM_SYSCOMMAND
            if (wparam.0 & 0xFFF0) as u32 == SC_KEYMENU
                && super::drawn_menu_bar::key_menu(shared, hwnd, lparam) =>
        {
            Some(LRESULT(0))
        }
        WM_SYSCOMMAND => {
            let controls = top_level_controls(shared, hwnd)?;
            let refused = match (wparam.0 & 0xFFF0) as u32 {
                SC_CLOSE => !controls.closable,
                SC_MINIMIZE => !controls.minimizable,
                SC_MAXIMIZE => !controls.zoomable,
                SC_SIZE => !controls.resizable,
                _ => false,
            };
            refused.then_some(LRESULT(0))
        }
        WM_CLOSE => {
            let id = shared
                .state
                .borrow()
                .shell
                .window_ids
                .get(&key(hwnd))
                .copied()?;
            // The core decides whether the window actually closes; do NOT
            // let DefWindowProcW destroy it. Under an alert it is not asked:
            // the close button is as blocked as the rest of the window. A
            // window that is not closable is not asked either: the core
            // closes it with `CloseWindow`, which destroys it.
            let closable = top_level_controls(shared, hwnd).is_none_or(|c| c.closable);
            if usable(hwnd) && closable {
                dispatch_event(shared, Event::WindowCloseRequested { window: id });
            }
            Some(LRESULT(0))
        }
        // Disabled (by an alert or a file dialog), dragged, or on a screen
        // that changed.
        WM_ENABLE | WM_ENTERSIZEMOVE | WM_DISPLAYCHANGE => {
            if msg != WM_ENABLE || wparam.0 == 0 {
                super::drawn_menu::owner_changed(shared, hwnd);
                super::drawn_menu_bar::window_left(shared, hwnd);
            }
            None
        }
        WM_SIZE => {
            super::drawn_menu::owner_changed(shared, hwnd);
            if wparam.0 as u32 == SIZE_MINIMIZED {
                return Some(LRESULT(0));
            }
            // The content is the client area below the command bar.
            let (id, (width, height)) = {
                let st = shared.state.borrow();
                let id = st.shell.window_ids.get(&key(hwnd)).copied()?;
                let size =
                    super::command_bar::content_size(&st, id, loword_l(lparam), hiword_l(lparam));
                (id, size)
            };
            dispatch_event(
                shared,
                Event::WindowResized {
                    window: id,
                    width,
                    height,
                },
            );
            super::command_bar::window_changed(shared, id);
            // Maximising or restoring moves a custom title band's frame.
            super::chrome::refresh(shared, hwnd);
            // An alert drawn inside it covers its new size.
            super::drawn_alert::owner_changed(shared, hwnd);
            Some(LRESULT(0))
        }
        // A context menu's loop has nothing to do (a test driver may hold
        // it there).
        WM_ENTERIDLE if wparam.0 == MSGF_MENU as usize => {
            super::menus::hold_idle(shared, HWND(lparam.0 as *mut _));
            None
        }
        WM_ACTIVATE => on_activate(shared, hwnd, wparam),
        m if m != 0 && m == super::tray::popover_deactivated_message() => {
            super::tray::on_popover_deactivated(shared, hwnd);
            Some(LRESULT(0))
        }
        WM_SETFOCUS => on_set_focus(shared, hwnd),
        WM_GETMINMAXINFO => on_minmax(shared, hwnd, lparam),
        WM_DPICHANGED => on_dpi_changed(shared, hwnd, wparam, lparam),
        WM_MOUSEWHEEL => on_top_level_wheel(shared, wparam, lparam),
        // Sideways: only a table scrolls that way.
        WM_MOUSEHWHEEL => super::table::input::wheel_at(
            shared,
            (signed_x(lparam), signed_y(lparam)),
            wparam,
            true,
        ),
        // A modal loop of Windows' (a menu, moving the window) delivers it too:
        // what is queued does not wait for that loop's end.
        m if m == wake_message() => {
            super::dispatch::pump(shared);
            Some(LRESULT(0))
        }
        WM_TIMER => {
            let id = wparam.0 as u64;
            if !shared.timers_held.get() && shared.state.borrow().shell.timers.contains_key(&id) {
                dispatch_event(shared, Event::Tick { id });
            }
            Some(LRESULT(0))
        }
        _ => control_message(shared, hwnd, msg, wparam, lparam),
    }
}

/// Whether `child` is a live descendant of `window`.
fn is_live_child(window: HWND, child: HWND) -> bool {
    // SAFETY: plain window-manager queries.
    !child.0.is_null()
        && unsafe { IsWindow(Some(child)) }.as_bool()
        && unsafe { IsChild(window, child) }.as_bool()
}

/// Whether `child`, a descendant of `window`, shows as far as the window
/// does: neither it nor what it is in is hidden. (`IsWindowVisible` also
/// says no while the window itself is hidden.)
pub(super) fn is_shown_in(window: HWND, child: HWND) -> bool {
    let mut at = child;
    while !at.0.is_null() && at != window {
        // SAFETY: plain window-manager queries.
        unsafe {
            if GetWindowLongW(at, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0 {
                return false;
            }
            at = GetAncestor(at, GA_PARENT);
        }
    }
    true
}

/// Remember the focused control when the window is deactivated, and give
/// it focus back on reactivation (what dialogs do; the default procedure
/// would focus the window itself and lose the user's place). A control
/// that is hidden is neither remembered nor given the focus: what the user
/// types would go where nobody sees it.
fn on_activate(shared: &Rc<Shared>, hwnd: HWND, wparam: WPARAM) -> Option<LRESULT> {
    let id = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&key(hwnd))
        .copied()?;
    if loword_w(wparam) == WA_INACTIVE {
        super::pointer::window_deactivated(shared, hwnd);
        super::tray::window_deactivated(shared, hwnd);
        super::drawn_menu::owner_changed(shared, hwnd);
        super::drawn_menu_bar::window_left(shared, hwnd);
        // SAFETY: plain query.
        let focus = unsafe { GetFocus() };
        if is_live_child(hwnd, focus) {
            if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&id.0) {
                w.last_focus = if is_shown_in(hwnd, focus) {
                    focus
                } else {
                    HWND::default()
                };
            }
        }
        return None;
    }
    let saved = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&id.0)
        .map(|w| w.last_focus)?;
    if super::set_aside::holds(shared, id) {
        // It is behind a dialog (`set_aside.rs`), and `saved` older.
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
        return Some(LRESULT(0));
    }
    if is_live_child(hwnd, saved) && is_shown_in(hwnd, saved) {
        // SAFETY: saved is a live child of this thread's window.
        unsafe {
            let _ = SetFocus(Some(saved));
        }
        return Some(LRESULT(0));
    }
    None
}

/// The window itself received focus (activation with nothing to restore).
/// Focus stays on the window: no control is focused until the user tabs in
/// or the app asks (`Focus`), as in the headless reference and AppKit.
/// Tab from the window focuses the first control (`keyboard.rs`).
fn on_set_focus(shared: &Rc<Shared>, hwnd: HWND) -> Option<LRESULT> {
    if !shared
        .state
        .borrow()
        .shell
        .window_ids
        .contains_key(&key(hwnd))
    {
        return None; // the message-only timer window
    }
    Some(LRESULT(0))
}

/// What the user may do to top-level window `hwnd`, if it is one of
/// this session's.
fn top_level_controls(
    shared: &Shared,
    hwnd: HWND,
) -> Option<aluminium_core::protocol::WindowControls> {
    let st = shared.state.borrow();
    let id = st.shell.window_ids.get(&key(hwnd))?;
    st.shell.windows.get(&id.0).map(|w| w.controls)
}

/// Enforce the window's minimum *content* size (plus frame) during resize.
pub(super) fn on_minmax(shared: &Rc<Shared>, hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 == 0 {
        return None;
    }
    let (min_w, min_h, dpi, style, controls, bar) = {
        let st = shared.state.borrow();
        let id = st.shell.window_ids.get(&key(hwnd)).copied()?;
        let w = st.shell.windows.get(&id.0)?;
        let bar = super::command_bar::content_top_px(&st, id);
        (w.min_width, w.min_height, w.dpi, w.style, w.controls, bar)
    };
    // A window of fixed size opens at exactly its size, which its minimum
    // does not bound; the user has no frame to resize it by.
    if !controls.resizable {
        return None;
    }
    // The command bar is above the content's minimum.
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: to_px(min_w, dpi),
        bottom: to_px(min_h, dpi) + bar,
    };
    super::chrome::adjust_window_rect(
        &mut rect,
        style,
        // A menu bar takes height from the frame, not the content.
        // SAFETY: plain query on a live window.
        !unsafe { windows::Win32::UI::WindowsAndMessaging::GetMenu(hwnd) }.is_invalid(),
        super::dispatch::window_style(shared, hwnd),
        WINDOW_EX_STYLE_TOP_LEVEL,
        dpi,
    );
    // SAFETY: for WM_GETMINMAXINFO, lparam points at a mutable MINMAXINFO.
    unsafe {
        let mmi = lparam.0 as *mut MINMAXINFO;
        (*mmi).ptMinTrackSize = POINT {
            x: rect.right - rect.left,
            y: rect.bottom - rect.top,
        };
    }
    Some(LRESULT(0))
}

/// The window moved to a monitor with a different DPI: adopt the suggested
/// rect, then re-convert every widget frame and font from logical points.
pub(super) fn on_dpi_changed(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let id = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&key(hwnd))
        .copied()?;
    let new_dpi = loword_w(wparam).max(1);
    {
        let mut st = shared.state.borrow_mut();
        let old_dpi = st
            .shell
            .windows
            .get(&id.0)
            .map(|w| w.dpi)
            .unwrap_or(96)
            .max(1);
        if let Some(w) = st.shell.windows.get_mut(&id.0) {
            w.dpi = new_dpi;
        }
        // Keep scroll positions stable across the DPI switch.
        for w in st.content.widgets.values_mut().filter(|w| w.window == id) {
            if let Some(sc) = w.scroll.as_mut() {
                sc.offset_px = (sc.offset_px as i64 * new_dpi as i64 / old_dpi as i64) as i32;
            }
        }
    }
    // Publish the new measurement DPI before anything can lay out: the
    // SetWindowPos below synchronously delivers WM_SIZE, whose
    // WindowResized runs the core's layout, which measures text.
    shared.kit.measure_dpi.set(new_dpi);
    // Tell the core the new backing scale before the resize lays the window
    // out: it forgets the window's text measurements (stale at the old DPI
    // even where the logical layout does not change), lays it out again and
    // snaps frames to the new pixel grid. Queued behind the batch being
    // applied, if any, like any event.
    dispatch_event(
        shared,
        Event::WindowScaleChanged {
            window: id,
            scale: new_dpi as f32 / 96.0,
        },
    );
    if lparam.0 != 0 {
        // SAFETY: for WM_DPICHANGED, lparam points at the suggested new
        // window rectangle.
        let rect = unsafe { *(lparam.0 as *const RECT) };
        // SAFETY: hwnd is live. The nested WM_SIZE dispatches WindowResized
        // at the new DPI (state and measure DPI already updated above).
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    refresh_window_widgets(shared, id);
    super::chrome::refresh(shared, hwnd);
    super::command_bar::window_changed(shared, id);
    // A drawn alert's backdrop again, now that the widgets have their
    // fonts at the new DPI: the WM_SIZE above printed the window with the
    // new frames but the old fonts.
    super::drawn_alert::owner_changed(shared, hwnd);
    Some(LRESULT(0))
}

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

use aluminium_core::protocol::{
    CornerRadii, Event, Rgba, TextEdit, WidgetId, WidgetKind, WindowId,
};

use super::appearance::{
    dark_control_colorref, default_text, on_setting_change, Palette, DARK_TEXT,
};
use super::dialogs::{dialog_message, show_pending};
use super::dispatch::{dispatch_event, WINDOW_EX_STYLE_TOP_LEVEL};
use super::frames::{apply_frame, flush_frames, scroll_to, snapshot_scroll};
use super::pointer;
use super::set_aside::may_change;
use super::state::{Shared, State};
use super::surface_acc;
use super::util::{
    colorref, hiword_l, hiword_w, key, loword_l, loword_w, signed_x, signed_y, wheel_delta,
};
use super::widgets::{
    apply_font, check_radio_rows, commit_number_edit, get_window_text, note_selection, spin_number,
    update_trackbar_pos,
};
use super::{DEFAULT_WHEEL_LINES, SLIDER_TICKS, TBM_GETPOS};
use crate::logic::to_px;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect, GetSysColorBrush,
    InvalidateRect, SetBkColor, SetBkMode, SetTextColor, COLOR_BTNFACE, HBRUSH, HDC, PAINTSTRUCT,
    TRANSPARENT,
};
use windows::Win32::UI::Controls::{BST_CHECKED, NMHDR, NMUPDOWN, UDN_DELTAPOS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetCapture, GetFocus, IsWindowEnabled, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetClientRect, GetPropW, GetScrollInfo, GetWindowLongPtrW,
    GetWindowLongW, GetWindowRect, IsChild, IsWindow, PostMessageW, RegisterWindowMessageW,
    SendMessageW, SetPropW, SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW,
    WindowFromPoint, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_TYPEMASK,
    CBN_SELCHANGE, CB_GETCURSEL, CREATESTRUCTW, EN_CHANGE, EN_KILLFOCUS, GA_PARENT, GA_ROOT,
    GWLP_USERDATA, GWL_STYLE, HTCLIENT, HTTRANSPARENT, MINMAXINFO, MSGF_MENU, SB_BOTTOM,
    SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP,
    SB_VERT, SCROLLBAR_COMMAND, SCROLLINFO, SC_CLOSE, SC_KEYMENU, SC_MAXIMIZE, SC_MINIMIZE,
    SC_SIZE, SIF_TRACKPOS, SIZE_MINIMIZED, SPI_GETWHEELSCROLLLINES, SWP_NOACTIVATE, SWP_NOZORDER,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORMSGBOX, WM_CTLCOLORSTATIC, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENABLE, WM_ENTERIDLE,
    WM_ENTERMENULOOP, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITMENULOOP, WM_GETMINMAXINFO,
    WM_GETOBJECT, WM_HSCROLL, WM_KEYFIRST, WM_KEYLAST, WM_KILLFOCUS, WM_MENUSELECT, WM_MOUSEFIRST,
    WM_MOUSEHWHEEL, WM_MOUSELAST, WM_MOUSEWHEEL, WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST,
    WM_NOTIFY, WM_NULL, WM_PAINT, WM_PRINTCLIENT, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE,
    WM_SIZE, WM_SYSCOMMAND, WM_TIMER, WM_UPDATEUISTATE, WM_VSCROLL, WS_CHILD, WS_VISIBLE,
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
        .map(|st| st.timer_hwnd)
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

/// Whether `hwnd` is the window of a widget with the `Heading` role.
pub(super) fn is_heading(shared: &Shared, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    st.widget_ids
        .get(&key(hwnd))
        .and_then(|id| st.widgets.get(&id.0))
        .is_some_and(|w| w.a11y.role == Some(aluminium_core::protocol::AccessibilityRole::Heading))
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
            Err(_) => refuse_untold(&shared, hwnd, msg, wparam, lparam),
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
fn put_back_message() -> u32 {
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
fn refuse_untold(
    shared: &Shared,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<Option<LRESULT>> {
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
                        flip_back(shared, control)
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
/// refused. As the app's own write: `outside.rs` would refuse it too.
///
/// # Safety
/// `control` must be a live check box of this thread.
unsafe fn flip_back(shared: &Shared, control: HWND) {
    // SAFETY: a plain message.
    unsafe {
        let checked = SendMessageW(control, BM_GETCHECK, None, None).0 as usize;
        let other = usize::from(checked != BST_CHECKED.0 as usize);
        super::widgets::set_silently(shared, control, BM_SETCHECK, other, 0);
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

/// Window procedure for `Scroll` container windows.
pub(super) unsafe extern "system" fn scroll_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the scroll class.
    unsafe { class_proc(hwnd, msg, wparam, lparam, handle_scroll_message) }
}

/// Window procedure for `RadioGroup` container windows.
pub(super) unsafe extern "system" fn group_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the group class.
    unsafe { class_proc(hwnd, msg, wparam, lparam, handle_group_message) }
}

/// Window procedure for `Surface` containers.
pub(super) unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the surface class.
    unsafe { class_proc(hwnd, msg, wparam, lparam, handle_surface_message) }
}

/// The brush behind child `control`: of the colour under it
/// (`behind.rs`), or its window's.
fn brush_behind(st: &State, control: HWND) -> HBRUSH {
    let id = st.widget_ids.get(&key(control)).copied();
    if let Some(brush) = id.and_then(|id| super::behind::brush_behind(st, id)) {
        return brush;
    }
    match palette_at(st, control) {
        Palette::Dark => st.dark_face_brush,
        Palette::Light => st.light_face_brush,
        // SAFETY: system brushes are owned by the OS and never deleted.
        Palette::HighContrast => unsafe { GetSysColorBrush(COLOR_BTNFACE) },
    }
}

/// The colour behind child window `hwnd`.
pub(super) fn color_behind(st: &State, hwnd: HWND) -> Rgba {
    match st.widget_ids.get(&key(hwnd)) {
        Some(id) => super::behind::color_behind(st, *id),
        None => palette_at(st, hwnd).face(),
    }
}

/// The palette of the top-level window holding `hwnd` (or being it).
pub(super) fn palette_at(st: &State, hwnd: HWND) -> Palette {
    // SAFETY: plain window-manager query.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    st.window_ids
        .get(&key(root))
        .map_or(Palette::Light, |w| Palette::of(st, *w))
}

/// Fill a container that has no look of its own (a window, a scroll view, a
/// radio group) with what is behind it and the shadows of what is on it, on
/// `WM_ERASEBKGND` (the class brush would always be the window face).
fn erase_with_background(shared: &Rc<Shared>, hwnd: HWND, wparam: WPARAM) -> Option<LRESULT> {
    use aluminium_core::protocol::NativeParent;
    let hdc = HDC(wparam.0 as *mut c_void);
    let mut rect = RECT::default();
    // SAFETY: hwnd is live.
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    let (job, brush) = {
        let st = shared.state.borrow();
        let id = st.widget_ids.get(&key(hwnd)).copied();
        let window = st.window_ids.get(&key(hwnd)).copied();
        let shadows = match (id, window) {
            (Some(id), _) => super::behind::shadows_in(&st, NativeParent::ScrollContent(id), None),
            (_, Some(window)) => super::behind::shadows_in(&st, NativeParent::Window(window), None),
            _ => Vec::new(),
        };
        let behind = match id {
            Some(id) => super::behind::behind(&st, id),
            None => super::behind::Behind::face(palette_at(&st, hwnd).face()),
        };
        let plain = shadows.is_empty() && behind.flat().is_some();
        let job = (!plain).then_some(super::draw::SurfacePaint {
            behind,
            fill: None,
            border: None,
            radii: CornerRadii::default(),
            shadows,
            underline: None,
        });
        (job, brush_behind(&st, hwnd))
    };
    let paint = |hdc| match &job {
        Some(job) => super::draw::paint_surface(shared, hdc, &rect, job),
        None => false,
    };
    // SAFETY: hdc is the DC this WM_ERASEBKGND hands over.
    unsafe {
        if !with_print_buffer(shared, hdc, &rect, paint) {
            FillRect(hdc, &rect, brush);
        }
    }
    Some(LRESULT(1))
}

/// Paint into `hdc`, through a bitmap while windows are being printed for a
/// snapshot (`behind.rs`): Direct2D ignores such a DC's origin.
fn with_print_buffer(
    shared: &Shared,
    hdc: HDC,
    rect: &RECT,
    paint: impl FnOnce(HDC) -> bool,
) -> bool {
    if shared.printing.get() {
        super::behind::buffered(hdc, rect, paint)
    } else {
        paint(hdc)
    }
}

/// Surface messages: painting, plus the notifications of the controls
/// inside it. Controls notify their *immediate* parent, so without the
/// `control_message` fallthrough a button, checkbox, select, slider or text
/// input inside a Surface would never report anything.
pub(super) fn handle_surface_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if let Some(result) = pointer::surface_message(shared, hwnd, msg, wparam, lparam) {
        return Some(result);
    }
    let clickable = || {
        let st = shared.state.borrow();
        st.widget_ids
            .get(&key(hwnd))
            .and_then(|id| st.widgets.get(&id.0))
            .is_some_and(|w| w.clickable)
    };
    if msg == WM_GETOBJECT {
        if let Some(result) = super::uia_choice::get_object(shared, hwnd, wparam, lparam) {
            return Some(result);
        }
    }
    if msg == WM_GETOBJECT
        && (is_heading(shared, hwnd) || super::uia_provider::is_range(shared, hwnd))
    {
        if let Some(result) = super::uia_provider::get_object(shared, hwnd, wparam, lparam) {
            return Some(result);
        }
    }
    if msg == WM_GETOBJECT && surface_acc::serves(shared, hwnd) {
        return surface_acc::get_object(shared, hwnd, wparam, lparam);
    }
    if msg == super::uia_provider::set_value_message() {
        // A range surface's UIA SetValue (`uia_provider.rs`).
        if may_change(shared, hwnd) {
            super::uia_provider::set_value(shared, hwnd, f64::from_bits(wparam.0 as u64));
        }
        return Some(LRESULT(0));
    }
    if msg == surface_acc::invoke_message() {
        // The default action of a clickable surface's accessible object
        // (UIA Invoke): one Clicked, if it can still be pressed.
        let id = shared.state.borrow().widget_ids.get(&key(hwnd)).copied();
        if let (Some(id), true, true) = (id, clickable(), may_change(shared, hwnd)) {
            dispatch_event(shared, Event::Clicked { id });
        }
        return Some(LRESULT(0));
    }
    match msg {
        // The focus visual of a focusable surface (keyboard cues shown or
        // hidden repaint it too; the default procedure records the state).
        WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE => {
            // SAFETY: hwnd is live.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            // A list's goes where it can be seen. The default procedure
            // first: it records whether the focus shows.
            // SAFETY: standard forwarding.
            let result = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            match msg {
                // Unless told late, when a list may have it already.
                WM_KILLFOCUS => {
                    // SAFETY: a plain query.
                    let focus = unsafe { GetFocus() };
                    let focus = if focus == hwnd {
                        HWND::default()
                    } else {
                        focus
                    };
                    super::list_focus::set(shared, focus);
                }
                WM_SETFOCUS => super::list_focus::set(shared, hwnd),
                // SAFETY: a plain query.
                _ if unsafe { GetFocus() } == hwnd => super::list_focus::set(shared, hwnd),
                _ => {}
            }
            Some(result)
        }
        // WM_PAINT fills the whole client area, so erasing first would only
        // paint it twice (flicker).
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let mut rect = RECT::default();
            // SAFETY: hwnd is live and this is its WM_PAINT.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut paint);
                let _ = GetClientRect(hwnd, &mut rect);
                paint_surface(shared, hwnd, hdc, &rect);
                let _ = EndPaint(hwnd, &paint);
            }
            Some(LRESULT(0))
        }
        WM_PRINTCLIENT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let mut rect = RECT::default();
            // SAFETY: plain query on a live window.
            let _ = unsafe { GetClientRect(hwnd, &mut rect) };
            super::behind::buffered(hdc, &rect, |hdc| {
                paint_surface(shared, hwnd, hdc, &rect);
                true
            });
            Some(LRESULT(0))
        }
        WM_SIZE => {
            invalidate_border_strips(shared, hwnd, loword_l(lparam), hiword_l(lparam));
            let scaled = {
                let st = shared.state.borrow();
                st.widget_ids
                    .get(&key(hwnd))
                    .and_then(|id| st.widgets.get(&id.0))
                    .is_some_and(super::draw::paints_with_d2d)
            };
            if scaled {
                // Rounded corners and shapes scale with the size.
                // SAFETY: hwnd is live.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            None
        }
        _ => control_message(shared, hwnd, msg, wparam, lparam),
    }
}

/// A Surface was resized to `width` × `height` pixels. Without
/// `CS_HREDRAW`/`CS_VREDRAW` Windows keeps the old client pixels and only
/// asks for the newly exposed area, so a bordered surface would keep its
/// old right and bottom border lines inside the grown area (and lose them
/// at the new edges when shrinking). Invalidate the border strips at both
/// the old and the new size.
fn invalidate_border_strips(shared: &Rc<Shared>, hwnd: HWND, width: i32, height: i32) {
    let (old, border_px) = {
        let mut st = shared.state.borrow_mut();
        let Some(id) = st.widget_ids.get(&key(hwnd)).copied() else {
            return;
        };
        let dpi = st
            .widgets
            .get(&id.0)
            .and_then(|w| st.windows.get(&w.window.0))
            .map_or(96, |d| d.dpi);
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let old = std::mem::replace(&mut w.surface_px, (width, height));
        let border_px = if w.border_width > 0.0 {
            to_px(w.border_width, dpi).max(1)
        } else {
            0
        };
        (old, border_px)
    };
    if border_px == 0 || old == (width, height) {
        return;
    }
    let tall = old.1.max(height);
    let wide = old.0.max(width);
    let strips = [
        // Right edges, old and new.
        RECT {
            left: old.0 - border_px,
            top: 0,
            right: old.0,
            bottom: tall,
        },
        RECT {
            left: width - border_px,
            top: 0,
            right: width,
            bottom: tall,
        },
        // Bottom edges, old and new.
        RECT {
            left: 0,
            top: old.1 - border_px,
            right: wide,
            bottom: old.1,
        },
        RECT {
            left: 0,
            top: height - border_px,
            right: wide,
            bottom: height,
        },
    ];
    for strip in strips {
        // SAFETY: hwnd is live; the rectangle is clipped to the client area.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), Some(&strip), false);
        }
    }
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

/// Paint a surface or a shape into `hdc`: what is behind it, then itself.
/// A plain rectangle on one colour is filled with GDI; anything else is
/// drawn with Direct2D, and as a rectangle with GDI if that fails.
fn paint_surface(shared: &Rc<Shared>, hwnd: HWND, hdc: HDC, rect: &RECT) {
    use super::draw::SurfacePaint;
    use aluminium_core::protocol::{LineCap, LineJoin, LinearGradient, ShapePath};
    struct ShapeJob {
        path: Option<ShapePath>,
        fill: Option<Rgba>,
        gradient: Option<LinearGradient>,
        stroke: Option<(Rgba, f32, LineCap, LineJoin)>,
        opacity: f32,
    }
    let (job, shape, corners, dpi, palette, focus_visual, apart) = {
        let st = shared.state.borrow();
        let Some(id) = st.widget_ids.get(&key(hwnd)).copied() else {
            return;
        };
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let palette = Palette::of(&st, w.window);
        let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let border = super::behind::border(w, dpi);
        // A text field's chrome draws Fluent's bottom stroke over its
        // border (`field_frame.rs`); no border, no stroke.
        let underline = w.field_chrome.then_some(border).flatten().map(|(c, _)| {
            let (c, width) = super::field_frame::bottom_stroke(
                palette,
                c,
                super::field_frame::has_focus_within(hwnd),
            );
            (c, (width * dpi as f32 / 96.0).round().max(1.0))
        });
        let job = SurfacePaint {
            behind: super::behind::behind(&st, id),
            fill: w.background,
            border,
            radii: super::draw::radii_px(w.radii, dpi),
            shadows: super::behind::shadows_on(&st, id, None),
            underline,
        };
        let shape = w.shape.as_deref().map(|shape| ShapeJob {
            path: shape.path.clone(),
            fill: shape.fill.map(|c| super::appearance::resolve(c, palette)),
            gradient: shape.gradient.clone(),
            stroke: super::draw::stroke_px(shape.stroke, palette, dpi),
            opacity: w.opacity,
        });
        // Windows gives a container the focus of a focused control removed
        // from it. Only a surface the app made focusable shows it.
        // SAFETY: a plain query.
        let focused = w.focusable && unsafe { GetFocus() } == hwnd;
        // How much of its trailing edge the focus visual keeps clear, if it
        // has one.
        let focus_visual = match super::list_focus::row(shared) {
            Some((list, row, clear)) if row == id => Some((list, clear)),
            Some((list, ..)) if list == id => None,
            _ => focused.then_some((id, 0)),
        };
        // `ring_window.rs` shows that one.
        let apart = super::ring_window::has(w);
        (job, shape, w.radii, dpi, palette, focus_visual, apart)
    };
    let flat = job.behind.flat();
    let plain = shape.is_none()
        && flat.is_some()
        && job.shadows.is_empty()
        && !super::draw::has_radius(corners);
    let painted = !plain
        && match &shape {
            Some(s) => super::draw::paint_shape(
                shared,
                hdc,
                rect,
                Some(&job.behind),
                s.path.as_ref(),
                s.fill,
                s.gradient.as_ref(),
                s.stroke,
                s.opacity,
            ),
            None => super::draw::paint_surface(shared, hdc, rect, &job),
        };
    if !painted {
        // GDI has no alpha: a translucent fill is composited over what is
        // behind, and a translucent border (a kit's hairline separator)
        // over the fill, as Direct2D blends them.
        let behind = flat.unwrap_or_else(|| job.behind.color(palette.face()));
        let fill = job
            .fill
            .map_or(behind, |f| super::widgets::composite(f, behind));
        let rect = *rect;
        // SAFETY: every GDI object created here is deleted here.
        unsafe {
            let brush = CreateSolidBrush(colorref(fill));
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
            if let Some((border, width)) = job.border {
                let brush = CreateSolidBrush(colorref(super::widgets::composite(border, fill)));
                let mut rect = rect;
                for _ in 0..width.round() as i32 {
                    FrameRect(hdc, &rect, brush);
                    rect.left += 1;
                    rect.top += 1;
                    rect.right -= 1;
                    rect.bottom -= 1;
                }
                let _ = DeleteObject(brush.into());
            }
        }
    }
    let ringed = focus_visual.filter(|_| shape.is_none() && !apart && focus_cues_shown(hwnd));
    if let Some((of, clear)) = ringed {
        let rect = RECT {
            right: rect.right - clear,
            ..*rect
        };
        let under = job.behind.color(palette.face());
        let on = job
            .fill
            .map_or(under, |fill| super::widgets::composite(fill, under));
        let ring = super::draw::Ring::of(shared, of, palette, dpi, on);
        let radii = super::draw::radii_px(corners, dpi);
        super::draw::paint_focus_visual(shared, hdc, &rect, radii, &ring);
    }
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

/// `control` reported a press or a choice that is refused ([`may_change`]): it
/// shows what it showed before.
fn refuse_change(shared: &Rc<Shared>, control: HWND, id: WidgetId, kind: WidgetKind) {
    // SAFETY: plain messages to a live control, neither of which raises a
    // notification.
    unsafe {
        match kind {
            WidgetKind::Checkbox | WidgetKind::Switch => flip_back(shared, control),
            WidgetKind::Slider => update_trackbar_pos(shared, id),
            WidgetKind::Select => {
                let state = shared.state.borrow();
                let shown = state.widgets.get(&id.0).map_or(-1, |w| w.selection);
                drop(state);
                super::widgets::choose_item(shared, control, shown as usize);
            }
            _ => {}
        }
    }
}

/// Radio-group container messages: row clicks and row backgrounds. Rows are
/// internal to the group (never in `widget_ids`), so nothing here goes
/// through `control_message`.
pub(super) fn handle_group_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_COMMAND => {
            if lparam.0 == 0 || hiword_w(wparam) != BN_CLICKED {
                return Some(LRESULT(0));
            }
            let control = HWND(lparam.0 as *mut c_void);
            if !may_change(shared, control) {
                return Some(LRESULT(0)); // the row does not check itself
            }
            let (id, index, buttons) = {
                let mut st = shared.state.borrow_mut();
                let id = st.widget_ids.get(&key(hwnd)).copied()?;
                let r = st.widgets.get_mut(&id.0)?.radio.as_mut()?;
                let index = r.buttons.iter().position(|b| *b == control)?;
                r.selected = index;
                (id, index, r.buttons.clone())
            };
            // Owner-managed selection: reflect the pick explicitly, then
            // report it.
            check_radio_rows(shared, &buttons, index);
            dispatch_event(shared, Event::SelectionChanged { id, index });
            Some(LRESULT(0))
        }
        WM_ERASEBKGND => erase_with_background(shared, hwnd, wparam),
        WM_NOTIFY => super::radio_paint::notify(shared, hwnd, lparam),
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            // Radio rows draw their label over the container's background.
            let hdc = HDC(wparam.0 as *mut c_void);
            let (brush, text) = {
                let st = shared.state.borrow();
                (brush_behind(&st, hwnd), default_text(palette_at(&st, hwnd)))
            };
            // SAFETY: hdc is the row's paint DC for this message.
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                if let Some(c) = text {
                    SetTextColor(hdc, colorref(c));
                }
            }
            Some(LRESULT(brush.0 as isize))
        }
        _ => None,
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
    let broadcast = shared.state.borrow().broadcast_hwnd;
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
            let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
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
                let id = st.window_ids.get(&key(hwnd)).copied()?;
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
            if !shared.timers_held.get() && shared.state.borrow().timers.contains_key(&id) {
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
    let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
    if loword_w(wparam) == WA_INACTIVE {
        super::pointer::window_deactivated(shared, hwnd);
        super::tray::window_deactivated(shared, hwnd);
        super::drawn_menu::owner_changed(shared, hwnd);
        super::drawn_menu_bar::window_left(shared, hwnd);
        // SAFETY: plain query.
        let focus = unsafe { GetFocus() };
        if is_live_child(hwnd, focus) {
            if let Some(w) = shared.state.borrow_mut().windows.get_mut(&id.0) {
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
    if !shared.state.borrow().window_ids.contains_key(&key(hwnd)) {
        return None; // the message-only timer window
    }
    Some(LRESULT(0))
}

/// Scroll-container messages. `None` falls through to `DefWindowProcW`
/// (which also bubbles unhandled WM_MOUSEWHEEL up the parent chain).
pub(super) fn handle_scroll_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        // lParam == 0 means "from this window's own scroll bar" (a scroll
        // control would pass its HWND).
        WM_VSCROLL if lparam.0 == 0 && !super::set_aside::in_reach(shared, hwnd) => {
            Some(LRESULT(0))
        }
        WM_VSCROLL if lparam.0 == 0 => {
            let id = shared.state.borrow().widget_ids.get(&key(hwnd)).copied()?;
            let (offset, line, viewport, max_off) = snapshot_scroll(shared, id)?;
            let code = SCROLLBAR_COMMAND(loword_w(wparam) as i32);
            let target = if code == SB_LINEUP {
                offset - line
            } else if code == SB_LINEDOWN {
                offset + line
            } else if code == SB_PAGEUP {
                offset - viewport
            } else if code == SB_PAGEDOWN {
                offset + viewport
            } else if code == SB_TOP {
                0
            } else if code == SB_BOTTOM {
                max_off
            } else if code == SB_THUMBTRACK || code == SB_THUMBPOSITION {
                let mut si = SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                // SAFETY: si is valid; hwnd is live. SIF_TRACKPOS gives the
                // full 32-bit drag position (the wParam word is 16-bit).
                if unsafe { GetScrollInfo(hwnd, SB_VERT, &mut si) }.is_err() {
                    return Some(LRESULT(0));
                }
                si.nTrackPos
            } else {
                return Some(LRESULT(0)); // SB_ENDSCROLL etc.
            };
            scroll_to(shared, id, target);
            Some(LRESULT(0))
        }
        WM_ERASEBKGND => erase_with_background(shared, hwnd, wparam),
        // An overlay scroll view has no WS_VSCROLL for Windows' own Scroll
        // pattern: it serves its own (`uia_scroll.rs`).
        WM_GETOBJECT => super::uia_scroll::get_object(shared, hwnd, wparam, lparam)
            .or_else(|| control_message(shared, hwnd, msg, wparam, lparam)),
        // WM_MOUSEWHEEL deliberately falls through: focus-routed wheel
        // messages must bubble to the top-level window, where
        // `on_top_level_wheel` does the full under-cursor, innermost-first
        // routing. Handling it here would scroll a container the cursor is
        // not over.
        _ => control_message(shared, hwnd, msg, wparam, lparam),
    }
}

/// Notifications from child controls, shared by every container proc
/// (top-level, scroll, surface) since controls notify their *immediate*
/// parent, `parent`.
pub(super) fn control_message(
    shared: &Rc<Shared>,
    parent: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        _ if msg == put_back_message() && msg != WM_NULL => {
            let control = HWND(wparam.0 as *mut c_void);
            let known = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied();
                id.and_then(|id| Some((id, st.widgets.get(&id.0)?.kind)))
            };
            if let Some((id, kind @ (WidgetKind::Select | WidgetKind::Slider))) = known {
                refuse_change(shared, control, id, kind);
            }
            Some(LRESULT(0))
        }
        WM_CONTEXTMENU => super::menus::on_context_request(shared, wparam, lparam),
        WM_COMMAND => {
            if lparam.0 == 0 {
                return None; // a menu bar item reaches only top-level windows
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, kind) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                (id, st.widgets.get(&id.0)?.kind)
            };
            let code = hiword_w(wparam);
            if [BN_CLICKED, CBN_SELCHANGE].contains(&code) && !may_change(shared, control) {
                refuse_change(shared, control, id, kind);
                return Some(LRESULT(0));
            }
            match kind {
                WidgetKind::Button if code == BN_CLICKED => {
                    dispatch_event(shared, Event::Clicked { id });
                }
                WidgetKind::Checkbox | WidgetKind::Switch if code == BN_CLICKED => {
                    // BS_AUTOCHECKBOX already flipped the state; report it.
                    // (A Switch is the same control minus the label.)
                    // SAFETY: control is live.
                    let checked = unsafe { SendMessageW(control, BM_GETCHECK, None, None) }.0
                        == BST_CHECKED.0 as isize;
                    dispatch_event(shared, Event::Toggled { id, value: checked });
                }
                WidgetKind::NumberInput if code == EN_KILLFOCUS => {
                    // Focus loss commits the typed value (Enter commits via
                    // the `number_edit_proc` subclass). While the input method
                    // composes, the field does not have the whole number
                    // yet: `subclass.rs` commits when it does.
                    let composing =
                        (shared.state.borrow().widgets.get(&id.0)).is_some_and(|w| w.composing);
                    if !composing {
                        commit_number_edit(shared, id);
                    }
                }
                // The suppress guard skips programmatic echoes
                // (SetWindowTextW during batch application fires EN_CHANGE
                // synchronously).
                WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
                    if code == EN_CHANGE && shared.suppress.get() == 0 =>
                {
                    let mut text = get_window_text(control);
                    if kind == WidgetKind::TextArea {
                        // Multi-line EDITs store CRLF; the protocol
                        // carries LF.
                        text = text.replace("\r\n", "\n");
                    }
                    // While the input method has marked text, the edit is
                    // provisional (`subclass.rs` reports the end).
                    let (composing, ending) = shared
                        .state
                        .borrow()
                        .widgets
                        .get(&id.0)
                        .map_or((false, false), |w| (w.composing, w.ime_ending));
                    if composing && ending {
                        // The final text of an ending composition: the end
                        // reports it (`subclass.rs`), once.
                        return Some(LRESULT(0));
                    }
                    let event = if composing {
                        Event::TextEdited(TextEdit::new(id, text).composing(true))
                    } else {
                        Event::TextChanged { id, text }
                    };
                    dispatch_event(shared, event);
                }
                WidgetKind::Select if code == CBN_SELCHANGE => {
                    // Only real user picks land here: CB_SETCURSEL (all
                    // programmatic selection paths) raises no CBN_SELCHANGE.
                    // SAFETY: control is a live combobox.
                    let index = unsafe { SendMessageW(control, CB_GETCURSEL, None, None) }.0;
                    // Told already, when what set it told of it too
                    // (`outside.rs`).
                    let was = (shared.state.borrow().widgets.get(&id.0)).map(|w| w.selection);
                    if index >= 0 && was != Some(index) {
                        note_selection(shared, id);
                        let index = index as usize;
                        dispatch_event(shared, Event::SelectionChanged { id, index });
                    }
                }
                _ => {}
            }
            Some(LRESULT(0))
        }
        WM_NOTIFY => {
            let hdr = lparam.0 as *const NMHDR;
            if hdr.is_null() {
                return None;
            }
            // SAFETY: for WM_NOTIFY, lparam points at a live NMHDR for the
            // duration of the message.
            let (from, code) = unsafe { ((*hdr).hwndFrom, (*hdr).code) };
            if code != UDN_DELTAPOS {
                return None;
            }
            let id = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(from)).copied()?;
                match st.widgets.get(&id.0) {
                    Some(w) if w.kind == WidgetKind::NumberInput => id,
                    _ => return None,
                }
            };
            // SAFETY: the code was checked above, so this NMHDR heads an
            // NMUPDOWN.
            let delta = unsafe { (*(lparam.0 as *const NMUPDOWN)).iDelta };
            if may_change(shared, from) {
                spin_number(shared, id, delta);
            }
            // Nonzero vetoes the position change: the control's parked
            // position never moves — the value lives in `WidgetData.value`.
            Some(LRESULT(1))
        }
        WM_HSCROLL => {
            if lparam.0 == 0 {
                return None; // not from a control
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, min, max, was, step) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                let w = st.widgets.get(&id.0)?;
                if w.kind != WidgetKind::Slider {
                    return None;
                }
                (id, w.min, w.max, w.value, w.slider_step)
            };
            // A slider in a table's cell holds its row while dragged: a
            // native interaction the core cannot see (W6-F, `RowHeld`).
            // A drag that a dialog ends lets go of it.
            const TB_ENDTRACK: u16 = 8;
            let code = loword_w(wparam) as u16;
            if code == TB_ENDTRACK || may_change(shared, control) {
                super::table::slider_scrolled(shared, id, code);
            }
            if !may_change(shared, control) {
                update_trackbar_pos(shared, id);
                return Some(LRESULT(0));
            }
            // SAFETY: control is a live trackbar.
            let tick = unsafe { SendMessageW(control, TBM_GETPOS, None, None) }.0 as f64;
            let value = if max > min {
                min + (tick / SLIDER_TICKS) * (max - min)
            } else {
                min
            };
            if step > 0.0 {
                return Some(stepped_slider(
                    shared,
                    id,
                    wparam.0,
                    (min, max),
                    was,
                    value,
                    step,
                ));
            }
            // Where it was: TB_ENDTRACK follows every change, and what sets
            // the position from outside may tell of it itself (`outside.rs`).
            let ticks = |value| super::widgets::slider_tick(value, min, max);
            if ticks(value) == ticks(was) {
                return Some(LRESULT(0));
            }
            // The stored value must track the drag: a later Range re-send
            // recomputes the tick from it, and the SetProp(Value) echo only
            // arrives when the app binds the value signal back.
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                w.value = value;
            }
            dispatch_event(shared, Event::ValueChanged { id, value });
            Some(LRESULT(0))
        }
        // Labels, checkboxes, dividers and images ask for their text colour
        // and background with WM_CTLCOLORSTATIC, push buttons with
        // WM_CTLCOLORBTN. The background is the parent's (a Surface's fill
        // inside a Surface); the text colour is the label's `TextColor`.
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let control = HWND(lparam.0 as *mut c_void);
            // A log view is a read-only EDIT: it paints as an edit field.
            if super::log_view::is_log(shared, control) {
                let dark = {
                    let st = shared.state.borrow();
                    palette_at(&st, parent).is_dark().then(|| {
                        (
                            st.dark_control_brush,
                            colorref(DARK_TEXT).0,
                            dark_control_colorref().0,
                        )
                    })
                };
                return Some(super::log_view::ctl_color(hdc, dark));
            }
            let (color, brush) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                let w = st.widgets.get(&id.0)?;
                let color = w.color.or_else(|| default_text(Palette::of(&st, w.window)));
                (color, brush_behind(&st, control))
            };
            // SAFETY: hdc is the control's paint DC for this message; the
            // returned brush stays alive while the control paints (system
            // brush, or the parent surface's, deleted only after its
            // children are gone).
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                if let Some(c) = color {
                    SetTextColor(hdc, colorref(c));
                }
            }
            Some(LRESULT(brush.0 as isize))
        }
        // Edits (and a combo box's list) in a dark window: light text on the
        // dark control colour. Otherwise the system's.
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let control = HWND(lparam.0 as *mut c_void);
            if msg == WM_CTLCOLOREDIT && frameless(control) {
                // An editor without a frame lies on its field's chrome and
                // takes its colour, not a patch of its own.
                let st = shared.state.borrow();
                let palette = palette_at(&st, parent);
                let brush = brush_behind(&st, control);
                // SAFETY: hdc is the control's paint DC for this message.
                unsafe {
                    if let Some(text) = default_text(palette) {
                        SetTextColor(hdc, colorref(text));
                    }
                    SetBkColor(hdc, colorref(color_behind(&st, control)));
                }
                return Some(LRESULT(brush.0 as isize));
            }
            let brush = {
                let st = shared.state.borrow();
                if !palette_at(&st, parent).is_dark() {
                    return None;
                }
                st.dark_control_brush
            };
            // SAFETY: hdc is the control's paint DC for this message; the
            // brush lives as long as the session's state.
            unsafe {
                SetTextColor(hdc, colorref(DARK_TEXT));
                SetBkColor(hdc, dark_control_colorref());
            }
            Some(LRESULT(brush.0 as isize))
        }
        _ => None,
    }
}

/// The window property of an editor created without a frame.
const FRAMELESS: PCWSTR = w!("AluminiumFrameless");

/// Record that `edit` was created without a frame. Its style does not say:
/// an EDIT takes `WS_BORDER` off itself and draws the border on its own.
pub(super) fn set_frameless(edit: HWND) {
    // SAFETY: a live window of this thread; only whether there is a value counts, and
    // the system drops the entry with the window.
    let _ = unsafe { SetPropW(edit, FRAMELESS, Some(HANDLE(std::ptr::dangling_mut()))) };
}

/// Whether `edit` was created without a frame ([`set_frameless`]).
pub(super) fn frameless(edit: HWND) -> bool {
    // SAFETY: a plain query on a live window.
    !unsafe { GetPropW(edit, FRAMELESS) }.0.is_null()
}

/// What the user may do to top-level window `hwnd`, if it is one of
/// this session's.
fn top_level_controls(
    shared: &Shared,
    hwnd: HWND,
) -> Option<aluminium_core::protocol::WindowControls> {
    let st = shared.state.borrow();
    let id = st.window_ids.get(&key(hwnd))?;
    st.windows.get(&id.0).map(|w| w.controls)
}

/// Enforce the window's minimum *content* size (plus frame) during resize.
pub(super) fn on_minmax(shared: &Rc<Shared>, hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 == 0 {
        return None;
    }
    let (min_w, min_h, dpi, style, controls, bar) = {
        let st = shared.state.borrow();
        let id = st.window_ids.get(&key(hwnd)).copied()?;
        let w = st.windows.get(&id.0)?;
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
    let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
    let new_dpi = loword_w(wparam).max(1);
    {
        let mut st = shared.state.borrow_mut();
        let old_dpi = st.windows.get(&id.0).map(|w| w.dpi).unwrap_or(96).max(1);
        if let Some(w) = st.windows.get_mut(&id.0) {
            w.dpi = new_dpi;
        }
        // Keep scroll positions stable across the DPI switch.
        for w in st.widgets.values_mut().filter(|w| w.window == id) {
            if let Some(sc) = w.scroll.as_mut() {
                sc.offset_px = (sc.offset_px as i64 * new_dpi as i64 / old_dpi as i64) as i32;
            }
        }
    }
    // Publish the new measurement DPI before anything can lay out: the
    // SetWindowPos below synchronously delivers WM_SIZE, whose
    // WindowResized runs the core's layout, which measures text.
    shared.measure_dpi.set(new_dpi);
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

/// Re-apply every widget frame + font of `window` at its current DPI.
pub(super) fn refresh_window_widgets(shared: &Rc<Shared>, window: WindowId) {
    let ids: Vec<u64> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.window == window)
            .map(|(id, _)| *id)
            .collect()
    };
    for raw_id in ids {
        let id = WidgetId(raw_id);
        let frame = {
            let st = shared.state.borrow();
            match st.widgets.get(&raw_id) {
                Some(w) => w.frame,
                None => continue,
            }
        };
        apply_frame(shared, id, frame);
        apply_font(shared, id);
    }
    // Move everything in one deferred pass (also refreshes scroll metrics
    // and images).
    flush_frames(shared);
}

/// Whether `hwnd` is in the top-level window that is on top at the screen point
/// `(x, y)`: the wheel scrolls nothing in one behind it.
pub(super) fn is_in_window_at((x, y): (i32, i32), hwnd: HWND) -> bool {
    // SAFETY: plain window-manager queries, no messages sent.
    unsafe {
        let root = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
        GetAncestor(hwnd, GA_ROOT) == root
    }
}

/// Wheel messages reach the focused window; when the cursor is over a scroll
/// container that doesn't have focus, route the scroll to it by hit-testing.
/// Only scrolls of the top-level window actually under the cursor are
/// candidates (an occluded window must not scroll invisibly), tried
/// innermost-first so a pinned inner scroll defers to its enclosing one.
pub(super) fn on_top_level_wheel(
    shared: &Rc<Shared>,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // Cursor position in screen coordinates.
    let (px, py) = (signed_x(lparam), signed_y(lparam));
    // SAFETY: plain window-manager queries, no messages sent. WindowFromPoint
    // respects z-order (and skips hidden windows), so the resolved root is
    // the visible top-level window at the cursor; a null/foreign result
    // simply fails the id lookup below.
    let root = unsafe { GetAncestor(WindowFromPoint(POINT { x: px, y: py }), GA_ROOT) };
    let window = shared.state.borrow().window_ids.get(&key(root)).copied()?;
    // A table under the cursor scrolls its own rows (`table/input.rs`): it
    // is inside any scroll view that holds it.
    if let Some(done) = super::table::input::wheel_at(shared, (px, py), wparam, false) {
        return Some(done);
    }
    // So does a cell grid, through its history (`cell_grid/`).
    if let Some(done) = super::cell_grid::wheel_at(shared, (px, py), wparam) {
        return Some(done);
    }
    let scrolls: Vec<(u64, HWND)> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Scroll && w.window == window)
            // Behind a dialog nothing scrolls.
            .filter(|(id, _)| !super::keyboard::behind_modal(&st, WidgetId(**id)))
            .map(|(id, w)| (*id, w.hwnd))
            .collect()
    };
    let mut hits: Vec<(u64, i64)> = Vec::new();
    for (raw_id, hwnd) in scrolls {
        let mut rect = RECT::default();
        // SAFETY: rect is valid; GetWindowRect only reads window-manager
        // state (no messages are sent).
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
            continue;
        }
        if px >= rect.left && px < rect.right && py >= rect.top && py < rect.bottom {
            let area = (rect.right - rect.left) as i64 * (rect.bottom - rect.top) as i64;
            hits.push((raw_id, area));
        }
    }
    // Innermost (smallest) first; nested scroll frames strictly contain each
    // other, so area orders them by depth.
    hits.sort_by_key(|&(_, area)| area);
    let delta = wheel_delta(wparam);
    let lines = wheel_scroll_lines();
    for (raw_id, _) in hits {
        let id = WidgetId(raw_id);
        let Some((offset, line, viewport, max_off)) = snapshot_scroll(shared, id) else {
            continue;
        };
        if max_off <= 0 {
            continue; // nothing to scroll here; try the enclosing scroll
        }
        // "One screen at a time" is reported as u32::MAX lines.
        let (lines, line) = match lines {
            u32::MAX => (1, viewport),
            n => (n, line),
        };
        // Small high-resolution deltas accumulate until they add up to a
        // pixel, rather than being dropped by integer division.
        let change = shared
            .state
            .borrow_mut()
            .widgets
            .get_mut(&raw_id)
            .and_then(|w| w.scroll.as_mut())
            .map_or(0, |sc| sc.wheel.offset_change(delta, lines, line));
        scroll_to(shared, id, offset + change);
        return Some(LRESULT(0));
    }
    None
}

/// Lines to scroll per wheel notch: the user's setting
/// (`SPI_GETWHEELSCROLLLINES`), or `u32::MAX` for a page at a time.
pub(super) fn wheel_scroll_lines() -> u32 {
    let mut lines = DEFAULT_WHEEL_LINES;
    // SAFETY: SPI_GETWHEELSCROLLLINES writes one UINT through the pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some(&mut lines as *mut u32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if ok.is_ok() {
        lines
    } else {
        DEFAULT_WHEEL_LINES
    }
}

/// A trackbar's `WM_HSCROLL` for a slider with a `Step` (the contract's
/// slider rules): the thumb dragged (or sent to an end) goes to the nearest
/// step; a key, the wheel or a click in the channel (one line or page from
/// `was`) goes to the next step that way. The thumb is put on the step and
/// `ValueChanged` is reported only when the value changed.
fn stepped_slider(
    shared: &Rc<Shared>,
    id: WidgetId,
    wparam: usize,
    (min, max): (f64, f64),
    was: f64,
    now: f64,
    step: f64,
) -> LRESULT {
    use aluminium_core::protocol::{next_step, snap_to_step};
    // TB_LINEUP, TB_LINEDOWN, TB_PAGEUP, TB_PAGEDOWN: the increments.
    const INCREMENTS: [u32; 4] = [0, 1, 2, 3];
    let code = (wparam & 0xFFFF) as u32;
    let value = if INCREMENTS.contains(&code) {
        // The trackbar moved by its own line or page, a share of
        // SLIDER_TICKS: by tick, at most one step from where it was.
        let tick_was = super::widgets::slider_tick(was, min, max);
        let tick_now = super::widgets::slider_tick(now, min, max);
        if tick_now == tick_was {
            was
        } else {
            next_step(was, min, max, step, tick_now > tick_was)
        }
    } else {
        // TB_THUMBTRACK, TB_THUMBPOSITION, TB_TOP, TB_BOTTOM, TB_ENDTRACK.
        snap_to_step(now, min, max, step)
    };
    // TB_ENDTRACK follows every change: the value was decided already.
    const TB_ENDTRACK: u32 = 8;
    let value = if code == TB_ENDTRACK { was } else { value };
    if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
        w.value = value;
    }
    // On the step: also while a drag goes on, so the thumb jumps between
    // steps as the pointer moves.
    update_trackbar_pos(shared, id);
    if value != was {
        dispatch_event(shared, Event::ValueChanged { id, value });
    }
    LRESULT(0)
}

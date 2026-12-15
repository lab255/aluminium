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
    Event, NativeParent, Rgba, TextEdit, WidgetId, WidgetKind, WindowId,
};

use super::appearance::{
    dark_control_colorref, default_text, on_setting_change, Palette, DARK_TEXT,
};
use super::dialogs::{dialog_message, show_pending};
use super::dispatch::{dispatch_event, WINDOW_EX_STYLE_TOP_LEVEL, WINDOW_STYLE_TOP_LEVEL};
use super::frames::{apply_frame, flush_frames, scroll_to, snapshot_scroll};
use super::pointer;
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
use crate::logic::{to_pt, to_px};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect, GetSysColorBrush,
    InvalidateRect, SetBkColor, SetBkMode, SetTextColor, COLOR_BTNFACE, HBRUSH, HDC, PAINTSTRUCT,
    TRANSPARENT,
};
use windows::Win32::UI::Controls::{BST_CHECKED, NMHDR, NMUPDOWN, UDN_DELTAPOS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, IsWindowEnabled, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetClientRect, GetParent, GetScrollInfo, GetWindowLongPtrW,
    GetWindowRect, IsChild, IsWindow, PostMessageW, RegisterWindowMessageW, SendMessageW,
    SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW, WindowFromPoint, BM_GETCHECK,
    BM_SETCHECK, BN_CLICKED, CBN_SELCHANGE, CB_GETCURSEL, CB_SETCURSEL, CREATESTRUCTW, EN_CHANGE,
    EN_KILLFOCUS, GA_ROOT, GWLP_USERDATA, HTCLIENT, MINMAXINFO, SB_BOTTOM, SB_LINEDOWN, SB_LINEUP,
    SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT, SCROLLBAR_COMMAND,
    SCROLLINFO, SIF_TRACKPOS, SIZE_MINIMIZED, SPI_GETWHEELSCROLLLINES, SWP_NOACTIVATE,
    SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_DPICHANGED, WM_ENTERMENULOOP, WM_ERASEBKGND, WM_EXITMENULOOP,
    WM_GETMINMAXINFO, WM_GETOBJECT, WM_HSCROLL, WM_KILLFOCUS, WM_MOUSEWHEEL, WM_MOVE, WM_NCCREATE,
    WM_NCDESTROY, WM_NOTIFY, WM_NULL, WM_PAINT, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE,
    WM_SIZE, WM_TIMER, WM_UPDATEUISTATE, WM_VSCROLL,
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
fn wake_message() -> u32 {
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

/// Wake `shared`'s message loop so it notices a stop request. The backend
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
        match handler(&shared, hwnd, msg, wparam, lparam) {
            Some(result) => result,
            // SAFETY: standard forwarding.
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    })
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

/// The brush a container paints behind its controls: the nearest enclosing
/// Surface's (`hwnd` itself included), else the window colour of its
/// top-level window's appearance. Every control
/// inside a Surface, however deep in scrolls and radio groups, then sits on
/// the colour the Surface paints.
fn background_brush(st: &State, hwnd: HWND) -> HBRUSH {
    let mut id = st.widget_ids.get(&key(hwnd)).copied();
    while let Some(w) = id.and_then(|id| st.widgets.get(&id.0)) {
        if w.kind == WidgetKind::Surface && !w.surface_brush.0.is_null() {
            return w.surface_brush;
        }
        id = match w.parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => Some(p),
            _ => None,
        };
    }
    match palette_at(st, hwnd) {
        Palette::Dark => st.dark_face_brush,
        Palette::Light => st.light_face_brush,
        // SAFETY: system brushes are owned by the OS and never deleted.
        Palette::HighContrast => unsafe { GetSysColorBrush(COLOR_BTNFACE) },
    }
}

/// The fill of a painted sibling Surface lying behind child `control` (a
/// form section's backdrop, which is the rows' sibling, not their parent):
/// the first window below it in the z-order that covers its rect. The
/// parent's background is the answer otherwise.
fn brush_below(st: &State, control: HWND) -> Option<HBRUSH> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongPtrW, GWL_STYLE, GW_HWNDNEXT, WS_VISIBLE,
    };
    let mut mine = RECT::default();
    // SAFETY: plain window-manager queries on live windows of this thread.
    unsafe { GetWindowRect(control, &mut mine) }.ok()?;
    let mut next = unsafe { GetWindow(control, GW_HWNDNEXT) }.ok();
    while let Some(hwnd) = next.filter(|h| !h.0.is_null()) {
        let painted = st
            .widget_ids
            .get(&key(hwnd))
            .and_then(|id| st.widgets.get(&id.0))
            .filter(|w| w.kind == WidgetKind::Surface && !w.surface_brush.0.is_null());
        // A hidden surface paints nothing. Its own style bit, not
        // `IsWindowVisible`, which also asks its ancestors.
        // SAFETY: as above.
        let shown = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } & WS_VISIBLE.0 as isize != 0;
        if let Some(w) = painted.filter(|_| shown) {
            let mut r = RECT::default();
            // SAFETY: as above.
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok()
                && r.left <= mine.left
                && r.top <= mine.top
                && r.right >= mine.right
                && r.bottom >= mine.bottom
            {
                return Some(w.surface_brush);
            }
        }
        // SAFETY: as above.
        next = unsafe { GetWindow(hwnd, GW_HWNDNEXT) }.ok();
    }
    None
}

/// The colour `background_brush` paints for `hwnd`.
fn background_color(st: &State, hwnd: HWND) -> Rgba {
    let mut id = st.widget_ids.get(&key(hwnd)).copied();
    while let Some(w) = id.and_then(|id| st.widgets.get(&id.0)) {
        if w.kind == WidgetKind::Surface && !w.surface_brush.0.is_null() {
            if let Some(fill) = w.surface_fill {
                return fill;
            }
        }
        id = match w.parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => Some(p),
            _ => None,
        };
    }
    palette_at(st, hwnd).face()
}

/// The colour behind child window `hwnd`: what its parent paints.
pub(super) fn color_behind(st: &State, hwnd: HWND) -> Rgba {
    // SAFETY: plain window-manager query.
    let parent = unsafe { GetParent(hwnd) }.unwrap_or_default();
    background_color(st, parent)
}

/// The palette of the top-level window holding `hwnd` (or being it).
pub(super) fn palette_at(st: &State, hwnd: HWND) -> Palette {
    // SAFETY: plain window-manager query.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    st.window_ids
        .get(&key(root))
        .map_or(Palette::Light, |w| Palette::of(st, *w))
}

/// Fill a container's client area with its background brush on
/// `WM_ERASEBKGND` (the class brush would always be the window face).
fn erase_with_background(shared: &Rc<Shared>, hwnd: HWND, wparam: WPARAM) -> Option<LRESULT> {
    let (brush, behind) = {
        let st = shared.state.borrow();
        (background_brush(&st, hwnd), background_color(&st, hwnd))
    };
    let hdc = HDC(wparam.0 as *mut c_void);
    let mut rect = RECT::default();
    // SAFETY: hdc is the DC this WM_ERASEBKGND hands over; hwnd is live.
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
        // Children's shadows are drawn by their parent, here.
        if !super::draw::paint_background_with_shadows(shared, hwnd, hdc, &rect, behind) {
            FillRect(hdc, &rect, brush);
        }
    }
    Some(LRESULT(1))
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
    if msg == WM_GETOBJECT
        && (is_heading(shared, hwnd) || super::uia_provider::is_range(shared, hwnd))
    {
        if let Some(result) = super::uia_provider::get_object(shared, hwnd, wparam, lparam) {
            return Some(result);
        }
    }
    if msg == WM_GETOBJECT && clickable() {
        return surface_acc::get_object(shared, hwnd, wparam, lparam);
    }
    if msg == super::uia_provider::set_value_message() {
        // A themed slider's UIA SetValue (`uia_provider.rs`).
        if usable(hwnd) {
            super::uia_provider::press_value(shared, hwnd, f64::from_bits(wparam.0 as u64));
        }
        return Some(LRESULT(0));
    }
    if msg == surface_acc::invoke_message() {
        // The default action of a clickable surface's accessible object
        // (UIA Invoke): one Clicked, if it can still be pressed.
        let id = shared.state.borrow().widget_ids.get(&key(hwnd)).copied();
        if let (Some(id), true, true) = (id, clickable(), usable(hwnd)) {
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
            None
        }
        // WM_PAINT fills the whole client area, so erasing first would only
        // paint it twice (flicker).
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_PAINT => {
            paint_surface(shared, hwnd);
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

/// GDI fallback for Surface: a solid fill plus an inset border. Corner
/// radius and materials are not drawn (`Capabilities` says so).
fn paint_surface(shared: &Rc<Shared>, hwnd: HWND) {
    if paint_with_d2d(shared, hwnd) {
        return;
    }
    let (fill, border, width, dpi, palette) = {
        let st = shared.state.borrow();
        let palette = palette_at(&st, hwnd);
        let face = palette.face();
        let behind = color_behind(&st, hwnd);
        let (fill, border, width, dpi) = st
            .widget_ids
            .get(&key(hwnd))
            .and_then(|id| st.widgets.get(&id.0))
            .map(|w| {
                let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
                (w.surface_fill, w.border_color, w.border_width, dpi)
            })
            .unwrap_or((None, None, 0.0, 96));
        // GDI has no alpha: a translucent fill is composited over what the
        // parent paints, and a translucent border (a kit's hairline
        // separator) over the fill, as Direct2D would blend them.
        let fill = fill.map_or(face, |f| super::widgets::composite(f, behind));
        let border = super::widgets::composite(
            border.unwrap_or(aluminium_core::protocol::Rgba::rgb(128, 128, 128)),
            fill,
        );
        (fill, border, width, dpi, palette)
    };
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: hwnd is live and this is its WM_PAINT; every GDI object
    // created here is deleted here.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut paint);
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        let bg = CreateSolidBrush(colorref(fill));
        FillRect(hdc, &rect, bg);
        let _ = DeleteObject(bg.into());
        if width > 0.0 {
            let brush = CreateSolidBrush(colorref(border));
            for _ in 0..to_px(width, dpi).max(1) {
                FrameRect(hdc, &rect, brush);
                rect.left += 1;
                rect.top += 1;
                rect.right -= 1;
                rect.bottom -= 1;
            }
            let _ = DeleteObject(brush.into());
        }
        if GetFocus() == hwnd && focus_cues_shown(hwnd) {
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            super::draw::paint_focus_visual(
                shared,
                hdc,
                &client,
                palette,
                aluminium_core::protocol::CornerRadii::default(),
                dpi,
            );
        }
        let _ = EndPaint(hwnd, &paint);
    }
}

/// Paint a rounded surface, a shape, or a surface whose children cast
/// shadows, with Direct2D (`draw.rs`); false leaves it to GDI.
fn paint_with_d2d(shared: &Rc<Shared>, hwnd: HWND) -> bool {
    enum Job {
        Surface(super::draw::SurfacePaint),
        Shape {
            behind: Rgba,
            path: Option<aluminium_core::protocol::ShapePath>,
            fill: Option<Rgba>,
            stroke: Option<(
                Rgba,
                f32,
                aluminium_core::protocol::LineCap,
                aluminium_core::protocol::LineJoin,
            )>,
            opacity: f32,
        },
    }
    let has_shadows = !super::draw::child_shadows(shared, hwnd).is_empty();
    let (job, palette) = {
        let st = shared.state.borrow();
        let Some(w) = st
            .widget_ids
            .get(&key(hwnd))
            .and_then(|id| st.widgets.get(&id.0))
        else {
            return false;
        };
        if !super::draw::paints_with_d2d(w) && !has_shadows {
            return false;
        }
        let palette = super::appearance::Palette::of(&st, w.window);
        let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let behind = color_behind(&st, hwnd);
        let job = match w.shape.as_deref() {
            Some(shape) => Job::Shape {
                behind,
                path: shape.path.clone(),
                fill: shape.fill.map(|c| super::appearance::resolve(c, palette)),
                stroke: super::draw::stroke_px(shape.stroke, palette, dpi),
                opacity: w.opacity,
            },
            None => Job::Surface(super::draw::SurfacePaint {
                behind,
                fill: w.surface_fill.unwrap_or(palette.face()),
                border: (w.border_width > 0.0).then(|| {
                    (
                        w.border_color.unwrap_or(Rgba::rgb(128, 128, 128)),
                        (w.border_width * dpi as f32 / 96.0).max(1.0),
                    )
                }),
                radii: w.radii,
                dpi,
            }),
        };
        (job, palette)
    };
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: hwnd is live and this is its WM_PAINT.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut paint);
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        let painted = match &job {
            Job::Surface(p) => super::draw::paint_rounded_surface(shared, hwnd, hdc, &rect, p),
            Job::Shape {
                behind,
                path,
                fill,
                stroke,
                opacity,
            } => super::draw::paint_shape(
                shared,
                hdc,
                &rect,
                *behind,
                path.as_ref(),
                *fill,
                *stroke,
                *opacity,
            ),
        };
        if let (true, Job::Surface(p)) = (painted, &job) {
            if GetFocus() == hwnd && focus_cues_shown(hwnd) {
                super::draw::paint_focus_visual(shared, hdc, &rect, palette, p.radii, p.dpi);
            }
        }
        let _ = EndPaint(hwnd, &paint);
        if !painted {
            // Direct2D failed: GDI paints the next time round.
            return false;
        }
    }
    true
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

/// `control` reported a press or a choice that is refused ([`usable`]): it
/// shows what it showed before.
fn refuse_change(shared: &Shared, control: HWND, id: WidgetId, kind: WidgetKind) {
    // SAFETY: plain messages to a live control, neither of which raises a
    // notification.
    unsafe {
        match kind {
            // It flipped itself before it reported.
            WidgetKind::Checkbox | WidgetKind::Switch => {
                let checked = SendMessageW(control, BM_GETCHECK, None, None).0 as usize;
                let other = usize::from(checked != BST_CHECKED.0 as usize);
                SendMessageW(control, BM_SETCHECK, Some(WPARAM(other)), None);
            }
            WidgetKind::Select => {
                let state = shared.state.borrow();
                let shown = state.widgets.get(&id.0).map_or(-1, |w| w.selection);
                drop(state);
                SendMessageW(control, CB_SETCURSEL, Some(WPARAM(shown as usize)), None);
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
            if !usable(control) {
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
            check_radio_rows(&buttons, index);
            dispatch_event(shared, Event::SelectionChanged { id, index });
            Some(LRESULT(0))
        }
        WM_ERASEBKGND => erase_with_background(shared, hwnd, wparam),
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            // Radio rows draw their label over the container's background.
            let hdc = HDC(wparam.0 as *mut c_void);
            let (brush, text) = {
                let st = shared.state.borrow();
                (
                    background_brush(&st, hwnd),
                    default_text(palette_at(&st, hwnd)),
                )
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
    let broadcast = shared.state.borrow().broadcast_hwnd;
    if hwnd == broadcast {
        if let Some(result) = super::lifecycle::broadcast_message(shared, msg, wparam) {
            return Some(result);
        }
    }
    // A custom title band's frame, hit tests and caption buttons.
    if let Some(result) = super::chrome::handle(shared, hwnd, msg, wparam, lparam) {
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
        WM_ENTERMENULOOP if wparam.0 == 0 => {
            super::menus::bar_opened(shared, hwnd);
            None
        }
        WM_EXITMENULOOP => {
            super::menus::bar_closed(shared, hwnd);
            None
        }
        // The cursor of the widget under the pointer, passed up by the
        // default procedure of each window from it to here.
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
            None
        }
        WM_MOVE => {
            // Web views in the window learn their new screen position.
            super::web_view::moved(shared, hwnd);
            None
        }
        WM_CLOSE => {
            let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
            // The core decides whether the window actually closes; do NOT
            // let DefWindowProcW destroy it. Under an alert it is not asked:
            // the close button is as blocked as the rest of the window.
            if usable(hwnd) {
                dispatch_event(shared, Event::WindowCloseRequested { window: id });
            }
            Some(LRESULT(0))
        }
        WM_SIZE => {
            if wparam.0 as u32 == SIZE_MINIMIZED {
                return Some(LRESULT(0));
            }
            let (id, dpi) = {
                let st = shared.state.borrow();
                let id = st.window_ids.get(&key(hwnd)).copied()?;
                (id, st.windows.get(&id.0).map(|w| w.dpi).unwrap_or(96))
            };
            dispatch_event(
                shared,
                Event::WindowResized {
                    window: id,
                    width: to_pt(loword_l(lparam), dpi),
                    height: to_pt(hiword_l(lparam), dpi),
                },
            );
            // Maximising or restoring moves a custom title band's frame.
            super::chrome::refresh(shared, hwnd);
            Some(LRESULT(0))
        }
        WM_ACTIVATE => on_activate(shared, hwnd, wparam),
        WM_SETFOCUS => on_set_focus(shared, hwnd),
        WM_GETMINMAXINFO => on_minmax(shared, hwnd, lparam),
        WM_DPICHANGED => on_dpi_changed(shared, hwnd, wparam, lparam),
        WM_MOUSEWHEEL => on_top_level_wheel(shared, wparam, lparam),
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

/// Remember the focused control when the window is deactivated, and give
/// it focus back on reactivation (what dialogs do; the default procedure
/// would focus the window itself and lose the user's place).
fn on_activate(shared: &Rc<Shared>, hwnd: HWND, wparam: WPARAM) -> Option<LRESULT> {
    let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
    if loword_w(wparam) == WA_INACTIVE {
        super::pointer::window_deactivated(shared, hwnd);
        // SAFETY: plain query.
        let focus = unsafe { GetFocus() };
        if is_live_child(hwnd, focus) {
            if let Some(w) = shared.state.borrow_mut().windows.get_mut(&id.0) {
                w.last_focus = focus;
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
    if is_live_child(hwnd, saved) {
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
            if [BN_CLICKED, CBN_SELCHANGE].contains(&code) && !usable(control) {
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
                    // the `number_edit_proc` subclass).
                    commit_number_edit(shared, id);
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
                    if index >= 0 {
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
            if usable(from) {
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
            let (id, min, max) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                let w = st.widgets.get(&id.0)?;
                if w.kind != WidgetKind::Slider {
                    return None;
                }
                (id, w.min, w.max)
            };
            if !usable(control) {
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
                let brush =
                    brush_below(&st, control).unwrap_or_else(|| background_brush(&st, parent));
                (color, brush)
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

/// Enforce the window's minimum *content* size (plus frame) during resize.
pub(super) fn on_minmax(shared: &Rc<Shared>, hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 == 0 {
        return None;
    }
    let (min_w, min_h, dpi, style) = {
        let st = shared.state.borrow();
        let id = st.window_ids.get(&key(hwnd)).copied()?;
        let w = st.windows.get(&id.0)?;
        (w.min_width, w.min_height, w.dpi, w.style)
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: to_px(min_w, dpi),
        bottom: to_px(min_h, dpi),
    };
    super::chrome::adjust_window_rect(
        &mut rect,
        style,
        // A menu bar takes height from the frame, not the content.
        // SAFETY: plain query on a live window.
        !unsafe { windows::Win32::UI::WindowsAndMessaging::GetMenu(hwnd) }.is_invalid(),
        WINDOW_STYLE_TOP_LEVEL,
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
    let scrolls: Vec<(u64, HWND)> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Scroll && w.window == window)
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
fn wheel_scroll_lines() -> u32 {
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

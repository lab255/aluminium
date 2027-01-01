//! The window that holds a web view's page; what the page may do and when it
//! starts is `web_view.rs`.
//!
//! * **Focus.** A web view takes keyboard focus like a control: focusing
//!   the host moves focus into the page (`MoveFocus`), web content keeps
//!   it (the focus reporter treats a web view as focusable), and tabbing
//!   out of the page continues to the window's next or previous tab stop.

use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::WidgetId;

use super::procs::{guarded, panicked};
use super::web_view::timer;
use super::Win32Content;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetClientRect, GetWindowLongPtrW, IsChild, RegisterClassW,
    SetWindowLongPtrW, CREATESTRUCTW, GA_ROOT, GWLP_USERDATA, WINDOW_STYLE, WM_GETOBJECT, WM_MOVE,
    WM_NCCREATE, WM_NCDESTROY, WM_SETFOCUS, WM_SHOWWINDOW, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CHILD,
    WS_CLIPCHILDREN, WS_TABSTOP, WS_VISIBLE,
};

/// The host window's class.
pub(super) const HOST_CLASS: PCWSTR = w!("AluminiumWebView");

/// The window style of a web view's host.
pub(super) fn style() -> WINDOW_STYLE {
    WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_TABSTOP
}

/// Register the host class (once per process). Returns false if it could
/// not be registered.
pub(super) fn register_class(hinstance: windows::Win32::Foundation::HINSTANCE) -> bool {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_proc),
            hInstance: hinstance,
            lpszClassName: HOST_CLASS,
            ..Default::default()
        };
        // SAFETY: wc is fully initialized and outlives the call.
        unsafe { RegisterClassW(&wc) != 0 || GetLastError().0 == 1410 } // ERROR_CLASS_ALREADY_EXISTS
    })
}

unsafe extern "system" fn host_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            return guarded(None, || {
                // SAFETY: lparam is this creation's CREATESTRUCTW; its
                // create params are the Rc handed over by `create_widget`.
                unsafe {
                    let cs = &*(lparam.0 as *const CREATESTRUCTW);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            });
        }
        WM_NCDESTROY => {
            return guarded(None, || {
                // UIA may hold the web-area provider.
                super::window::disconnect(hwnd);
                // SAFETY: releases the reference stashed in WM_NCCREATE.
                unsafe {
                    let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    if raw != 0 {
                        drop(Rc::from_raw(raw as *const Win32Content));
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            });
        }
        _ => {}
    }
    // SAFETY: the stashed pointer is live until WM_NCDESTROY; bump the
    // count so it survives this message.
    let shared = unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Win32Content;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        Rc::increment_strong_count(raw);
        Rc::from_raw(raw)
    };
    guarded(Some(&shared), || {
        if !panicked(&shared) {
            match msg {
                WM_SIZE => fit(&shared, hwnd),
                WM_MOVE => moved(&shared, hwnd),
                WM_SHOWWINDOW => show(&shared, hwnd, wparam.0 != 0),
                WM_SETFOCUS => focus_page(&shared, hwnd),
                WM_TIMER => timer(&shared, hwnd, wparam.0),
                WM_GETOBJECT => {
                    if let Some(result) =
                        super::uia_provider::get_web_area_object(&shared, hwnd, wparam, lparam)
                    {
                        return result;
                    }
                }
                _ => {}
            }
        }
        // SAFETY: default handling for our own window.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    })
}

fn controller_of(shared: &Win32Content, host: HWND) -> Option<ICoreWebView2Controller> {
    let web = shared.web.try_borrow().ok()?;
    web.views
        .values()
        .find(|v| v.host == host)
        .and_then(|v| v.controller.clone())
}

/// Keep the page at the host's client size.
pub(super) fn fit(shared: &Win32Content, host: HWND) {
    if let Some(controller) = controller_of(shared, host) {
        let mut rect = RECT::default();
        // SAFETY: plain query; the controller belongs to this thread.
        unsafe {
            let _ = GetClientRect(host, &mut rect);
            let _ = controller.SetBounds(rect);
        }
    }
}

/// `moved` (a top-level window, or a web view's host) changed position:
/// every web view at or under it is told, as WebView2 requires, so its
/// accessibility bounds and dialogs follow (`NotifyParentWindowPosition-
/// Changed`).
pub(super) fn moved(shared: &Win32Content, moved: HWND) {
    let controllers: Vec<(u64, ICoreWebView2Controller)> = {
        let Ok(web) = shared.web.try_borrow() else {
            return;
        };
        web.views
            .iter()
            .filter(|(_, v)| {
                // SAFETY: plain window-manager queries on live windows.
                v.host == moved || unsafe { IsChild(moved, v.host) }.as_bool()
            })
            .filter_map(|(&id, v)| Some((id, v.controller.clone()?)))
            .collect()
    };
    for (id, controller) in controllers {
        // Counted only when the call itself succeeds, so the test driver
        // sees the call WebView2 received, not the intent to make it.
        if notify_parent_moved(&controller) {
            if let Ok(mut web) = shared.web.try_borrow_mut() {
                if let Some(v) = web.views.get_mut(&id) {
                    v.position_notices += 1;
                }
            }
        }
    }
}

/// Tell `controller` its parent window moved; whether WebView2 took it.
fn notify_parent_moved(controller: &ICoreWebView2Controller) -> bool {
    // SAFETY: a controller of this thread.
    unsafe { controller.NotifyParentWindowPositionChanged() }.is_ok()
}

fn show(shared: &Win32Content, host: HWND, visible: bool) {
    if let Some(controller) = controller_of(shared, host) {
        // SAFETY: a controller of this thread.
        let _ = unsafe { controller.SetIsVisible(visible) };
    }
}

/// The host got focus: hand it to the page.
fn focus_page(shared: &Win32Content, host: HWND) {
    if !super::set_aside::in_reach(shared, host) {
        // Behind a dialog the host loses the focus again (`set_aside.rs`),
        // which the page would take after that.
        return;
    }
    match controller_of(shared, host) {
        Some(controller) => {
            // SAFETY: a controller of this thread.
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
        None => {
            if let Ok(mut web) = shared.web.try_borrow_mut() {
                if let Some(v) = web.views.values_mut().find(|v| v.host == host) {
                    v.focus_wanted = true;
                }
            }
        }
    }
}

/// The create params for a host window (an `Rc<Win32Content>` released in its
/// `WM_NCDESTROY`).
pub(super) fn create_params(shared: &Rc<Win32Content>) -> *const c_void {
    Rc::into_raw(shared.clone()) as *const c_void
}

pub(super) fn move_focus_requested(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    args: ICoreWebView2MoveFocusRequestedEventArgs,
) {
    let mut reason = COREWEBVIEW2_MOVE_FOCUS_REASON::default();
    // SAFETY: an out-parameter of a live event's arguments.
    let _ = unsafe { args.Reason(&mut reason) };
    let previous = reason == COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS;
    if reason != COREWEBVIEW2_MOVE_FOCUS_REASON_NEXT && !previous {
        return;
    }
    let Some(host) = shared.web.borrow().views.get(&id.0).map(|v| v.host) else {
        return;
    };
    // SAFETY: plain window-manager calls on live windows of this thread;
    // the next tab stop is the one Tab would go to.
    unsafe {
        let root = GetAncestor(host, GA_ROOT);
        if let Some(next) = super::widget_keys::next_stop(shared, root, host, previous) {
            let _ = args.SetHandled(true);
            let _ = SetFocus(Some(next));
        }
    }
}

pub(super) fn got_focus(shared: &Rc<Win32Content>, id: WidgetId) {
    shared.shell.page_focused();
    focus_changed(shared, id);
}

pub(super) fn focus_changed(shared: &Rc<Win32Content>, _id: WidgetId) {
    shared.shell.deliver_queued();
}

/// `NotifyParentWindowPositionChanged` calls for widget `id` so far.
pub(super) fn position_notices(shared: &Win32Content, id: WidgetId) -> Option<usize> {
    shared
        .web
        .borrow()
        .views
        .get(&id.0)
        .map(|v| v.position_notices)
}

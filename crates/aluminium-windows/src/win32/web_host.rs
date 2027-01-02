//! Where Win32 shows a web view's page ([`PageHost`]; the rules are
//! `web_view.rs`).
//!
//! * **Hosting.** The widget's window is a plain host of its own class; the
//!   WebView2 controller is created inside it and kept at its client size, so
//!   frames, sibling order and `Hidden` work as for any widget.
//! * **Focus.** A web view takes keyboard focus like a control: focusing
//!   the host moves focus into the page (`MoveFocus`), web content keeps
//!   it (the focus reporter treats a web view as focusable), and tabbing
//!   out of the page continues to the window's next or previous tab stop.
//! * **Keys.** The app's commands work while a page has the focus: a key
//!   that may be one comes here before the page gets it ([`key`]).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use aluminium_core::protocol::{Key, Modifiers, WidgetId};

use super::line::{Shell, Stroke};
use super::procs::{guarded, panicked};
use super::web_view::{self, hosts, Answered, Controller, PageHost, WebViews};
use super::Win32Content;
use crate::logic::next_part;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    FocusChangedEventHandler, MoveFocusRequestedEventHandler,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, E_POINTER, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetClientRect, GetWindowLongPtrW, IsChild, IsWindowVisible,
    KillTimer, PostMessageW, RegisterClassW, SetTimer, SetWindowLongPtrW, CREATESTRUCTW, GA_ROOT,
    GWLP_USERDATA, MSG, SC_CLOSE, WINDOW_STYLE, WM_GETOBJECT, WM_KEYDOWN, WM_MOVE, WM_NCCREATE,
    WM_NCDESTROY, WM_SETFOCUS, WM_SHOWWINDOW, WM_SIZE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_TIMER,
    WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_TABSTOP, WS_VISIBLE,
};

/// The host window's class.
pub(super) const HOST_CLASS: PCWSTR = w!("AluminiumWebView");

/// The window that shows a web view.
pub(super) struct HostWindow {
    hwnd: HWND,
    /// The app asked for focus before the controller existed.
    focus_wanted: Cell<bool>,
    /// `NotifyParentWindowPositionChanged` calls WebView2 accepted, for
    /// the test driver.
    position_notices: Cell<usize>,
}

/// The host window `hwnd` of web view `id` exists.
pub(super) fn created(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND) {
    let host = Rc::new(HostWindow {
        hwnd,
        focus_wanted: Cell::new(false),
        position_notices: Cell::new(0),
    });
    web_view::created(shared, id, host);
}

impl Controller for ICoreWebView2Controller {
    fn webview(&self) -> windows::core::Result<ICoreWebView2> {
        // SAFETY: a controller of this thread.
        unsafe { self.CoreWebView2() }
    }

    fn show(&self, on: bool) {
        // SAFETY: a controller of this thread.
        let _ = unsafe { self.SetIsVisible(on) };
    }

    fn close(&self) {
        // SAFETY: a controller of this thread (its browser may be gone).
        let _ = unsafe { self.Close() };
    }
}

impl PageHost for Win32Content {
    type Env = ICoreWebView2Environment;
    type Controller = ICoreWebView2Controller;
    type Host = Rc<HostWindow>;

    fn web(&self) -> &RefCell<WebViews<Self>> {
        &self.web
    }

    fn shell(&self) -> &Shell {
        &self.shell
    }

    fn start_environment(self: &Rc<Self>, done: Answered<Self::Env>) -> windows::core::Result<()> {
        // WebView2 needs a single-threaded apartment on this thread.
        super::util::session_com(&self.kit);
        let mut done = Some(done);
        let handler =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
                if let Some(done) = done.take() {
                    done(result.and(env.ok_or_else(|| E_POINTER.into())));
                }
                Ok(())
            }));
        let folder = web_view::user_data_folder();
        let options: ICoreWebView2EnvironmentOptions =
            CoreWebView2EnvironmentOptions::default().into();
        // SAFETY: the folder string outlives the call (WebView2 copies it).
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(folder.as_ptr()),
                &options,
                &handler,
            )
        }
    }

    fn make_controller(
        self: &Rc<Self>,
        env: &Self::Env,
        _id: WidgetId,
        host: &Self::Host,
        done: Answered<Self::Controller>,
    ) -> windows::core::Result<()> {
        let mut done = Some(done);
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                if let Some(done) = done.take() {
                    done(result.and(controller.ok_or_else(|| E_POINTER.into())));
                }
                Ok(())
            },
        ));
        // SAFETY: host is a live window of this thread.
        unsafe { env.CreateCoreWebView2Controller(host.hwnd, &handler) }
    }

    fn adopt(self: &Rc<Self>, id: WidgetId, host: &Self::Host, controller: &Self::Controller) {
        let weak = Rc::downgrade(self);
        let mut token = 0i64;
        // SAFETY (block): COM calls on objects of this thread; the handlers
        // are 'static closures holding only a weak session reference.
        unsafe {
            let _ = controller.add_MoveFocusRequested(
                &MoveFocusRequestedEventHandler::create(web_view::handler(
                    &weak,
                    id,
                    move_focus_requested,
                )),
                &mut token,
            );
            // Focus moving in or out of the page happens in the browser
            // process: report it now rather than at the next message.
            let _ = controller.add_GotFocus(
                &FocusChangedEventHandler::create(web_view::bare_handler(&weak, id, got_focus)),
                &mut token,
            );
            let _ = controller.add_LostFocus(
                &FocusChangedEventHandler::create(web_view::bare_handler(&weak, id, lost_focus)),
                &mut token,
            );
            let _ = controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(web_view::handler(&weak, id, key)),
                &mut token,
            );
            let mut rect = RECT::default();
            let _ = GetClientRect(host.hwnd, &mut rect);
            let _ = controller.SetBounds(rect);
            let _ = controller.SetIsVisible(IsWindowVisible(host.hwnd).as_bool());
        }
    }

    fn attached(self: &Rc<Self>, _id: WidgetId, host: &Self::Host, controller: &Self::Controller) {
        // Unless the focus has moved on since, or a dialog came over it.
        // SAFETY: a plain query.
        if host.focus_wanted.take() && unsafe { GetFocus() } == host.hwnd {
            // SAFETY: a controller of this thread.
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    fn alarm(
        self: &Rc<Self>,
        _id: WidgetId,
        host: &Self::Host,
        timer: usize,
        after: Option<Duration>,
    ) -> bool {
        let hwnd = Some(host.hwnd);
        // SAFETY: timers of a live window of this thread.
        unsafe {
            match after {
                Some(after) => SetTimer(hwnd, timer, (after.as_millis() as u32).max(1), None) != 0,
                None => KillTimer(hwnd, timer).is_ok(),
            }
        }
    }
}

/// A timer of the host `hwnd` ran out.
fn timer(shared: &Rc<Win32Content>, hwnd: HWND, timer: usize) {
    if !web_view::TIMERS.contains(&timer) {
        return;
    }
    // SAFETY: a timer of this live window.
    let _ = unsafe { KillTimer(Some(hwnd), timer) };
    let found = hosts(shared).into_iter().find(|h| h.1.hwnd == hwnd);
    if let Some((id, ..)) = found {
        web_view::rang(shared, id, timer);
    }
}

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

fn controller_of(shared: &Rc<Win32Content>, host: HWND) -> Option<ICoreWebView2Controller> {
    let mut all = hosts(shared).into_iter();
    all.find(|h| h.1.hwnd == host)?.2
}

/// Keep the page at the host's client size.
fn fit(shared: &Rc<Win32Content>, host: HWND) {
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
pub(super) fn moved(shared: &Rc<Win32Content>, moved: HWND) {
    for (_, host, controller) in hosts(shared) {
        // SAFETY: a plain window-manager query on live windows.
        let under = host.hwnd == moved || unsafe { IsChild(moved, host.hwnd) }.as_bool();
        // Counted only when the call itself succeeds, so the test driver
        // sees the call WebView2 received, not the intent to make it.
        if under && controller.is_some_and(|controller| notify_parent_moved(&controller)) {
            host.position_notices.set(host.position_notices.get() + 1);
        }
    }
}

/// `NotifyParentWindowPositionChanged` calls for widget `id` so far.
pub(super) fn position_notices(shared: &Rc<Win32Content>, id: WidgetId) -> Option<usize> {
    let found = hosts(shared).into_iter().find(|h| h.0 == id);
    found.map(|(_, host, _)| host.position_notices.get())
}

/// Tell `controller` its parent window moved; whether WebView2 took it.
fn notify_parent_moved(controller: &ICoreWebView2Controller) -> bool {
    // SAFETY: a controller of this thread.
    unsafe { controller.NotifyParentWindowPositionChanged() }.is_ok()
}

fn show(shared: &Rc<Win32Content>, host: HWND, visible: bool) {
    if let Some(controller) = controller_of(shared, host) {
        // SAFETY: a controller of this thread.
        let _ = unsafe { controller.SetIsVisible(visible) };
    }
}

/// The host got focus: hand it to the page.
fn focus_page(shared: &Rc<Win32Content>, host: HWND) {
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
            let found = hosts(shared).into_iter().find(|h| h.1.hwnd == host);
            if let Some((_, host, _)) = found {
                host.focus_wanted.set(true);
            }
        }
    }
}

/// The create params for a host window (an `Rc<Win32Content>` released in its
/// `WM_NCDESTROY`).
pub(super) fn create_params(shared: &Rc<Win32Content>) -> *const c_void {
    Rc::into_raw(shared.clone()) as *const c_void
}

fn move_focus_requested(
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
    if let Some(next) = beside(shared, id, previous) {
        // SAFETY: a live event's arguments.
        let _ = unsafe { args.SetHandled(true) };
        super::widget_keys::go_to(shared, next, previous);
    }
}

/// The stop that Tab goes to from the web view `id`, or Shift+Tab (`previous`).
fn beside(shared: &Rc<Win32Content>, id: WidgetId, previous: bool) -> Option<HWND> {
    let (_, host, _) = hosts(shared).into_iter().find(|h| h.0 == id)?;
    // SAFETY: a plain query on a live window of this thread.
    let root = unsafe { GetAncestor(host.hwnd, GA_ROOT) };
    super::widget_keys::next_stop(shared, root, host.hwnd, previous)
}

/// Alt+F4, which the window of the page of `id` gets, as from any control. Left
/// to the page, it would close nothing if that cancels it.
fn closes(shared: &Rc<Win32Content>, id: WidgetId, key: Key, modifiers: Modifiers) -> bool {
    let host = hosts(shared).into_iter().find(|h| h.0 == id);
    let Some((_, host, _)) = host.filter(|_| key == Key::F(4) && modifiers == Modifiers::ALT)
    else {
        return false;
    };
    // SAFETY: a plain query, and a message to a live window of this thread.
    unsafe {
        let root = GetAncestor(host.hwnd, GA_ROOT);
        let close = WPARAM(SC_CLOSE as usize);
        PostMessageW(Some(root), WM_SYSCOMMAND, close, LPARAM(0)).is_ok()
    }
}

/// The turn of a key for the page of `id` that is for nothing else
/// ([`Shell::page_key`](super::line::Shell::page_key)): F6 leaves it.
pub(super) fn untaken(shared: &Rc<Win32Content>, id: WidgetId, key: Key, modifiers: Modifiers) {
    let Some(back) = next_part(key, modifiers) else {
        return;
    };
    if let Some(next) = beside(shared, id, back) {
        super::cues::show(next);
        super::widget_keys::go_to(shared, next, back);
    }
}

fn got_focus(shared: &Rc<Win32Content>, id: WidgetId) {
    shared.shell.page_focused();
    lost_focus(shared, id);
}

fn lost_focus(shared: &Rc<Win32Content>, _id: WidgetId) {
    shared.shell.deliver_queued();
}

/// A key is about to go to the page of `id`: one pressed with Ctrl or Alt, one
/// that types nothing, or Escape. WebView2 tells of no other. The browser waits
/// for the answer.
fn key(shared: &Rc<Win32Content>, id: WidgetId, args: ICoreWebView2AcceleratorKeyPressedEventArgs) {
    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
    let mut number = 0u32;
    let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
    // SAFETY: out-parameters of a live event's arguments.
    let read = unsafe {
        args.KeyEventKind(&mut kind)
            .and(args.VirtualKey(&mut number))
            .and(args.PhysicalKeyStatus(&mut status))
    };
    let stroke = Stroke {
        key: VIRTUAL_KEY(number as u16),
        repeated: status.WasKeyDown.as_bool(),
    };
    let message = match kind {
        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN => WM_KEYDOWN,
        COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN => WM_SYSKEYDOWN,
        _ => return,
    };
    let pressed = shared.shell.pressed_key(&MSG {
        message,
        wParam: WPARAM(number as usize),
        ..Default::default()
    });
    let window = {
        let st = shared.try_state();
        st.ok().and_then(|st| Some(st.widgets.get(&id.0)?.window))
    };
    if let (Ok(()), Some((key, modifiers)), Some(window)) = (read, pressed, window) {
        let leaves =
            next_part(key, modifiers).is_some_and(|back| beside(shared, id, back).is_some());
        let apps = !web_view::is_pages(&**shared, id, key, modifiers)
            && (shared.shell).page_key(window, id, (key, modifiers), stroke, leaves);
        if apps || closes(shared, id, key, modifiers) {
            // SAFETY: as above.
            let _ = unsafe { args.SetHandled(true) };
        }
    }
}

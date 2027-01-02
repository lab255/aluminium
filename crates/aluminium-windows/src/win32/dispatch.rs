//! Event dispatch and batch application: serializes
//! `UiCore::handle_event` and translates each `Mutation` into Win32 calls.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{
    ActivationPolicy, Event, ModalToolbar, Mutation, Size, WindowActivation, WindowAppearance,
    WindowBackground, WindowControls, WindowId, WindowPlacement, WindowStyle,
};
use aluminium_core::AluError;

use super::appearance::{apply_backdrop, update_window};
use super::batch::apply_batch;
use super::cues::KeyPress;
use super::focus::{
    apply_focus_request, apply_window_focus_requests, bring_to_front, next_focus_event,
};
use super::line::{Content, Place, Turn};
use super::modals::Began;
use super::palette::Palette;
use super::procs::wake_loop;
use super::state::{Shared, WindowData};
use super::util::{key, wide};
use super::{menus, ALU_WINDOW_CLASS};
use crate::logic::to_px;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LRESULT, RECT};
use windows::Win32::Graphics::Gdi::UpdateWindow;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EnableMenuItem, GetClientRect, GetForegroundWindow,
    GetSystemMenu, GetWindowRect, GetWindowThreadProcessId, KillTimer, SetWindowPos, ShowWindow,
    CW_USEDEFAULT, MF_BYCOMMAND, MF_GRAYED, SC_CLOSE, SHOW_WINDOW_CMD, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, SW_SHOWNA, WINDOW_EX_STYLE,
    WINDOW_STYLE, WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_OVERLAPPEDWINDOW, WS_THICKFRAME,
};

// ---------------------------------------------------------------------------
// Event dispatch
// ---------------------------------------------------------------------------

/// Queue `event` and deliver it (plus anything else queued) unless a
/// dispatch is already in progress, in which case the outer `pump` loop
/// picks it up. This keeps `UiCore::handle_event` non-reentrant even when
/// applying a batch raises synchronous window messages.
pub(super) fn dispatch_event(shared: &Rc<Shared>, event: Event) {
    if shared.quit.get() {
        return;
    }
    push(shared, event);
    pump(shared);
}

/// Put `event` in the queue, and no more.
pub(super) fn push(shared: &Shared, event: Event) {
    shared.untold.borrow_mut().queued(&event);
    let queued = Queued::Event(Began::now(shared), event);
    shared.pending.borrow_mut().push_back(queued);
}

/// What waits in the queue.
pub(super) enum Queued {
    Event(Began, Event),
    /// The user asks for a menu, and whether by the keyboard.
    Menu(Began, Event, bool),
    /// A key, with what is left to do for it ([`Shell::emit_key`](super::line::Shell::emit_key)).
    Key(super::keyboard::Waiting),
}

/// Queue a key that the content has marked as used, to return at once.
pub(super) fn queue_key(shared: &Shared, key: super::keyboard::Waiting) {
    if shared.quit.get() {
        return;
    }
    if let Some(event) = key.event() {
        shared.untold.borrow_mut().queued(event);
    }
    shared.pending.borrow_mut().push_back(Queued::Key(key));
    wake_for_pending(shared);
}

/// Queue `event` and return: it is delivered after the message being handled,
/// whoever sent that message. For what a field tells from the middle of
/// something else: a focus change, or an input method's call.
pub(super) fn queue_event(shared: &Shared, event: Event) {
    if shared.quit.get() {
        return;
    }
    push(shared, event);
    wake_for_pending(shared);
}

/// The loop comes to what is in `pending`, though the message that put it
/// there was sent from outside and the loop has none to go on with. So for a
/// turn that a hold refused. A dispatch in progress comes to it by itself.
pub(super) fn wake_for_pending(shared: &Shared) {
    let waits = !shared.dispatching.get() && shared.leaving.get() == 0;
    if waits && (shared.turn_refused.get() || !shared.pending.borrow().is_empty()) {
        wake_loop(shared);
    }
}

/// Queue `event`, with which the user asks for a menu, and return.
pub(super) fn queue_menu(shared: &Shared, event: Event, by_keyboard: bool) {
    if shared.quit.get() {
        return;
    }
    let queued = Queued::Menu(Began::now(shared), event, by_keyboard);
    shared.pending.borrow_mut().push_back(queued);
    wake_for_pending(shared);
}

/// `event` as the core gets it, now that its turn has come; `None` when there
/// is nothing to tell any more. What came over the toolbar in the meantime
/// ends what the user did there before.
///
/// A value or a text of the user's has kept what the core wrote to the control
/// from it (`batch.rs`): the control shows what it has to, and an edit says
/// that a write was discarded, before the core goes on.
pub(super) fn when_told(
    shared: &Rc<Shared>,
    content: &dyn Content,
    began: Began,
    event: Event,
) -> Option<Event> {
    let queued = event.is_users().then(|| event.clone());
    let mut event = as_told(shared, content, began, event);
    if let Some(queued) = queued {
        let shows = {
            let mut untold = shared.untold.borrow_mut();
            match &mut event {
                Some(event) => untold.told(event),
                None => untold.dropped(&queued),
            }
        };
        if let Some(shows) = shows {
            apply(shared, vec![shows]);
        }
    }
    event
}

fn as_told(
    shared: &Rc<Shared>,
    content: &dyn Content,
    began: Began,
    event: Event,
) -> Option<Event> {
    match event {
        Event::ToolbarAction { window, .. } => {
            let through = content
                .modal(window)
                .is_ok_and(|modal| ModalToolbar::lets_through(modal.toolbar, false));
            (through && !began.is_over_bar(shared, window)).then_some(event)
        }
        // What the app wrote into the field while its last word was still in
        // the queue has waited for it (`command_bar.rs`).
        Event::ToolbarSearchChanged { window, item, .. } => {
            super::command_bar::search_told(shared, window, item).then_some(event)
        }
        event => content.telling(began, event),
    }
}

/// Marks the core as mid-dispatch (`Shared::dispatching`) for the guard's
/// lifetime and restores the previous state when dropped — on unwind too,
/// so a panicking app handler (caught at the window procedure boundary)
/// cannot leave the flag set and lock every later core call out.
pub(super) struct Dispatching<'a> {
    shared: &'a Shared,
    previous: bool,
}

impl<'a> Dispatching<'a> {
    pub(super) fn enter(shared: &'a Shared) -> Self {
        let previous = shared.dispatching.replace(true);
        Dispatching { shared, previous }
    }
}

impl Drop for Dispatching<'_> {
    fn drop(&mut self) {
        self.shared.dispatching.set(self.previous);
    }
}

/// Drain the pending event queue, one `handle_event` + batch at a time.
/// With the queue empty, before any message is painted: the row step
/// (WAVE6.md §2.1), then the windows the batches created, then focus reports
/// (`focus.rs`), until there is nothing left.
pub(super) fn pump(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        return;
    }
    if shared.leaving.get() > 0 {
        shared.turn_refused.set(true);
        return;
    }
    shared.turn_refused.set(false);
    let _dispatching = Dispatching::enter(shared);
    let content = shared.content();
    // A command that a page's key starts is told after the key, so the key
    // lasts until the queue is empty, as one whose message is being delivered.
    // No press of the pointer comes in between, whose say on the focus visual
    // this would undo: `process_message` empties the queue before it follows a
    // press, and nothing in here runs a loop of messages (an alert, a file
    // dialog and a menu wait for a message of their own).
    let mut pages_key = None;
    while !shared.quit.get() {
        let next = shared.pending.borrow_mut().pop_front();
        let batch = if let Some(next) = next {
            let (began, event) = match next {
                Queued::Event(began, event) => (began, event),
                Queued::Menu(began, event, by_keyboard) => {
                    if let Some(event) = when_told(shared, &*content, began, event) {
                        shared.menus.borrow_mut().by_keyboard = by_keyboard;
                        tell(shared, event);
                        shared.menus.borrow_mut().by_keyboard = false;
                    }
                    continue;
                }
                Queued::Key(key) => {
                    if let Some((window, stroke)) = key.of_page(shared) {
                        drop(pages_key.take());
                        pages_key = Some(KeyPress::of_page(shared, window, stroke));
                    }
                    super::keyboard::take_up(shared, &*content, key);
                    continue;
                }
            };
            let Some(event) = when_told(shared, &*content, began, event) else {
                continue;
            };
            handle(shared, event)
        } else if menus::take_bar_ended(shared) {
            shared.core.menu_bar_closed()
        } else {
            shared.core.run_row_step();
            // Before the windows a batch created are shown.
            for event in content.idle(&Turn::new(shared.clone())) {
                push(shared, event);
            }
            // Each reports its size, which is queued.
            show_created_windows(shared);
            if !shared.pending.borrow().is_empty() {
                continue;
            }
            super::focus::try_again(shared, &*content);
            // Idle: report a focus change, one at a time (the reply
            // decides what is reported next).
            let Some(event) = next_focus_event(shared) else {
                break;
            };
            handle(shared, event)
        };
        apply(shared, batch);
    }
    drop(pages_key);
    if shared.quit.get() {
        shared.pending.borrow_mut().clear();
        shared.untold.take();
    }
}

/// Tell the core `event`, out of turn, and apply its answer.
pub(super) fn tell(shared: &Rc<Shared>, event: Event) {
    let batch = handle(shared, event);
    apply(shared, batch);
}

/// Run `act` between two turns, with which it tells the core something out of turn and
/// has the answer applied. `false`, and nothing was done, if something is being told,
/// or held back. What is in the queue stays there.
pub(super) fn between_turns(shared: &Rc<Shared>, act: impl FnOnce(&Turn)) -> bool {
    if shared.quit.get() || shared.dispatching.get() || shared.leaving.get() > 0 {
        return false;
    }
    let dispatching = Dispatching::enter(shared);
    super::procs::guarded(Some(shared), || {
        act(&Turn::new(shared.clone()));
        LRESULT(0)
    });
    drop(dispatching);
    // For what follows from that, and what came in the meantime.
    wake_loop(shared);
    true
}

/// Apply `batch`; an error ends the session.
fn apply(shared: &Rc<Shared>, batch: Vec<Mutation>) {
    if let Err(err) = apply_batch(shared, batch) {
        *shared.error.borrow_mut() = Some(err);
        shared.quit.set(true);
        wake_loop(shared);
    }
}

/// The core's answer to `event`.
fn handle(shared: &Shared, event: Event) -> Vec<Mutation> {
    if let Some(log) = shared.event_log.borrow_mut().as_mut() {
        log.push(event.clone());
    }
    shared.core.handle_event(event)
}

/// Top-level window style. `WS_CLIPCHILDREN` keeps the window's own
/// background erase from painting over its controls (the main source of
/// resize flicker).
pub(super) const WINDOW_STYLE_TOP_LEVEL: WINDOW_STYLE =
    WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);
/// Top-level extended style. `WS_EX_CONTROLPARENT` lets the dialog manager
/// (`IsDialogMessageW` in the message loop) treat the window as a dialog.
pub(super) const WINDOW_EX_STYLE_TOP_LEVEL: WINDOW_EX_STYLE = WS_EX_CONTROLPARENT;

// ---------------------------------------------------------------------------
// Batch application
// ---------------------------------------------------------------------------

/// How a new window looks: `CreateWindow`'s background, appearance and
/// title bar style.
pub(super) struct WindowLook {
    /// Not its look, but asked for with it: whether it activates the app.
    pub(super) activation: WindowActivation,
    pub(super) background: WindowBackground,
    pub(super) appearance: WindowAppearance,
    pub(super) style: WindowStyle,
    pub(super) subtitle: String,
    /// What the user may do to it (its style bits and system menu).
    pub(super) controls: WindowControls,
    /// Where it opens.
    pub(super) placement: WindowPlacement,
}

/// A top-level window's style for `controls`: without a sizing frame, a
/// minimise or a maximise box for what is off. Without `WS_THICKFRAME`
/// Windows neither resizes nor snaps the window; without the boxes it
/// neither minimises nor maximises it from the title bar, a double click
/// or Win+arrow, and hides or disables their buttons.
pub(super) fn top_level_style(controls: WindowControls) -> WINDOW_STYLE {
    let mut style = WINDOW_STYLE_TOP_LEVEL.0;
    if !controls.resizable {
        style &= !WS_THICKFRAME.0;
    }
    if !controls.minimizable {
        style &= !WS_MINIMIZEBOX.0;
    }
    if !controls.zoomable {
        style &= !WS_MAXIMIZEBOX.0;
    }
    WINDOW_STYLE(style)
}

/// The style a top-level window of this session was created with, for
/// frame arithmetic (`AdjustWindowRectExForDpi`).
pub(super) fn window_style(shared: &Shared, hwnd: HWND) -> WINDOW_STYLE {
    let st = shared.state.borrow();
    st.window_ids
        .get(&key(hwnd))
        .and_then(|id| st.windows.get(&id.0))
        .map_or(WINDOW_STYLE_TOP_LEVEL, |w| top_level_style(w.controls))
}

/// Move the new window `hwnd` where `placement` says, on the display of
/// `anchor` (the app's active window as it opened), or with none on the
/// primary display: `Centered` in the work area, `At` that far from its
/// top-left corner, the visible frame kept inside the work area.
/// `hwnd`'s visible frame on the screen (DWM's extended frame bounds;
/// its window rectangle without them) and its monitor's work area.
pub(super) fn visible_frame(hwnd: HWND) -> (RECT, RECT) {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let mut window = RECT::default();
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries on a live window and its monitor; every out
    // pointer is a local of the right size.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut window);
        let mut visible = window;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut visible as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
            || visible.right <= visible.left
        {
            visible = window;
        }
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        (visible, info.rcWork)
    }
}

pub(super) fn place_window(hwnd: HWND, placement: WindowPlacement, anchor: HWND) {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let at = match placement {
        WindowPlacement::Centered => None,
        WindowPlacement::At { x, y } => Some((x, y)),
        _ => return,
    };
    // SAFETY: plain queries on live windows and monitors; every out
    // pointer is a local of the right size.
    unsafe {
        let monitor = if anchor.0.is_null() {
            MonitorFromPoint(
                windows::Win32::Foundation::POINT { x: 0, y: 0 },
                MONITOR_DEFAULTTOPRIMARY,
            )
        } else {
            MonitorFromWindow(anchor, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let work = info.rcWork;
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let mut window = RECT::default();
        let _ = GetWindowRect(hwnd, &mut window);
        // The window's rectangle includes resize borders the DWM draws
        // nothing in; the frame the user sees is its extended bounds.
        let mut visible = window;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut visible as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
            || visible.right <= visible.left
        {
            visible = window;
        }
        let (left, top) = (visible.left - window.left, visible.top - window.top);
        let (w, h) = (visible.right - visible.left, visible.bottom - visible.top);
        let (x, y) = match at {
            None => (
                work.left + (work.right - work.left - w) / 2,
                work.top + (work.bottom - work.top - h) / 2,
            ),
            Some((x, y)) => (work.left + to_px(x, dpi_x), work.top + to_px(y, dpi_x)),
        };
        // Back inside the work area; a window larger than it keeps its
        // top-left corner there.
        let x = x.min(work.right - w).max(work.left);
        let y = y.min(work.bottom - h).max(work.top);
        let _ = SetWindowPos(
            hwnd,
            None,
            x - left,
            y - top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub(super) fn create_window(
    shared: &Rc<Shared>,
    id: WindowId,
    title: &str,
    size: Size,
    min_size: Size,
    look: WindowLook,
) -> Result<(), AluError> {
    let WindowLook {
        activation,
        background,
        appearance,
        style,
        subtitle,
        controls,
        placement,
    } = look;
    let window_style = top_level_style(controls);
    // The display a placed window opens on: the app's active window's.
    // SAFETY: plain query.
    let anchor = unsafe { GetActiveWindow() };
    let (width, height) = (size.width, size.height);
    let (min_width, min_height) = (min_size.width, min_size.height);
    let title_w = wide(title);
    // SAFETY: plain query.
    let sys_dpi = unsafe { GetDpiForSystem() }.max(1);
    // `width`/`height` are the desired *content* size; grow to the outer
    // window size for the WS_OVERLAPPEDWINDOW frame.
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: to_px(width, sys_dpi),
        bottom: to_px(height, sys_dpi),
    };
    super::chrome::adjust_window_rect(
        &mut rect,
        style,
        false,
        window_style,
        WINDOW_EX_STYLE_TOP_LEVEL,
        sys_dpi,
    );
    let raw = Rc::into_raw(shared.clone()) as *const c_void;
    // SAFETY: the class is registered; title_w outlives the call; `raw` is
    // stashed in GWLP_USERDATA during WM_NCCREATE and released in
    // WM_NCDESTROY. If creation fails before WM_NCCREATE the Rc leaks, but
    // we abort the run right after, so nothing dangles.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE_TOP_LEVEL,
            ALU_WINDOW_CLASS,
            PCWSTR(title_w.as_ptr()),
            window_style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(shared.kit.hinstance),
            Some(raw),
        )
    };
    let hwnd =
        created.map_err(|e| AluError::Backend(format!("CreateWindowExW(window) failed: {e}")))?;
    // It has the focus itself when no control does.
    super::input_method::keep_out(hwnd);
    // Fluent's focus visual (`draw::paint_focus_visual`) shows once the
    // keyboard is used.
    super::cues::start(hwnd);

    // The window may have landed on a monitor whose DPI differs from the
    // system DPI; re-derive the outer size so the content area is exact.
    // SAFETY: hwnd is live.
    let dpi = match unsafe { GetDpiForWindow(hwnd) } {
        0 => sys_dpi,
        d => d,
    };
    if dpi != sys_dpi {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: to_px(width, dpi),
            bottom: to_px(height, dpi),
        };
        super::chrome::adjust_window_rect(
            &mut r,
            style,
            false,
            window_style,
            WINDOW_EX_STYLE_TOP_LEVEL,
            dpi,
        );
        // SAFETY: hwnd is live.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    {
        let mut st = shared.state.borrow_mut();
        st.windows.insert(
            id.0,
            WindowData {
                hwnd,
                min_width,
                min_height,
                dpi,
                last_focus: HWND::default(),
                appearance,
                reported_appearance: None,
                palette: Palette::Light,
                style,
                insets: None,
                caption_buttons: Default::default(),
                caption: HWND::default(),
                subtitle,
                bar: None,
                strip: None,
                controls,
                placement: (placement, anchor),
            },
        );
        st.window_ids.insert(key(hwnd), id);
    }
    shared.content().open(id, hwnd)?;
    // A custom title band takes the caption into the client area: the
    // frame changes with the style just recorded (`chrome.rs`).
    if style == WindowStyle::FullSizeContent {
        // SAFETY: hwnd is live; SWP_FRAMECHANGED re-sends WM_NCCALCSIZE.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    // The app's menu bar, if it has one (resizes for the bar).
    menus::window_created(shared, id, hwnd, dpi);
    if !controls.closable {
        // Greys Close in the system menu, which greys the title bar's
        // close button; Alt+F4 and the taskbar's Close are refused as
        // `WM_SYSCOMMAND`s (`procs.rs`).
        // SAFETY: hwnd is live; its own system menu.
        unsafe {
            let menu = GetSystemMenu(hwnd, false);
            let _ = EnableMenuItem(menu, SC_CLOSE, MF_BYCOMMAND | MF_GRAYED);
        }
    }
    // Where the app placed it, once its frame is final. A move to a
    // display of another DPI resizes the window (`WM_DPICHANGED`), so it
    // is kept inside the work area again at the new size.
    // A status item's popover goes at its tray icon (`tray.rs`), once.
    let place = |hwnd| match placement {
        WindowPlacement::StatusItem { id } => super::tray::place_popover(shared, hwnd, id),
        _ => place_window(hwnd, placement, anchor),
    };
    place(hwnd);
    // SAFETY: hwnd is live.
    if placement != WindowPlacement::Auto && unsafe { GetDpiForWindow(hwnd) } != dpi {
        place(hwnd);
    }
    // An accessory app's windows have no taskbar button (`services.rs`).
    super::services::window_created(shared, hwnd);
    apply_backdrop(hwnd, background);
    // The title band's frame extension, and the first insets report
    // (queued: the batch creating the window is still applying).
    super::chrome::refresh(shared, hwnd);
    // Style the window for its appearance and report it (queued: the
    // batch creating the window is still applying).
    update_window(shared, id, None);
    // Measure at the DPI this window will draw at: the DPI of the display
    // it was placed on (`WM_DPICHANGED` recorded it, and reported its
    // scale, during the placement).
    let placed_dpi = place_content(shared, id).unwrap_or(dpi);
    let (_, report) = crate::logic::creation_scale(dpi, placed_dpi);
    if let Some(scale) = report {
        // Contract: report a backing scale other than 1.0 after creation
        // (queued; the batch creating the window is still applying).
        dispatch_event(shared, Event::WindowScaleChanged { window: id, scale });
    }
    shared.pending_show.borrow_mut().push((id, activation));
    Ok(())
}

/// Tell the content of window `id` where it is now; its DPI.
pub(super) fn place_content(shared: &Shared, id: WindowId) -> Option<u32> {
    let place = {
        let st = shared.state.borrow();
        let w = st.windows.get(&id.0)?;
        let mut rect = RECT::default();
        // SAFETY: a plain query on a live window; `rect` is valid for writes.
        unsafe {
            let _ = GetClientRect(w.hwnd, &mut rect);
        }
        rect.top = super::command_bar::content_top_px(&st, id).min(rect.bottom);
        Place { rect, dpi: w.dpi }
    };
    shared.content().place(id, place);
    Some(place.dpi)
}

/// How to show a new window, and whether to ask for the foreground for it.
/// Windows itself keeps a regular app's `SW_SHOW` from taking the
/// foreground of another app while the user works there.
fn showing(
    policy: ActivationPolicy,
    activation: WindowActivation,
    active: bool,
) -> (SHOW_WINDOW_CMD, bool) {
    match (policy, activation) {
        // A background app's windows show without activating.
        (ActivationPolicy::Prohibited, _) => (SW_SHOWNA, false),
        (_, WindowActivation::Never) if !active => (SW_SHOWNA, false),
        (_, WindowActivation::Never) => (SW_SHOW, false),
        (_, WindowActivation::Always) => (SW_SHOW, true),
        // An accessory app is not the active one when its tray menu opens a
        // window, so it asks for the foreground.
        (policy, _) => (SW_SHOW, policy == ActivationPolicy::Accessory),
    }
}

/// Whether one of the app's windows or alerts is in the foreground.
fn app_is_active(shared: &Shared) -> bool {
    // SAFETY: plain queries.
    let (front, ours) = unsafe {
        let front = GetForegroundWindow();
        let ours = GetWindowThreadProcessId(front, None) == GetCurrentThreadId();
        (front, ours)
    };
    ours || super::notices::dialogs(shared).contains(&front)
}

#[cfg(test)]
#[test]
fn a_new_window_activates_as_its_override_says() {
    use ActivationPolicy::{Accessory, Prohibited, Regular};
    use WindowActivation::{Always, Auto, Never};
    for active in [false, true] {
        assert_eq!(showing(Regular, Auto, active), (SW_SHOW, false));
        assert_eq!(showing(Accessory, Auto, active), (SW_SHOW, true));
        assert_eq!(showing(Regular, Always, active), (SW_SHOW, true));
        assert_eq!(showing(Accessory, Always, active), (SW_SHOW, true));
        for activation in [Auto, Always, Never] {
            assert_eq!(showing(Prohibited, activation, active), (SW_SHOWNA, false));
        }
        let quiet = if active { SW_SHOW } else { SW_SHOWNA };
        assert_eq!(showing(Regular, Never, active), (quiet, false));
        assert_eq!(showing(Accessory, Never, active), (quiet, false));
    }
}

/// Show every window created by the batches applied so far, then report the content size the OS actually granted (contract: send
/// WindowResized after showing; the core diffs, so an equal size is a
/// no-op). Windows are created hidden so the first layout is already in
/// place when they appear; [`pump`] runs the row step before this.
fn show_created_windows(shared: &Rc<Shared>) {
    if shared.quit.get() {
        return;
    }
    let created: Vec<(WindowId, WindowActivation)> =
        shared.pending_show.borrow_mut().drain(..).collect();
    if created.is_empty() {
        return;
    }
    for (id, activation) in created {
        let hwnd = {
            let st = shared.state.borrow();
            match st.windows.get(&id.0) {
                Some(w) => w.hwnd,
                None => continue, // closed within its creating batch
            }
        };
        let policy = shared.appliance.services.borrow().policy;
        let (show, to_front) = showing(policy, activation, app_is_active(shared));
        // SAFETY: hwnd is a live window created by the batch.
        unsafe {
            let _ = ShowWindow(hwnd, show);
            let _ = UpdateWindow(hwnd);
        }
        super::alerts::window_shown(shared, hwnd);
        if to_front {
            bring_to_front(shared, hwnd);
        }
        place_content(shared, id);
        let mut rect = RECT::default();
        // SAFETY: rect is valid for writes.
        if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
            // The content is the client area below the command bar.
            let (width, height) = super::command_bar::content_size(
                &shared.state.borrow(),
                id,
                rect.right - rect.left,
                rect.bottom - rect.top,
            );
            dispatch_event(
                shared,
                Event::WindowResized {
                    window: id,
                    width,
                    height,
                },
            );
        }
    }
    // The batch's focus requests, now that its windows are shown.
    apply_window_focus_requests(shared);
    apply_focus_request(shared);
}

pub(super) fn close_window(shared: &Rc<Shared>, id: WindowId) {
    let hwnd = {
        let mut st = shared.state.borrow_mut();
        match st.windows.remove(&id.0) {
            Some(w) => {
                st.window_ids.remove(&key(w.hwnd));
                st.closed_windows.insert(id.0);
                w.hwnd
            }
            None => {
                debug_assert!(false, "CloseWindow for unknown {id:?}");
                return;
            }
        }
    };
    shared.content().close(id);
    let timer_ids = shared
        .state
        .borrow()
        .timers
        .iter()
        .filter_map(|(&timer, &owner)| (owner == hwnd).then_some(timer))
        .collect::<Vec<_>>();
    for timer in timer_ids {
        stop_win_timer(shared, timer);
    }
    menus::window_closed(shared, id, hwnd);
    super::notices::window_closed(shared, id);
    // SAFETY: hwnd is a live top-level window; the core has already
    // destroyed all widgets parented to it (leaf-first contract).
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

pub(super) fn stop_win_timer(shared: &Rc<Shared>, id: u64) {
    if let Some(hwnd) = shared.state.borrow_mut().timers.remove(&id) {
        // SAFETY: the timer was created for this hwnd and id by StartTimer.
        unsafe {
            let _ = KillTimer(Some(hwnd), id as usize);
        }
    }
}

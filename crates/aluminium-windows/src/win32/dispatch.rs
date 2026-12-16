//! Event dispatch and batch application: serializes
//! `UiCore::handle_event` and translates each `Mutation` into Win32 calls.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{
    ActivationPolicy, Event, Mutation, Size, WindowActivation, WindowAppearance, WindowBackground,
    WindowId, WindowStyle,
};
use aluminium_core::AluError;

use super::appearance::{apply_backdrop, update_window, Palette};
use super::dialogs;
use super::focus::{
    apply_focus_request, apply_window_focus_requests, bring_to_front, next_focus_event,
    request_focus,
};
use super::frames::{apply_frame, apply_scroll_content, flush_frames};
use super::menus;
use super::order::place;
use super::procs::wake_loop;
use super::state::{Shared, WindowData};
use super::transactions;
use super::util::{key, wide};
use super::widgets::{apply_prop, create_widget, destroy_widget, set_text};
use super::ALU_WINDOW_CLASS;
use crate::logic::{timer_interval, to_px};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::UpdateWindow;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, GetForegroundWindow, GetWindowThreadProcessId,
    KillTimer, SetTimer, SetWindowPos, ShowWindow, CW_USEDEFAULT, SHOW_WINDOW_CMD,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, SW_SHOWNA,
    WINDOW_EX_STYLE, WINDOW_STYLE, WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_OVERLAPPEDWINDOW,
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
    shared.pending.borrow_mut().push_back(event);
    pump(shared);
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

/// Drain the pending event queue, one `handle_event` + batch at a time,
/// then focus reports (`focus.rs`), until there is nothing left.
pub(super) fn pump(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        return;
    }
    let _dispatching = Dispatching::enter(shared);
    while !shared.quit.get() {
        let next = shared.pending.borrow_mut().pop_front();
        let batch = match next {
            Some(event) => {
                if let Some(log) = shared.event_log.borrow_mut().as_mut() {
                    log.push(event.clone());
                }
                shared.core.handle_event(event)
            }
            None => {
                // Idle: report a focus change, one at a time (the reply
                // decides what is reported next).
                let Some(event) = next_focus_event(shared) else {
                    break;
                };
                if let Some(log) = shared.event_log.borrow_mut().as_mut() {
                    log.push(event.clone());
                }
                shared.core.handle_event(event)
            }
        };
        match apply_batch(shared, batch) {
            Ok(()) => show_created_windows(shared),
            Err(err) => {
                *shared.error.borrow_mut() = Some(err);
                shared.quit.set(true);
                wake_loop(shared);
            }
        }
    }
    if shared.quit.get() {
        shared.pending.borrow_mut().clear();
    }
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

pub(super) fn apply_batch(shared: &Rc<Shared>, batch: Vec<Mutation>) -> Result<(), AluError> {
    for mutation in batch {
        if !shared.state.borrow_mut().skipped.admit(&mutation) {
            continue;
        }
        note_change(shared, &mutation);
        match mutation {
            Mutation::CreateWindow {
                window,
                title,
                width,
                height,
                min_width,
                min_height,
                background,
                appearance,
                style,
                subtitle,
                activation,
                ..
            } => create_window(
                shared,
                window,
                &title,
                Size::new(width, height),
                Size::new(min_width, min_height),
                WindowLook {
                    activation,
                    background,
                    appearance,
                    style,
                    subtitle,
                },
            )?,
            Mutation::SetWindowTitle { window, title } => {
                let hwnd = shared.state.borrow().windows.get(&window.0).map(|w| w.hwnd);
                match hwnd {
                    Some(hwnd) => {
                        set_text(shared, hwnd, &title);
                        super::chrome::title_changed(shared, hwnd);
                    }
                    None => debug_assert!(false, "SetWindowTitle for unknown {window:?}"),
                }
            }
            Mutation::SetWindowSubtitle { window, subtitle } => {
                let hwnd = {
                    let mut st = shared.state.borrow_mut();
                    st.windows.get_mut(&window.0).map(|w| {
                        w.subtitle = subtitle;
                        w.hwnd
                    })
                };
                match hwnd {
                    Some(hwnd) => super::chrome::title_changed(shared, hwnd),
                    None => debug_assert!(false, "SetWindowSubtitle for unknown {window:?}"),
                }
            }
            Mutation::Create {
                id,
                kind,
                parent,
                props,
                before,
            } => {
                transactions::created(shared, id);
                create_widget(shared, id, kind, parent, props, before)?
            }
            Mutation::Reorder { id, before } => place(shared, id, before),
            Mutation::Focus { id } => request_focus(shared, id),
            Mutation::SetProp { id, prop } => {
                if !transactions::set_prop(shared, id, &prop) {
                    apply_prop(shared, id, prop)
                }
            }
            Mutation::SetFrame { id, frame } => {
                if !transactions::set_frame(shared, id, frame) {
                    apply_frame(shared, id, frame)
                }
            }
            Mutation::Transaction { duration_ms, curve } => {
                transactions::begin(shared, duration_ms, curve)
            }
            Mutation::SetScrollContentSize { id, width, height } => {
                apply_scroll_content(shared, id, width, height)
            }
            Mutation::Destroy { id } => {
                transactions::destroyed(shared, id);
                destroy_widget(shared, id)
            }
            Mutation::CloseWindow { window } => close_window(shared, window),
            Mutation::Quit => {
                shared.quit.set(true);
                super::alerts::close_app_alert(shared);
                let ids = shared
                    .state
                    .borrow()
                    .timers
                    .keys()
                    .copied()
                    .collect::<Vec<_>>();
                for id in ids {
                    stop_win_timer(shared, id);
                }
                // The message-only window stays until the session ends
                // (`release_leftovers`): it receives the loop's wake-up.
                wake_loop(shared);
            }
            Mutation::SetWindowAppearance { window, appearance } => {
                update_window(shared, window, Some(appearance));
            }
            Mutation::StartTimer { id, ms } => {
                stop_win_timer(shared, id);
                let hwnd = shared.state.borrow().timer_hwnd;
                // No new timers once the core has quit (the close path in
                // `Session::drop` still applies batches).
                if !hwnd.0.is_null() && !shared.quit.get() {
                    // SAFETY: hwnd is live and WM_TIMER is handled on this
                    // same UI thread. A zero interval uses
                    // USER_TIMER_MINIMUM; intervals beyond USER_TIMER_MAXIMUM
                    // saturate rather than wrap (`timer_interval`).
                    let native =
                        unsafe { SetTimer(Some(hwnd), id as usize, timer_interval(ms), None) };
                    if native != 0 {
                        shared.state.borrow_mut().timers.insert(id, hwnd);
                    }
                }
            }
            Mutation::StopTimer { id } => {
                stop_win_timer(shared, id);
            }
            Mutation::ShowFileDialog {
                id,
                window,
                kind,
                options,
            } => dialogs::request(shared, id, window, kind, options),
            Mutation::ShowAlert {
                id,
                window,
                style,
                title,
                message,
                buttons,
                behavior,
            } => super::alerts::request(
                shared,
                super::alerts::PendingAlert {
                    id,
                    window: Some(window),
                    style,
                    title,
                    message,
                    buttons,
                    behavior,
                },
            ),
            Mutation::ShowAppAlert {
                id,
                style,
                title,
                message,
                buttons,
                behavior,
            } => super::alerts::request(
                shared,
                super::alerts::PendingAlert {
                    id,
                    window: None,
                    style,
                    title,
                    message,
                    buttons,
                    behavior,
                },
            ),
            Mutation::FocusWindow { window } => {
                shared.window_focus_requests.borrow_mut().push(window)
            }
            update @ Mutation::SetMenuBar { .. } => menus::update_bar(shared, update),
            update @ Mutation::SetMenuItemState {
                item,
                enabled,
                checked,
                ..
            } => {
                menus::update_bar(shared, update);
                menus::set_pending_item_state(shared, item, enabled, checked);
                super::tray::set_item_state(shared, item, enabled, checked);
            }
            Mutation::ShowContextMenu {
                id,
                menu,
                x,
                y,
                opening,
                ..
            } => menus::show_context_menu(shared, id, menu, x, y, opening),
            Mutation::CloseContextMenu { id, opening, .. } => {
                menus::close_context_menu(shared, id, opening)
            }
            Mutation::ScrollToVisible { id } => shared.state.borrow_mut().reveal.push(id),
            // WS-5E: the Appliance kinds and services.
            Mutation::DecideNavigation {
                id,
                navigation,
                allow,
            } => super::web_view::decide(shared, id, navigation, allow),
            Mutation::PostWebMessage { id, message } => {
                super::web_view::post_message(shared, id, message)
            }
            Mutation::AppendText { id, text } => super::log_view::append(shared, id, &text),
            Mutation::SetStatusItem { id, item } => super::tray::set_status_item(shared, id, item),
            Mutation::SetActivationPolicy { policy } => {
                super::services::set_activation_policy(shared, policy)
            }
            Mutation::SetClipboardText { text } => {
                super::services::set_clipboard_text(shared, text)
            }
            Mutation::OpenUrl { url } => super::services::open_url(shared, url),
            Mutation::SetToolbar { window, toolbar } => {
                super::command_bar::set_toolbar(shared, window, toolbar)
            }
            Mutation::SetToolbarItemState {
                window,
                item,
                enabled,
                checked,
            } => super::command_bar::set_item_state(shared, window, item, enabled, checked),
            Mutation::SetToolbarSearchText { window, item, text } => {
                super::command_bar::set_search_text(shared, window, item, &text)
            }
            Mutation::FocusToolbarItem { window, item } => {
                super::command_bar::focus_item(shared, window, item)
            }
            other => aluminium_core::unhandled!("win32", "Mutation", &other),
        }
    }
    flush_frames(shared);
    super::order::stack_overlaps(shared);
    // Once everything else is in place: what overlays cover, and what
    // images are composed over.
    super::behind::refresh(shared);
    super::images::refresh_changed(shared);
    // A modal surface shown or hidden moves the default emphasis.
    super::keyboard::sync_default_emphasis(shared);
    super::command_bar::raise_bars(shared);
    super::chrome::raise_captions(shared);
    let reveal = std::mem::take(&mut shared.state.borrow_mut().reveal);
    for id in reveal {
        super::frames::scroll_to_visible(shared, id);
    }
    transactions::end_batch(shared);
    // A window created by this batch is shown (and activated) afterwards,
    // which would undo a focus set now: `show_created_windows` applies it.
    if shared.pending_show.borrow().is_empty() {
        apply_window_focus_requests(shared);
        apply_focus_request(shared);
    }
    Ok(())
}

/// `mutation` may change what an overlay covers (`behind.rs`).
fn note_change(shared: &Shared, mutation: &Mutation) {
    use aluminium_core::protocol::NativeParent as P;
    let mut st = shared.state.borrow_mut();
    match mutation {
        Mutation::SetProp { id, .. }
        | Mutation::SetFrame { id, .. }
        | Mutation::SetScrollContentSize { id, .. }
        | Mutation::Reorder { id, .. }
        | Mutation::ScrollToVisible { id }
        | Mutation::AppendText { id, .. }
        | Mutation::Destroy { id } => super::behind::changed(&mut st, Some(*id)),
        Mutation::Create {
            parent: P::SurfaceContent(p) | P::ScrollContent(p),
            ..
        } => super::behind::changed(&mut st, Some(*p)),
        Mutation::Create { .. } | Mutation::SetWindowAppearance { .. } => {
            super::behind::changed(&mut st, None)
        }
        _ => {}
    }
}

/// How a new window looks: `CreateWindow`'s background, appearance and
/// title bar style.
pub(super) struct WindowLook {
    /// Not its look, but asked for with it: whether it activates the app.
    pub(super) activation: WindowActivation,
    pub(super) background: WindowBackground,
    pub(super) appearance: WindowAppearance,
    pub(super) style: WindowStyle,
    pub(super) subtitle: String,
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
    } = look;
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
        WINDOW_STYLE_TOP_LEVEL,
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
            WINDOW_STYLE_TOP_LEVEL,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(shared.hinstance),
            Some(raw),
        )
    };
    let hwnd =
        created.map_err(|e| AluError::Backend(format!("CreateWindowExW(window) failed: {e}")))?;
    // Keyboard cues as a dialog has them: hidden after mouse input, shown
    // once the keyboard is used (Tab, an arrow, Alt). Fluent's focus
    // visual (`draw::paint_focus_visual`) shows for keyboard focus only.
    const UIS_INITIALIZE: usize = 3;
    // SAFETY: hwnd is live; a plain notification.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_CHANGEUISTATE,
            Some(windows::Win32::Foundation::WPARAM(UIS_INITIALIZE)),
            None,
        );
    }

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
            WINDOW_STYLE_TOP_LEVEL,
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
                tooltip: HWND::default(),
                appearance,
                reported_appearance: None,
                palette: Palette::Light,
                style,
                insets: None,
                caption_buttons: Default::default(),
                caption: HWND::default(),
                subtitle,
                bar: None,
            },
        );
        st.window_ids.insert(key(hwnd), id);
    }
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
    // An accessory app's windows have no taskbar button (`services.rs`).
    super::services::window_created(shared, hwnd);
    apply_backdrop(hwnd, background);
    // The title band's frame extension, and the first insets report
    // (queued: the batch creating the window is still applying).
    super::chrome::refresh(shared, hwnd);
    // Style the window for its appearance and report it (queued: the
    // batch creating the window is still applying).
    update_window(shared, id, None);
    // Measure at the DPI this window will draw at.
    shared.measure_dpi.set(dpi);
    if dpi != 96 {
        // Contract: report a backing scale other than 1.0 after creation
        // (queued; the batch creating the window is still applying).
        dispatch_event(
            shared,
            Event::WindowScaleChanged {
                window: id,
                scale: dpi as f32 / 96.0,
            },
        );
    }
    shared.pending_show.borrow_mut().push((id, activation));
    Ok(())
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

/// Show every window created by the batch that just finished applying, then
/// report the content size the OS actually granted (contract: send
/// WindowResized after showing; the core diffs, so an equal size is a
/// no-op). Windows are created hidden so the first layout is already in
/// place when they appear.
pub(super) fn show_created_windows(shared: &Rc<Shared>) {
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
                st.top_order
                    .remove(&aluminium_core::protocol::NativeParent::Window(id));
                st.shadowed
                    .remove(&aluminium_core::protocol::NativeParent::Window(id));
                w.hwnd
            }
            None => {
                debug_assert!(false, "CloseWindow for unknown {id:?}");
                return;
            }
        }
    };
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

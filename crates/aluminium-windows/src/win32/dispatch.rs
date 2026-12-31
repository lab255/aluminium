//! Event dispatch and batch application: serializes
//! `UiCore::handle_event` and translates each `Mutation` into Win32 calls.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{
    ActivationPolicy, Event, Mutation, Size, WindowActivation, WindowAppearance, WindowBackground,
    WindowControls, WindowId, WindowPlacement, WindowStyle,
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
use super::set_aside::Began;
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
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EnableMenuItem, GetClientRect, GetForegroundWindow,
    GetSystemMenu, GetWindowRect, GetWindowThreadProcessId, KillTimer, SetTimer, SetWindowPos,
    ShowWindow, CW_USEDEFAULT, MF_BYCOMMAND, MF_GRAYED, SC_CLOSE, SHOW_WINDOW_CMD,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, SW_SHOWNA,
    WINDOW_EX_STYLE, WINDOW_STYLE, WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_OVERLAPPEDWINDOW, WS_THICKFRAME,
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
    let queued = (Began::now(shared), event);
    shared.pending.borrow_mut().push_back(queued);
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
/// there was sent from outside and the loop has none to go on with. A
/// dispatch in progress comes to it by itself.
fn wake_for_pending(shared: &Shared) {
    let waits = !shared.dispatching.get() && shared.leaving.get() == 0;
    if waits && !shared.pending.borrow().is_empty() {
        wake_loop(shared);
    }
}

/// A field is losing the focus (`WM_KILLFOCUS`): for the guard's lifetime
/// events are queued and nothing is delivered. Windows is in the middle of the
/// focus change, so an app's handler that ran now, and moved the focus itself,
/// would be overruled by what Windows has yet to do.
pub(super) struct Leaving<'a> {
    shared: &'a Shared,
}

impl<'a> Leaving<'a> {
    pub(super) fn enter(shared: &'a Shared) -> Self {
        shared.leaving.set(shared.leaving.get() + 1);
        Leaving { shared }
    }
}

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.shared.leaving.set(self.shared.leaving.get() - 1);
        wake_for_pending(self.shared);
    }
}

/// `event` as the core gets it, now that its turn has come. What the app wrote
/// into a field while the field's last word was still in the queue has waited
/// for it (`widgets.rs`, `command_bar.rs`), as it does during a composition:
/// the user's committed text or number wins, and a cancelled composition
/// leaves the app's. `None` when that is all there is to it.
///
/// Nor is anything told of what a dialog has come over in the meantime
/// (`set_aside.rs`).
fn when_told(shared: &Rc<Shared>, began: Began, event: Event) -> Option<Event> {
    if super::set_aside::too_late(shared, began, &event) {
        return None;
    }
    match event {
        Event::TextEdited(edit) if !edit.composing => {
            let mut st = shared.state.borrow_mut();
            let held = st.widgets.get_mut(&edit.id.0).is_some_and(|w| {
                std::mem::take(&mut w.end_queued) && !w.composing && w.held_text.take().is_some()
            });
            let discarded = edit.discarded_text || held;
            Some(Event::TextEdited(edit.discarded_text(discarded)))
        }
        // The core waits for an answer: there is nothing to paste.
        Event::CellPaste { id, .. } if began.is_late(shared, &shared.state.borrow(), id) => {
            Some(Event::CellPaste {
                id,
                text: String::new(),
            })
        }
        Event::ValueChanged { id, .. } => {
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                w.value_queued = false;
            }
            Some(event)
        }
        Event::ToolbarSearchChanged { window, item, .. } => {
            super::command_bar::search_told(shared, window, item).then_some(event)
        }
        event => Some(event),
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
    if shared.dispatching.get() || shared.leaving.get() > 0 {
        return;
    }
    let _dispatching = Dispatching::enter(shared);
    while !shared.quit.get() {
        let next = shared.pending.borrow_mut().pop_front();
        let batch = if let Some((began, event)) = next {
            let Some(event) = when_told(shared, began, event) else {
                continue;
            };
            handle(shared, event)
        } else if menus::take_bar_ended(shared) {
            shared.core.menu_bar_closed()
        } else {
            shared.core.run_row_step();
            // The tables' rounds (`table::row_step`), before the windows a
            // batch created are shown.
            super::table::row_step(shared);
            // What the cell grids owe the core after the batches that
            // asked (`cell_grid/`): snapshot requests and pastes.
            for event in super::cell_grid::take_requests(shared) {
                push(shared, event);
            }
            // Each reports its size, which is queued.
            show_created_windows(shared);
            if !shared.pending.borrow().is_empty() {
                continue;
            }
            // Idle: report a focus change, one at a time (the reply
            // decides what is reported next).
            let Some(event) = next_focus_event(shared) else {
                break;
            };
            handle(shared, event)
        };
        if let Err(err) = apply_batch(shared, batch) {
            *shared.error.borrow_mut() = Some(err);
            shared.quit.set(true);
            wake_loop(shared);
        }
    }
    if shared.quit.get() {
        shared.pending.borrow_mut().clear();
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

pub(super) fn apply_batch(shared: &Rc<Shared>, batch: Vec<Mutation>) -> Result<(), AluError> {
    // The windows whose content the batch changes: an alert drawn over one
    // prints it again; one over another window, or a batch that changes
    // nothing on screen, prints nothing.
    let mut touched: Vec<WindowId> = Vec::new();
    let mut names = super::surface_acc::NameChanges::default();
    for mutation in batch {
        if !shared.state.borrow_mut().skipped.admit(&mutation) {
            continue;
        }
        note_change(shared, &mutation);
        names.before(shared, &mutation);
        if let Some(window) = window_touched(&shared.state.borrow(), &mutation) {
            if !touched.contains(&window) {
                touched.push(window);
            }
        }
        let created = match &mutation {
            Mutation::Create { id, .. } => Some(*id),
            _ => None,
        };
        apply_one(shared, mutation)?;
        // A new widget's window is known once it exists.
        if let Some(window) = created.and_then(|id| {
            let st = shared.state.borrow();
            st.widgets.get(&id.0).map(|w| w.window)
        }) {
            if !touched.contains(&window) {
                touched.push(window);
            }
        }
    }
    finish_batch(shared, &touched)?;
    names.raise(shared);
    Ok(())
}

/// The window whose content `mutation` changes, as it stands before it is
/// applied (a widget's, or the window it names); `None` for one that
/// changes no window's content (a timer, a menu, the clipboard, an alert)
/// or creates a widget (known once it exists).
fn window_touched(st: &super::state::State, mutation: &Mutation) -> Option<WindowId> {
    match mutation {
        Mutation::CreateWindow { window, .. }
        | Mutation::SetWindowTitle { window, .. }
        | Mutation::CloseWindow { window }
        | Mutation::SetWindowAppearance { window, .. }
        | Mutation::SetWindowSubtitle { window, .. }
        | Mutation::SetWindowBackground { window, .. }
        | Mutation::SetToolbar { window, .. }
        | Mutation::SetToolbarItemState { window, .. }
        | Mutation::SetToolbarSearchText { window, .. }
        | Mutation::FocusToolbarItem { window, .. }
        | Mutation::FocusWindow { window } => Some(*window),
        Mutation::SetProp { id, .. }
        | Mutation::SetFrame { id, .. }
        | Mutation::SetScrollContentSize { id, .. }
        | Mutation::Destroy { id }
        | Mutation::Reorder { id, .. }
        | Mutation::Focus { id }
        | Mutation::AppendText { id, .. }
        | Mutation::ScrollToVisible { id }
        | Mutation::PostWebMessage { id, .. }
        | Mutation::ReloadWebView { id }
        | Mutation::EditRows { id, .. }
        | Mutation::PutRows { id, .. }
        | Mutation::ReleaseRows { id, .. }
        | Mutation::ForgetRowHeights { id }
        | Mutation::SelectRows { id, .. }
        | Mutation::ScrollToRow { id, .. }
        | Mutation::RowLocated { id, .. } => st.widgets.get(&id.0).map(|w| w.window),
        _ => None,
    }
}

fn apply_one(shared: &Rc<Shared>, mutation: Mutation) -> Result<(), AluError> {
    {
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
                controls,
                placement,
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
                    controls,
                    placement,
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
                presentation,
                suppression,
                ..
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
                    suppression,
                    in_window: super::drawn_alert::draws(presentation),
                },
            ),
            Mutation::ShowAppAlert {
                id,
                style,
                title,
                message,
                buttons,
                behavior,
                suppression,
                ..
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
                    suppression,
                    // No window to be drawn in: always the task dialog.
                    in_window: false,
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
            Mutation::ReloadWebView { id } => super::web_view::reload(shared, id),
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
            Mutation::SetStandardMenuBar { bar } => menus::set_standard(shared, bar),
            m @ (Mutation::EditRows { .. }
            | Mutation::PutRows { .. }
            | Mutation::ReleaseRows { .. }
            | Mutation::ForgetRowHeights { .. }
            | Mutation::SelectRows { .. }
            | Mutation::ScrollToRow { .. }
            | Mutation::RowLocated { .. }) => {
                super::table::mutation(shared, &m);
            }
            m @ (Mutation::UpdateCells { .. } | Mutation::PasteCells { .. }) => {
                super::cell_grid::mutation(shared, &m);
            }
            Mutation::Announce {
                window,
                message,
                priority,
            } => {
                super::cell_grid::uia::announce(shared, window, &message, priority);
            }
            other => aluminium_core::unhandled!("win32", "Mutation", &other),
        }
    }
    Ok(())
}

/// After a batch's mutations: frames, stacking, overlays, emphasis, then
/// the alerts drawn over the windows in `touched`, then focus.
fn finish_batch(shared: &Rc<Shared>, touched: &[WindowId]) -> Result<(), AluError> {
    flush_frames(shared);
    super::order::stack_overlaps(shared);
    // Once everything else is in place: what overlays cover, and what
    // images are composed over.
    super::behind::refresh(shared);
    super::images::refresh_changed(shared);
    // A modal surface shown or hidden moves the default emphasis.
    super::keyboard::sync_default_emphasis(shared);
    super::command_bar::raise_bars(shared);
    super::overlay_scroll::update_all(shared);
    super::chrome::raise_captions(shared);
    let reveal = std::mem::take(&mut shared.state.borrow_mut().reveal);
    for id in reveal {
        super::frames::scroll_to_visible(shared, id);
    }
    transactions::end_batch(shared);
    super::list_focus::update(shared);
    super::clipping::cut_editors(shared);
    // What the batch changed under an alert drawn inside its window.
    super::drawn_alert::refresh(shared, touched);
    // An open menu ends if the batch said so, and follows its theme.
    super::drawn_menu::refresh(shared);
    // A strip follows its window theme's menu text.
    super::drawn_menu_bar::refresh_fonts(shared);
    // Every control has its new font by now: those of replaced faces go.
    if shared.state.borrow().fonts.needs_sweep() {
        let used = super::fonts::fonts_in_use();
        let mut st = shared.state.borrow_mut();
        st.fonts.sweep(&|font| used.contains(&font));
    }
    // Before anything takes the focus.
    super::set_aside::dialog_came(shared);
    // A window created by this batch is shown (and activated) afterwards,
    // which would undo a focus set now: `show_created_windows` applies it.
    shared.focus_seen.set(None);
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
            Some(shared.hinstance),
            Some(raw),
        )
    };
    let hwnd =
        created.map_err(|e| AluError::Backend(format!("CreateWindowExW(window) failed: {e}")))?;
    // It has the focus itself when no control does.
    super::input_method::keep_out(hwnd);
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
                strip: None,
                controls,
                placement: (placement, anchor),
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
    let placed_dpi = shared
        .state
        .borrow()
        .windows
        .get(&id.0)
        .map_or(dpi, |w| w.dpi);
    let (measure, report) = crate::logic::creation_scale(dpi, placed_dpi);
    shared.measure_dpi.set(measure);
    if let Some(scale) = report {
        // Contract: report a backing scale other than 1.0 after creation
        // (queued; the batch creating the window is still applying).
        dispatch_event(shared, Event::WindowScaleChanged { window: id, scale });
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

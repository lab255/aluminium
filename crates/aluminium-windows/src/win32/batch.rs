//! A batch of the core's changes, applied: each mutation, and what is left to
//! do once all are in. The queue of events and the windows are `dispatch.rs`.

use std::rc::Rc;

use aluminium_core::protocol::{Mutation, Size, WindowId};
use aluminium_core::AluError;

use super::appearance::update_window;
use super::dialogs;
use super::dispatch::{close_window, create_window, stop_win_timer, WindowLook};
use super::focus::{apply_focus_request, apply_window_focus_requests, request_focus};
use super::frames::{apply_frame, apply_scroll_content, flush_frames};
use super::menus;
use super::order::place;
use super::procs::wake_loop;
use super::state::Shared;
use super::transactions;
use super::widgets::{apply_prop, create_widget, destroy_widget, set_text};
use crate::logic::timer_interval;

use windows::Win32::UI::WindowsAndMessaging::SetTimer;

pub(super) fn apply_batch(shared: &Rc<Shared>, batch: Vec<Mutation>) -> Result<(), AluError> {
    // The windows whose content the batch changes: an alert drawn over one
    // prints it again; one over another window, or a batch that changes
    // nothing on screen, prints nothing.
    let mut touched: Vec<WindowId> = Vec::new();
    let mut names = super::surface_acc::NameChanges::default();
    for mutation in batch {
        if !shared.state.borrow_mut().content.skipped.admit(&mutation) {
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
            st.content.widgets.get(&id.0).map(|w| w.window)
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
        | Mutation::RowLocated { id, .. } => st.content.widgets.get(&id.0).map(|w| w.window),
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
                let hwnd = shared
                    .state
                    .borrow()
                    .shell
                    .windows
                    .get(&window.0)
                    .map(|w| w.hwnd);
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
                    st.shell.windows.get_mut(&window.0).map(|w| {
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
                    .shell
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
                let hwnd = shared.state.borrow().shell.timer_hwnd;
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
                        shared.state.borrow_mut().shell.timers.insert(id, hwnd);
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
            Mutation::ScrollToVisible { id } => shared.state.borrow_mut().content.reveal.push(id),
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
    super::widget_keys::sync_default_emphasis(shared);
    super::command_bar::raise_bars(shared);
    super::overlay_scroll::update_all(shared);
    super::chrome::raise_captions(shared);
    let reveal = std::mem::take(&mut shared.state.borrow_mut().content.reveal);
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
    if shared.kit.fonts.borrow().needs_sweep() {
        let used = super::fonts::fonts_in_use();
        let mut fonts = shared.kit.fonts.borrow_mut();
        fonts.sweep(&|font| used.contains(&font));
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

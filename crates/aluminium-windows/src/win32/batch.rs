//! A batch of the core's changes, applied: each mutation by the shell or the
//! content, and what is left to do once all are in. The queue of events and
//! the windows are `dispatch.rs`.

use std::rc::Rc;

use aluminium_core::protocol::{Mutation, Size, WindowId};
use aluminium_core::AluError;

use super::appearance::update_window;
use super::dispatch::{close_window, create_window, stop_win_timer, WindowLook};
use super::focus::{apply_focus_request, apply_window_focus_requests, request_focus};
use super::line::Content;
use super::procs::wake_loop;
use super::state::Shared;
use super::{dialogs, menus};
use crate::logic::timer_interval;

use windows::Win32::UI::WindowsAndMessaging::SetTimer;

pub(super) fn apply_batch(shared: &Rc<Shared>, batch: Vec<Mutation>) -> Result<(), AluError> {
    let content = shared.content();
    // The windows the batch changes, for the alerts drawn over them.
    let mut touched: Vec<WindowId> = Vec::new();
    content.begin_batch();
    for mutation in batch {
        // The user's value is newer, though the core has yet to hear it.
        if shared.untold.borrow_mut().holds_back(&mutation) {
            continue;
        }
        touched.extend(window_touched(&*content, &mutation));
        apply_one(shared, &*content, mutation)?;
    }
    touched.extend(content.end_batch()?);
    finish_batch(shared, &*content, &touched);
    content.batch_told();
    Ok(())
}

/// The window that `mutation`, one of the shell's, changes; `None` for one
/// that changes no window (a timer, a menu, the clipboard, an alert). The
/// content knows its own ([`Content::end_batch`]).
fn window_touched(content: &dyn Content, mutation: &Mutation) -> Option<WindowId> {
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
        Mutation::Focus { id } => content.window_of(*id).unwrap_or(None),
        _ => None,
    }
}

fn apply_one(
    shared: &Rc<Shared>,
    content: &dyn Content,
    mutation: Mutation,
) -> Result<(), AluError> {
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
                        shared.kit.set_text(hwnd, &title);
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
            Mutation::Focus { id } => request_focus(shared, id),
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
            // What is about a widget.
            of_the_content @ (Mutation::Create { .. }
            | Mutation::Reorder { .. }
            | Mutation::SetProp { .. }
            | Mutation::SetFrame { .. }
            | Mutation::Transaction { .. }
            | Mutation::SetScrollContentSize { .. }
            | Mutation::Destroy { .. }
            | Mutation::ScrollToVisible { .. }
            | Mutation::DecideNavigation { .. }
            | Mutation::ReloadWebView { .. }
            | Mutation::PostWebMessage { .. }
            | Mutation::AppendText { .. }
            | Mutation::EditRows { .. }
            | Mutation::PutRows { .. }
            | Mutation::ReleaseRows { .. }
            | Mutation::ForgetRowHeights { .. }
            | Mutation::SelectRows { .. }
            | Mutation::ScrollToRow { .. }
            | Mutation::RowLocated { .. }
            | Mutation::UpdateCells { .. }
            | Mutation::PasteCells { .. }
            | Mutation::Announce { .. }) => content.apply(of_the_content)?,
            other => aluminium_core::unhandled!("win32", "Mutation", &other),
        }
    }
    Ok(())
}

/// The content has finished the batch: the alerts drawn over the windows in
/// `touched`, the menus, then the focus.
fn finish_batch(shared: &Rc<Shared>, content: &dyn Content, touched: &[WindowId]) {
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
    content.before_focus();
    // A window created by this batch is shown (and activated) afterwards,
    // which would undo a focus set now: `show_created_windows` applies it.
    if shared.pending_show.borrow().is_empty() {
        apply_window_focus_requests(shared);
        apply_focus_request(shared);
    }
}

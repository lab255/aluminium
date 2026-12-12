//! Alerts ("Alerts" in `docs/BACKEND_CONTRACT.md`): `GtkAlertDialog`.
//!
//! * **Presentation.** An alert is a modal `GtkAlertDialog` transient for
//!   its window. GTK confines a modal window's grab to its window group:
//!   a `Modal` alert, in the application's default group, blocks every
//!   window; a `Sheet` moves its window and the dialog into a group of
//!   their own while it is up, so it blocks only its window.
//! * **Buttons.** Shown in GNOME's order: the `Cancel` button first, the
//!   `Default` button last (GTK draws the dialog's default response
//!   emphasised and Return chooses it), the others between in their given
//!   order. The reported index is always into the buttons as sent. Escape,
//!   and closing the dialog, choose the `Cancel` button when there is one,
//!   otherwise complete with no button. GTK's alert dialog has no style
//!   icon and no destructive styling (libadwaita's has; wave 4), so
//!   `style` and `Destructive` change nothing visible.
//! * **Order.** Alerts are presented after the batch that asked, one at a
//!   time per window, in the order asked; the next is presented when the
//!   one before it completes.
//! * **Completion.** Exactly one `AlertCompleted` per alert, unless its
//!   window closes first: then it is taken down (or dropped from the
//!   queue) and nothing is reported.

use super::{dispatch, Shared};
use aluminium_core::protocol::{AlertButton, AlertStyle, ButtonRole, Event, WindowId};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// A `ShowAlert`.
pub(crate) struct AlertRequest {
    pub id: u64,
    pub window: WindowId,
    pub style: AlertStyle,
    pub title: String,
    pub message: String,
    pub buttons: Vec<AlertButton>,
    /// `DialogPresentation::Sheet`: modal to its window only.
    pub sheet: bool,
}

/// The alert on screen in a window.
pub(crate) struct ShownAlert {
    pub id: u64,
    pub window: WindowId,
    pub cancellable: gio::Cancellable,
    /// Indices into the buttons as sent, in their order on screen.
    pub order: Vec<usize>,
    /// The titles on screen, in order.
    pub titles: Vec<String>,
    /// The dialog's own window, once GTK created it.
    pub dialog: Option<gtk4::Window>,
    /// A sheet's window group, holding its window and the dialog, and the
    /// window, to put back in the default group when the sheet ends.
    sheet: Option<(gtk4::WindowGroup, gtk4::Window)>,
}

impl ShownAlert {
    /// A sheet is over: its window rejoins the application's group.
    fn end_sheet(&self) {
        if let Some((group, window)) = &self.sheet {
            group.remove_window(window);
        }
    }
}

/// Every window's alerts: the one on screen and those queued behind it.
#[derive(Default)]
pub(crate) struct Alerts {
    pub(crate) shown: Vec<ShownAlert>,
    queued: VecDeque<AlertRequest>,
}

/// `ShowAlert`, after its batch: queue it for its window, and present it
/// if nothing is on screen there.
pub(super) fn request(shared: &Rc<Shared>, request: AlertRequest) {
    let window = request.window;
    shared.alerts.borrow_mut().queued.push_back(request);
    pump_window(shared, window);
}

/// The on-screen order of `buttons`: Cancel first, Default last.
fn screen_order(buttons: &[AlertButton]) -> Vec<usize> {
    let rank = |role: ButtonRole| match role {
        ButtonRole::Cancel => 0,
        ButtonRole::Default => 2,
        _ => 1,
    };
    let mut order: Vec<usize> = (0..buttons.len()).collect();
    order.sort_by_key(|&i| rank(buttons[i].role));
    order
}

fn present(shared: &Rc<Shared>, request: AlertRequest) {
    let AlertRequest {
        id,
        window,
        style,
        title,
        message,
        buttons,
        sheet,
    } = request;
    let parent = shared
        .state
        .borrow()
        .windows
        .get(&window)
        .map(|w| w.window.clone());
    let Some(parent) = parent else {
        // The window closed since: nothing is owed.
        return;
    };
    match style {
        AlertStyle::Informational | AlertStyle::Warning | AlertStyle::Critical => {}
        other => aluminium_core::unhandled!("gtk", "AlertStyle", &other),
    }
    let order = screen_order(&buttons);
    let titles: Vec<String> = order.iter().map(|&i| buttons[i].title.clone()).collect();
    let dialog = gtk4::AlertDialog::builder()
        .modal(true)
        .message(title.as_str())
        .build();
    if !message.is_empty() {
        dialog.set_detail(&message);
    }
    let labels: Vec<&str> = titles.iter().map(String::as_str).collect();
    dialog.set_buttons(&labels);
    let position = |role: ButtonRole| {
        order
            .iter()
            .position(|&i| buttons[i].role == role)
            .map(|p| p as i32)
    };
    dialog.set_cancel_button(position(ButtonRole::Cancel).unwrap_or(-1));
    dialog.set_default_button(position(ButtonRole::Default).unwrap_or(-1));

    // GTK confines a modal window's grab to its window group, and every
    // window starts in the application's default group: a `Modal` alert
    // blocks them all. A sheet's window moves to a group of its own, with
    // the dialog, so the sheet blocks only that window.
    let sheet = sheet.then(|| {
        let group = gtk4::WindowGroup::new();
        group.add_window(&parent);
        (group, parent.clone().upcast::<gtk4::Window>())
    });
    let cancellable = gio::Cancellable::new();
    let before: Vec<gtk4::Window> = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .collect();
    let weak = Rc::downgrade(shared);
    let on_screen = order.clone();
    // GTK's task owns the dialog's window and destroys it when the task
    // finishes, right after this callback, without a reference of its own.
    // The window may be gone by then (destroyed with its parent), so hold
    // one until the main loop's next turn.
    let keep: Rc<RefCell<Option<gtk4::Window>>> = Rc::default();
    let kept = keep.clone();
    dialog.choose(Some(&parent), Some(&cancellable), move |result| {
        if let Some(window) = kept.borrow_mut().take() {
            glib::idle_add_local_once(move || drop(window));
        }
        let Some(shared) = weak.upgrade() else {
            return;
        };
        let removed = {
            let mut alerts = shared.alerts.borrow_mut();
            let index = alerts.shown.iter().position(|a| a.id == id);
            index.map(|i| alerts.shown.remove(i))
        };
        let Some(removed) = removed else {
            // Its window closed (or the backend quit): nothing to report.
            return;
        };
        removed.end_sheet();
        let button = result
            .ok()
            .and_then(|chosen| usize::try_from(chosen).ok())
            .and_then(|position| on_screen.get(position).copied());
        dispatch(&shared, Event::AlertCompleted { id, button });
        pump_window(&shared, window);
    });
    // GTK built and presented the dialog's window synchronously.
    let dialog_window = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .find(|w| !before.contains(w) && w.transient_for().as_ref() == Some(parent.upcast_ref()));
    *keep.borrow_mut() = dialog_window.clone();
    if let (Some((group, _)), Some(dialog)) = (&sheet, &dialog_window) {
        group.add_window(dialog);
    }
    shared.alerts.borrow_mut().shown.push(ShownAlert {
        id,
        window,
        cancellable,
        order,
        titles,
        dialog: dialog_window,
        sheet,
    });
}

/// The one place that presents: `window`'s oldest queued alert, unless
/// one is on screen there. A completion handler that asks for another
/// alert while one waits gets it queued behind, never shown alongside.
fn pump_window(shared: &Rc<Shared>, window: WindowId) {
    let queued = {
        let mut alerts = shared.alerts.borrow_mut();
        if alerts.shown.iter().any(|a| a.window == window) {
            return;
        }
        let index = alerts.queued.iter().position(|a| a.window == window);
        index.and_then(|i| alerts.queued.remove(i))
    };
    if let Some(request) = queued {
        present(shared, request);
    }
}

/// `window` closed: take its alert down and drop those queued for it,
/// reporting nothing.
pub(super) fn close_window(shared: &Shared, window: WindowId) {
    let shown: Vec<ShownAlert> = {
        let mut alerts = shared.alerts.borrow_mut();
        alerts.queued.retain(|a| a.window != window);
        let (closing, kept): (Vec<_>, Vec<_>) =
            alerts.shown.drain(..).partition(|a| a.window == window);
        alerts.shown = kept;
        closing
    };
    take_down(shown);
}

/// Take every alert down (quitting), reporting nothing.
pub(super) fn close_all(shared: &Shared) {
    let shown: Vec<ShownAlert> = {
        let mut alerts = shared.alerts.borrow_mut();
        alerts.queued.clear();
        std::mem::take(&mut alerts.shown)
    };
    take_down(shown);
}

/// Take each alert down as the user would: close its dialog, so GTK's own
/// response path finishes the task (and the callback, finding the alert
/// gone, reports nothing). The dialog is detached from its window first:
/// GTK finishes the task (and destroys the dialog) only on a later turn,
/// after the window is gone, and a dialog still transient for a destroyed
/// window touches it when it goes. Without the dialog, cancel.
fn take_down(shown: Vec<ShownAlert>) {
    for alert in shown {
        alert.end_sheet();
        match alert.dialog {
            Some(dialog) => {
                dialog.set_transient_for(None::<&gtk4::Window>);
                dialog.close();
            }
            None => alert.cancellable.cancel(),
        }
    }
}

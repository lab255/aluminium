//! Alerts ("Alerts" in `docs/BACKEND_CONTRACT.md`): `AdwAlertDialog`
//! with libadwaita, `GtkAlertDialog` without.
//!
//! * **Presentation.** With libadwaita, an `AdwAlertDialog` drawn inside
//!   its window, which it blocks; a `Modal` one also makes every other
//!   window insensitive, a `Sheet` blocks only its window (see `sheets`).
//!   In a window too small to hold it (libadwaita would squeeze it, and
//!   warn), a `GtkAlertDialog` as without libadwaita.
//!   Without, a modal `GtkAlertDialog` transient for its window: a `Modal`
//!   alert blocks every window, sheets included; a `Sheet` only its window.
//!   An alert with no window (`ShowAppAlert`) is a modal `GtkAlertDialog`
//!   of its own, with no parent, over every window of the app. A status
//!   item's menu is drawn by its host, another process, and its clicks
//!   arrive over D-Bus: no alert holds them up.
//! * **Buttons.** Shown in GNOME's order: the `Cancel` button first, the
//!   `Default` button last (drawn emphasised; Return chooses it), the
//!   others between in their given order. The reported index is always
//!   into the buttons as sent. With no `Default` button Return does
//!   nothing. Escape, and closing the dialog, choose the
//!   `Cancel` button when there is one, otherwise complete with no button.
//!   libadwaita draws a `Destructive` button with its destructive
//!   appearance and the `Default` button as suggested; GTK's alert dialog
//!   has neither. Neither has a style icon, so `style` changes nothing
//!   visible.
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
    /// `None` for `ShowAppAlert`: over the whole app.
    pub window: Option<WindowId>,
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
    pub window: Option<WindowId>,
    pub cancellable: gio::Cancellable,
    /// Indices into the buttons as sent, in their order on screen.
    pub order: Vec<usize>,
    /// The titles on screen, in order.
    pub titles: Vec<String>,
    /// The alert's own title (its message).
    pub title: String,
    /// The dialog's own window, once GTK created it (`GtkAlertDialog`).
    pub dialog: Option<gtk4::Window>,
    /// libadwaita's dialog, drawn inside the alert's window.
    #[cfg(feature = "libadwaita")]
    pub adw_dialog: Option<libadwaita::AlertDialog>,
    modality: Modality,
}

impl Alerts {
    /// Whether `window` shows a libadwaita alert inside itself (which owns
    /// the window's keys while it is up).
    pub(crate) fn in_window(&self, window: WindowId) -> bool {
        #[cfg(feature = "libadwaita")]
        {
            self.shown
                .iter()
                .any(|a| a.window == Some(window) && a.adw_dialog.is_some())
        }
        #[cfg(not(feature = "libadwaita"))]
        {
            let _ = window;
            false
        }
    }
}

/// What an alert blocks, and how.
enum Modality {
    /// `GtkAlertDialog` as a sheet on its window: its window group.
    Sheet(gtk4::Window),
    /// `GtkAlertDialog`, app-modal: GTK's grab.
    AppModal,
    /// Drawn inside its window, which it blocks itself.
    #[cfg(feature = "libadwaita")]
    InWindow,
    /// Drawn inside this window, app-modal: the others are made insensitive.
    #[cfg(feature = "libadwaita")]
    InWindowAppModal(gtk4::Window),
}

impl ShownAlert {
    /// The alert is over: it no longer blocks.
    fn end_modality(&self, shared: &Shared) {
        match &self.modality {
            Modality::Sheet(owner) => {
                let panels: Vec<gtk4::Window> = self.dialog.iter().cloned().collect();
                super::sheets::end(shared, owner, &panels);
            }
            Modality::AppModal => super::sheets::end_modal(shared),
            #[cfg(feature = "libadwaita")]
            Modality::InWindow => {}
            #[cfg(feature = "libadwaita")]
            Modality::InWindowAppModal(owner) => super::sheets::end_modal_in(shared, owner),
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

/// Return does nothing in an alert with no `Default` button: GTK would
/// activate the focused one, which the user never chose as the answer.
/// Space still presses the focused button, and Escape answers.
fn ignore_return(dialog: &gtk4::Widget) {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(|_, key, _, _| {
        let enter = matches!(
            key,
            gtk4::gdk::Key::Return | gtk4::gdk::Key::KP_Enter | gtk4::gdk::Key::ISO_Enter
        );
        if enter {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    dialog.add_controller(keys);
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
    let parent: Option<gtk4::Window> = window.and_then(|window| {
        let state = shared.state.borrow();
        let entry = state.windows.get(&window)?;
        Some(entry.window.clone().upcast())
    });
    if window.is_some() && parent.is_none() {
        // The window closed since: nothing is owed.
        return;
    }
    let has_default = buttons.iter().any(|b| b.role == ButtonRole::Default);
    match style {
        AlertStyle::Informational | AlertStyle::Warning | AlertStyle::Critical => {}
        other => aluminium_core::unhandled!("gtk", "AlertStyle", &other),
    }
    let order = screen_order(&buttons);
    let titles: Vec<String> = order.iter().map(|&i| buttons[i].title.clone()).collect();
    #[cfg(feature = "libadwaita")]
    if let Some(parent) = parent.as_ref().filter(|_| super::adw::enabled()) {
        let build = || build_dialog(&title, &message, &buttons, &order, &titles);
        if fits_inside(build, parent) {
            let dialog = build();
            if !has_default {
                ignore_return(dialog.upcast_ref());
            }
            present_adw(
                shared,
                id,
                window,
                parent,
                dialog,
                order,
                titles,
                title.clone(),
                sheet,
            );
            return;
        }
    }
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

    // A sheet blocks only its window; a `Modal` alert, every window.
    let sheet: Option<gtk4::Window> = parent.clone().filter(|_| sheet);
    match &sheet {
        Some(owner) => super::sheets::begin(shared, owner),
        None => super::sheets::begin_modal(shared),
    }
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
    dialog.choose(parent.as_ref(), Some(&cancellable), move |result| {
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
        removed.end_modality(&shared);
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
        .find(|w| !before.contains(w) && w.transient_for() == parent);
    if let (Some(dialog), false) = (&dialog_window, has_default) {
        ignore_return(dialog.upcast_ref());
    }
    *keep.borrow_mut() = dialog_window.clone();
    if let (Some(owner), Some(dialog)) = (&sheet, &dialog_window) {
        super::sheets::add_panel(shared, owner, dialog);
    }
    shared.alerts.borrow_mut().shown.push(ShownAlert {
        id,
        window,
        cancellable,
        order,
        titles,
        title: title.clone(),
        dialog: dialog_window,
        #[cfg(feature = "libadwaita")]
        adw_dialog: None,
        modality: match sheet {
            Some(owner) => Modality::Sheet(owner),
            None => Modality::AppModal,
        },
    });
}

/// The response id of the button at `position` on screen.
#[cfg(feature = "libadwaita")]
fn response_id(position: usize) -> String {
    format!("b{position}")
}

/// [`present`] with libadwaita: `dialog` inside `parent`.
#[cfg(feature = "libadwaita")]
#[allow(clippy::too_many_arguments)]
fn present_adw(
    shared: &Rc<Shared>,
    id: u64,
    window: Option<WindowId>,
    parent: &gtk4::Window,
    dialog: libadwaita::AlertDialog,
    order: Vec<usize>,
    titles: Vec<String>,
    title: String,
    sheet: bool,
) {
    let modality = if sheet {
        Modality::InWindow
    } else {
        super::sheets::begin_modal_in(shared, parent);
        Modality::InWindowAppModal(parent.clone())
    };
    let cancellable = gio::Cancellable::new();
    choose_adw(
        shared,
        id,
        window,
        parent.upcast_ref(),
        &dialog,
        &order,
        &cancellable,
    );
    shared.alerts.borrow_mut().shown.push(ShownAlert {
        id,
        window,
        cancellable,
        order,
        titles,
        title,
        dialog: None,
        adw_dialog: Some(dialog),
        modality,
    });
}

/// An `AdwAlertDialog` for the alert: its buttons in screen `order`, with
/// their roles' appearances.
#[cfg(feature = "libadwaita")]
fn build_dialog(
    title: &str,
    message: &str,
    buttons: &[AlertButton],
    order: &[usize],
    titles: &[String],
) -> libadwaita::AlertDialog {
    use libadwaita::prelude::*;
    use libadwaita::ResponseAppearance;
    let dialog = libadwaita::AlertDialog::new(Some(title), None);
    if !message.is_empty() {
        dialog.set_body(message);
    }
    for (position, &index) in order.iter().enumerate() {
        let response = response_id(position);
        dialog.add_response(&response, &titles[position]);
        let appearance = match buttons[index].role {
            ButtonRole::Destructive => ResponseAppearance::Destructive,
            ButtonRole::Default => ResponseAppearance::Suggested,
            _ => ResponseAppearance::Default,
        };
        dialog.set_response_appearance(&response, appearance);
        match buttons[index].role {
            ButtonRole::Default => dialog.set_default_response(Some(&response)),
            // Escape and closing answer with the close response.
            ButtonRole::Cancel => dialog.set_close_response(&response),
            _ => {}
        }
    }
    dialog
}

/// The narrowest libadwaita draws an alert (its floating sheet's fixed
/// minimum width).
#[cfg(feature = "libadwaita")]
const ALERT_MIN_WIDTH: i32 = 300;

/// The host height at or below which libadwaita 1.6+ lays a dialog out
/// for a compact height. There it can allocate an alert below its own
/// minimum (libadwaita 1.9: a heading-only alert gets 135 px of the 144 it
/// needs whatever the host's height, and warns), which a copy measured
/// outside a mapped host cannot show: such a host is taken to be too
/// small. libadwaita 1.5 has no compact layout.
#[cfg(feature = "libadwaita")]
const COMPACT_HOST_HEIGHT: i32 = 360;

/// Whether libadwaita has the compact dialog layout (1.6+).
#[cfg(feature = "libadwaita")]
fn compact_dialogs() -> bool {
    libadwaita::major_version() > 1 || libadwaita::minor_version() >= 6
}

/// Whether the alert `build` makes fits inside `parent`'s content as it
/// is laid out now (an unallocated window is taken to fit). libadwaita
/// draws an alert that does not squeezed, and warns. Its size is known
/// only inside a dialog host, with libadwaita's alert styles: a copy,
/// never shown, is presented in an unmapped window, measured and closed.
#[cfg(feature = "libadwaita")]
fn fits_inside(build: impl Fn() -> libadwaita::AlertDialog, parent: &gtk4::Window) -> bool {
    use libadwaita::prelude::*;
    let Some(content) = parent.first_child() else {
        return true;
    };
    let (width, height) = (content.width(), content.height());
    if width == 0 || height == 0 {
        return true;
    }
    if width < ALERT_MIN_WIDTH || (compact_dialogs() && height <= COMPACT_HOST_HEIGHT) {
        return false;
    }
    let dialog = build();
    let lab = libadwaita::Window::new();
    dialog.present(Some(&lab));
    // dialog → breakpoint bin → the floating sheet, which holds the size.
    let sheet = dialog
        .first_child()
        .and_then(|bin| bin.first_child())
        .unwrap_or_else(|| dialog.clone().upcast());
    // Its natural size: libadwaita gives the dialog a little less than
    // the host, and an alert at its minimum is already squeezed.
    let (_, natural_width, ..) = sheet.measure(gtk4::Orientation::Horizontal, -1);
    let (_, natural_height, ..) = sheet.measure(gtk4::Orientation::Vertical, natural_width);
    dialog.force_close();
    lab.destroy();
    width >= natural_width && height >= natural_height
}

/// Present `dialog` inside `parent` and report its response.
#[cfg(feature = "libadwaita")]
fn choose_adw(
    shared: &Rc<Shared>,
    id: u64,
    window: Option<WindowId>,
    parent: &gtk4::Widget,
    dialog: &libadwaita::AlertDialog,
    order: &[usize],
    cancellable: &gio::Cancellable,
) {
    use libadwaita::prelude::*;
    let weak = Rc::downgrade(shared);
    let on_screen = order.to_vec();
    dialog
        .clone()
        .choose(Some(parent), Some(cancellable), move |response| {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let removed = {
                let mut alerts = shared.alerts.borrow_mut();
                let index = alerts.shown.iter().position(|a| a.id == id);
                index.map(|i| alerts.shown.remove(i))
            };
            let Some(removed) = removed else {
                return;
            };
            removed.end_modality(&shared);
            let button = (0..on_screen.len())
                .find(|&p| response_id(p) == response.as_str())
                .map(|p| on_screen[p]);
            dispatch(&shared, Event::AlertCompleted { id, button });
            pump_window(&shared, window);
        });
}

/// The one place that presents: `window`'s oldest queued alert, unless
/// one is on screen there. A completion handler that asks for another
/// alert while one waits gets it queued behind, never shown alongside.
fn pump_window(shared: &Rc<Shared>, window: Option<WindowId>) {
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
        alerts.queued.retain(|a| a.window != Some(window));
        let (closing, kept): (Vec<_>, Vec<_>) = alerts
            .shown
            .drain(..)
            .partition(|a| a.window == Some(window));
        alerts.shown = kept;
        closing
    };
    take_down(shared, shown);
}

/// Take every alert down (quitting), reporting nothing.
pub(super) fn close_all(shared: &Shared) {
    let shown: Vec<ShownAlert> = {
        let mut alerts = shared.alerts.borrow_mut();
        alerts.queued.clear();
        std::mem::take(&mut alerts.shown)
    };
    take_down(shared, shown);
}

/// Take each alert down as the user would: close its dialog, so GTK's own
/// response path finishes the task (and the callback, finding the alert
/// gone, reports nothing). The dialog is detached from its window first:
/// GTK finishes the task (and destroys the dialog) only on a later turn,
/// after the window is gone, and a dialog still transient for a destroyed
/// window touches it when it goes. Without the dialog, cancel.
fn take_down(shared: &Shared, shown: Vec<ShownAlert>) {
    for alert in shown {
        alert.end_modality(shared);
        #[cfg(feature = "libadwaita")]
        if let Some(dialog) = &alert.adw_dialog {
            use libadwaita::prelude::*;
            dialog.force_close();
            continue;
        }
        match alert.dialog {
            Some(dialog) => {
                dialog.set_transient_for(None::<&gtk4::Window>);
                dialog.close();
            }
            None => alert.cancellable.cancel(),
        }
    }
}

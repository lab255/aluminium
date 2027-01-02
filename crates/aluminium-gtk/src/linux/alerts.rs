//! Alerts ("Alerts" in `docs/BACKEND_CONTRACT.md`): `AdwAlertDialog`
//! with libadwaita, `GtkAlertDialog` without.
//!
//! * **Presentation.** A window's alert that blocks is, with libadwaita,
//!   an `AdwAlertDialog` drawn inside its window, which it blocks; a
//!   `BlockApp` one also makes every other window insensitive, a `Block`
//!   one blocks only its window (see `sheets`). In a window too small to
//!   hold it (libadwaita would squeeze it, and warn), a `GtkAlertDialog` as
//!   without libadwaita. Without, a modal `GtkAlertDialog` transient for
//!   its window, which blocks the same windows.
//! * **No window.** A blocking alert with no window (`ShowAppAlert`) is a
//!   modal `GtkAlertDialog` of its own, with no parent, over every window
//!   of the app. A status item's menu is drawn by its host, another
//!   process, and its clicks arrive over D-Bus: no alert holds them up.
//! * **Notices.** A `NonBlocking` alert is always a `GtkAlertDialog`, not
//!   modal (libadwaita's would cover the window it is drawn in), transient
//!   for its window, above which the window manager keeps it. With no
//!   window it is transient for whichever of the app's windows is active,
//!   and follows when another becomes so ([`follow_active`]).
//! * **"Don't ask again".** The core sends it only with libadwaita
//!   (`alert_suppression` is libadwaita's), and it is always shown: where
//!   the alert above is a `GtkAlertDialog` (a notice, no window, a window
//!   too small), it is libadwaita's alert in a window of its own
//!   ([`present_adw_window`]), transient for and blocking what the
//!   `GtkAlertDialog` would. The state reported is the box's.
//! * **Buttons.** Shown in GNOME's order: the `Cancel` button first, the
//!   `Default` button last (drawn emphasised; Return chooses it), the
//!   others between in their given order. The reported index is always
//!   into the buttons as sent. With no `Default` button Return does
//!   nothing, nor does it on a focused `Destructive` one. Escape, and closing the dialog, choose the
//!   `Cancel` button when there is one, otherwise complete with no button.
//!   libadwaita draws a `Destructive` button with its destructive
//!   appearance and the `Default` button as suggested; GTK's alert dialog
//!   has neither. Neither has a style icon, so `style` changes nothing
//!   visible.
//! * **Order.** Alerts are presented after the batch that asked, one at a
//!   time per window, in the order asked; the next is presented when the
//!   one before it completes. While one that blocks the whole app is up,
//!   nothing else is: a second would disable the first, or cover it. A
//!   blocking one does not wait for a notice. A notice waits for what
//!   blocks its window or the whole app, file panels included: GTK would
//!   put it under that block.
//! * **Under an app-wide one.** An alert that is up keeps its place and its
//!   look; its buttons do nothing until that one ends ([`hold_buttons`]).
//! * **Completion.** Exactly one `AlertCompleted` per alert, unless its
//!   window closes first: then it is taken down (or dropped from the
//!   queue) and nothing is reported.

use super::{dispatch, Shared};
use aluminium_core::protocol::{
    AlertBehavior, AlertButton, AlertStyle, AlertSuppression, ButtonRole, Event, WindowId,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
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
    pub behavior: AlertBehavior,
    /// "Don't ask again": a check button in an `AdwAlertDialog`, always
    /// (the core sends one only with libadwaita): drawn inside its window
    /// where it can be, otherwise libadwaita's alert in a window of its
    /// own, never a `GtkAlertDialog` without the box.
    pub suppression: Option<AlertSuppression>,
}

impl AlertRequest {
    fn blocks(&self) -> bool {
        self.behavior != AlertBehavior::NonBlocking
    }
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
    /// Its buttons do nothing for now ([`hold_buttons`]).
    held: bool,
}

impl Alerts {
    /// Whether `window` shows a libadwaita alert inside itself (which owns
    /// the window's keys while it is up).
    pub(crate) fn in_window(&self, window: WindowId) -> bool {
        #[cfg(feature = "libadwaita")]
        {
            self.shown
                .iter()
                .any(|a| a.window == Some(window) && a.adw_dialog.is_some() && a.dialog.is_none())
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
    /// Nothing (`NonBlocking`).
    None,
    /// `GtkAlertDialog` as a sheet on its window: its window group.
    Sheet(gtk4::Window),
    /// `GtkAlertDialog`, app-modal: GTK's grab.
    AppModal,
    /// Drawn inside this window, which it blocks itself.
    #[cfg(feature = "libadwaita")]
    InWindow(gtk4::Window),
    /// Drawn inside this window, app-modal: the others are made insensitive.
    #[cfg(feature = "libadwaita")]
    InWindowAppModal(gtk4::Window),
}

impl ShownAlert {
    fn blocks(&self) -> bool {
        !matches!(self.modality, Modality::None)
    }

    /// Whether it blocks the whole app.
    fn blocks_app(&self) -> bool {
        match self.modality {
            Modality::AppModal => true,
            #[cfg(feature = "libadwaita")]
            Modality::InWindowAppModal(_) => true,
            _ => false,
        }
    }

    /// What holds its buttons: its own window, or libadwaita's dialog.
    fn root(&self) -> Option<gtk4::Widget> {
        #[cfg(feature = "libadwaita")]
        if let Some(dialog) = &self.adw_dialog {
            return Some(dialog.clone().upcast());
        }
        self.dialog.clone().map(|dialog| dialog.upcast())
    }

    /// The alert is over: it no longer blocks.
    fn end_modality(&self, shared: &Shared) {
        match &self.modality {
            Modality::None => {}
            Modality::Sheet(owner) => {
                let panels: Vec<gtk4::Window> = self.dialog.iter().cloned().collect();
                super::sheets::end(shared, owner, &panels);
            }
            Modality::AppModal => super::sheets::end_modal(shared),
            #[cfg(feature = "libadwaita")]
            Modality::InWindow(owner) => super::sheets::end_in(shared, owner),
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

/// `ShowAlert`, after its batch: queue it, and present it if its turn has
/// come.
pub(super) fn request(shared: &Rc<Shared>, request: AlertRequest) {
    if let Some(window) = request.window {
        super::cues::opened(shared, window);
    }
    shared.alerts.borrow_mut().queued.push_back(request);
    pump_all(shared);
}

/// What Return may press in an alert. GTK would activate the focused
/// button, whichever it is; here:
///
/// * never a `Destructive` one: Space presses it;
/// * with no `Default` button, nothing until the user has moved the focus
///   with the keyboard: where it is at opening is GTK's choice, not theirs.
///   Then the button they moved to.
///
/// Escape answers as ever.
fn guard_return(dialog: &gtk4::Widget, buttons: &[AlertButton], order: &[usize]) {
    let has_default = buttons.iter().any(|b| b.role == ButtonRole::Default);
    let roles: Vec<ButtonRole> = order.iter().map(|&i| buttons[i].role).collect();
    // Whether a key has moved the focus.
    let moved = Rc::new(Cell::new(false));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(move |keys, key, _, _| {
        use gtk4::gdk::Key;
        let root = keys.widget().and_then(|w| w.root());
        let focus = root.as_ref().and_then(|r| r.focus());
        if let Some(root) = root.filter(|_| moves_focus(key) && !moved.get()) {
            // GTK moves it on this key, or not at all: look once it is done
            // with the key, before anything else can happen.
            let (root, moved) = (root.downgrade(), moved.clone());
            let from = focus.as_ref().map(|w| w.downgrade());
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                if let Some(root) = root.upgrade() {
                    let left = root.focus() != from.as_ref().and_then(|w| w.upgrade());
                    moved.set(moved.get() || left);
                }
                glib::ControlFlow::Break
            });
        }
        if !matches!(key, Key::Return | Key::KP_Enter | Key::ISO_Enter) {
            return glib::Propagation::Proceed;
        }
        let button = focus.and_then(|w| w.downcast::<gtk4::Button>().ok());
        let role = button.and_then(|b| role_of(&b, &roles));
        let presses = match role {
            Some(ButtonRole::Destructive) => false,
            Some(_) => has_default || moved.get(),
            // Not on a button: the default's, if there is one.
            None => has_default,
        };
        if presses {
            glib::Propagation::Proceed
        } else {
            glib::Propagation::Stop
        }
    });
    dialog.add_controller(keys);
}

/// The role of `button` in an alert whose buttons have `roles`, in their
/// order on screen: by the response it gives, never by its title, which two
/// may share.
fn role_of(button: &gtk4::Button, roles: &[ButtonRole]) -> Option<ButtonRole> {
    // GTK's own alert is still its message dialog, whose responses are the
    // buttons' positions.
    #[allow(deprecated)]
    if let Some(dialog) = button
        .root()
        .and_then(|r| r.downcast::<gtk4::Dialog>().ok())
    {
        return match dialog.response_for_widget(button) {
            gtk4::ResponseType::Other(position) => roles.get(usize::from(position)).copied(),
            _ => None,
        };
    }
    // libadwaita says a button's response only by the appearance the
    // response was given (`build_dialog`).
    match () {
        _ if drawn_as(button, "destructive") => Some(ButtonRole::Destructive),
        _ if drawn_as(button, "suggested") => Some(ButtonRole::Default),
        _ if button.ancestor(gtk4::CheckButton::static_type()).is_some() => None,
        _ => Some(ButtonRole::Normal),
    }
}

/// Whether libadwaita gave `button` the class of an `appearance`:
/// `suggested` in libadwaita 1.5 (Ubuntu 24.04), `suggested-action` since.
fn drawn_as(button: &gtk4::Button, appearance: &str) -> bool {
    button.has_css_class(appearance) || button.has_css_class(&format!("{appearance}-action"))
}

/// Whether GTK may move the focus on `key`.
fn moves_focus(key: gtk4::gdk::Key) -> bool {
    use gtk4::gdk::Key;
    matches!(
        key,
        Key::Tab
            | Key::KP_Tab
            | Key::ISO_Left_Tab
            | Key::Left
            | Key::KP_Left
            | Key::Right
            | Key::KP_Right
            | Key::Up
            | Key::KP_Up
            | Key::Down
            | Key::KP_Down
    )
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
        behavior,
        suppression,
    } = request;
    let blocks = behavior != AlertBehavior::NonBlocking;
    // Blocks its window only.
    let sheet = behavior == AlertBehavior::Block;
    let parent: Option<gtk4::Window> = window.and_then(|window| {
        let state = shared.state.borrow();
        let entry = state.windows.get(&window)?;
        Some(entry.window.clone().upcast())
    });
    if window.is_some() && parent.is_none() {
        // The window closed since: nothing is owed.
        return;
    }
    match style {
        AlertStyle::Informational | AlertStyle::Warning | AlertStyle::Critical => {}
        other => aluminium_core::unhandled!("gtk", "AlertStyle", &other),
    }
    let order = screen_order(&buttons);
    let titles: Vec<String> = order.iter().map(|&i| buttons[i].title.clone()).collect();
    #[cfg(feature = "libadwaita")]
    if let Some(parent) = parent.as_ref().filter(|_| blocks && super::adw::enabled()) {
        let build = || {
            build_dialog(
                &title,
                &message,
                &buttons,
                &order,
                &titles,
                suppression.as_ref(),
            )
        };
        if fits_inside(build, parent) {
            let dialog = build();
            guard_return(dialog.upcast_ref(), &buttons, &order);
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
    // A notice with no window belongs over the one the user is in.
    let parent = match (&parent, blocks) {
        (None, false) => active_window(shared),
        _ => parent,
    };
    // "Don't ask again" where libadwaita's alert cannot be drawn inside
    // the window (a notice, no window, a window too small): libadwaita's
    // alert in a window of its own, so the box the core asked for is
    // there. (A `GtkAlertDialog` has no room for it.)
    #[cfg(feature = "libadwaita")]
    if suppression.is_some() && super::adw::enabled() {
        let dialog = build_dialog(
            &title,
            &message,
            &buttons,
            &order,
            &titles,
            suppression.as_ref(),
        );
        guard_return(dialog.upcast_ref(), &buttons, &order);
        present_adw_window(
            shared,
            id,
            window,
            parent,
            (blocks, sheet),
            dialog,
            order,
            titles,
            title,
        );
        return;
    }
    debug_assert!(
        suppression.is_none(),
        "the core sends \"Don't ask again\" only with libadwaita"
    );
    let dialog = gtk4::AlertDialog::builder()
        .modal(blocks)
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

    let modality = match parent.clone().filter(|_| sheet) {
        _ if !blocks => Modality::None,
        Some(owner) => {
            super::sheets::begin(shared, &owner);
            Modality::Sheet(owner)
        }
        None => {
            super::sheets::begin_modal(shared);
            Modality::AppModal
        }
    };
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
        dispatch(
            &shared,
            Event::AlertCompleted {
                id,
                button,
                suppressed: false,
            },
        );
        pump_all(&shared);
    });
    // GTK built and presented the dialog's window synchronously.
    let dialog_window = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .find(|w| !before.contains(w) && w.transient_for() == parent);
    if let Some(dialog) = &dialog_window {
        guard_return(dialog.upcast_ref(), &buttons, &order);
    }
    *keep.borrow_mut() = dialog_window.clone();
    if let (Modality::Sheet(owner), Some(dialog)) = (&modality, &dialog_window) {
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
        modality,
        held: false,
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
        super::sheets::begin_in(shared, parent);
        Modality::InWindow(parent.clone())
    } else {
        super::sheets::begin_modal_in(shared, parent);
        Modality::InWindowAppModal(parent.clone())
    };
    let cancellable = gio::Cancellable::new();
    keep_selection(parent, &dialog);
    choose_adw(
        shared,
        id,
        Some(parent.upcast_ref()),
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
        held: false,
    });
}

/// [`present`] with libadwaita, for an alert with "Don't ask again" that
/// cannot be drawn inside its window: `dialog` as libadwaita presents it
/// with no window to be drawn in, a window of its own, transient for
/// `parent` and blocking what the alert blocks, as a `GtkAlertDialog`
/// would.
#[cfg(feature = "libadwaita")]
#[allow(clippy::too_many_arguments)]
fn present_adw_window(
    shared: &Rc<Shared>,
    id: u64,
    window: Option<WindowId>,
    parent: Option<gtk4::Window>,
    (blocks, sheet): (bool, bool),
    dialog: libadwaita::AlertDialog,
    order: Vec<usize>,
    titles: Vec<String>,
    title: String,
) {
    let modality = match parent.clone().filter(|_| sheet) {
        _ if !blocks => Modality::None,
        Some(owner) => {
            super::sheets::begin(shared, &owner);
            Modality::Sheet(owner)
        }
        None => {
            super::sheets::begin_modal(shared);
            Modality::AppModal
        }
    };
    let cancellable = gio::Cancellable::new();
    let before: Vec<gtk4::Window> = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .collect();
    choose_adw(shared, id, None, &dialog, &order, &cancellable);
    // libadwaita built and presented its window synchronously.
    let dialog_window = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .find(|w| !before.contains(w));
    if let Some(own) = &dialog_window {
        own.set_transient_for(parent.as_ref());
        own.set_modal(blocks);
    }
    if let (Modality::Sheet(owner), Some(own)) = (&modality, &dialog_window) {
        super::sheets::add_panel(shared, owner, own);
    }
    shared.alerts.borrow_mut().shown.push(ShownAlert {
        id,
        window,
        cancellable,
        order,
        titles,
        title,
        dialog: dialog_window,
        adw_dialog: Some(dialog),
        modality,
        held: false,
    });
}

/// A text of `window` that has the focus has it back after `dialog` with what it
/// had selected. libadwaita would give it back with all of it selected, so it
/// does not hear of it.
#[cfg(feature = "libadwaita")]
fn keep_selection(window: &gtk4::Window, dialog: &libadwaita::AlertDialog) {
    use libadwaita::prelude::*;
    let focus = gtk4::prelude::RootExt::focus(window);
    let Some(text) = focus.filter(|focus| focus.is::<gtk4::Text>()) else {
        return;
    };
    let kept = super::behind::Kept::of(&text);
    gtk4::prelude::GtkWindowExt::set_focus(window, None::<&gtk4::Widget>);
    // Before the answer: what the app focuses for that wins.
    dialog.connect_closed(move |_| kept.give_back());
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
    suppression: Option<&AlertSuppression>,
) -> libadwaita::AlertDialog {
    use libadwaita::prelude::*;
    use libadwaita::ResponseAppearance;
    let dialog = libadwaita::AlertDialog::new(Some(title), None);
    if !message.is_empty() {
        dialog.set_body(message);
    }
    if let Some(suppression) = suppression {
        let check = gtk4::CheckButton::with_label(&suppression.title);
        check.set_active(suppression.checked);
        // It chooses nothing: Return still chooses the default button, as
        // it does from anywhere else in the alert (Escape is the dialog's
        // own, whatever has focus).
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            let enter = matches!(
                key,
                gtk4::gdk::Key::Return | gtk4::gdk::Key::KP_Enter | gtk4::gdk::Key::ISO_Enter
            );
            if !enter {
                return glib::Propagation::Proceed;
            }
            if let Some(button) = weak.upgrade().and_then(|d| default_button(d.upcast_ref())) {
                button.emit_clicked();
            }
            glib::Propagation::Stop
        });
        check.add_controller(keys);
        dialog.set_extra_child(Some(&check));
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

/// The button of the default response in libadwaita's `dialog`: the one
/// drawn as suggested.
#[cfg(feature = "libadwaita")]
fn default_button(dialog: &gtk4::Widget) -> Option<gtk4::Button> {
    let children = std::iter::successors(dialog.first_child(), |w| w.next_sibling());
    children.into_iter().find_map(|widget| {
        let button = widget.downcast_ref::<gtk4::Button>();
        button
            .filter(|b| drawn_as(b, "suggested"))
            .cloned()
            .or_else(|| default_button(&widget))
    })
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
    parent: Option<&gtk4::Widget>,
    dialog: &libadwaita::AlertDialog,
    order: &[usize],
    cancellable: &gio::Cancellable,
) {
    use libadwaita::prelude::*;
    let weak = Rc::downgrade(shared);
    let on_screen = order.to_vec();
    let check = dialog
        .extra_child()
        .and_then(|c| c.downcast::<gtk4::CheckButton>().ok());
    dialog
        .clone()
        .choose(parent, Some(cancellable), move |response| {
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
            let suppressed = check.as_ref().is_some_and(|c| c.is_active());
            dispatch(
                &shared,
                Event::AlertCompleted {
                    id,
                    button,
                    suppressed,
                },
            );
            pump_all(&shared);
        });
}

/// The one place that presents: every queued alert whose turn has come, in
/// the order asked. Called when one is asked for and when something that
/// blocked has ended. A completion handler that asks for another alert
/// while one waits gets it queued behind, never shown alongside.
pub(super) fn pump_all(shared: &Rc<Shared>) {
    while let Some(request) = next(shared) {
        present(shared, request);
    }
}

/// The oldest queued alert that can show now: none while one that blocks
/// the whole app is up. A blocking one waits for the blocking ones of its
/// window (or of none) before it; a notice for every one before it, and
/// until nothing blocks its window.
fn next(shared: &Shared) -> Option<AlertRequest> {
    if shared
        .alerts
        .borrow()
        .shown
        .iter()
        .any(ShownAlert::blocks_app)
    {
        return None;
    }
    let waits = |index: usize| {
        let alerts = shared.alerts.borrow();
        let alert = &alerts.queued[index];
        let after = |window, blocks| window == alert.window && (blocks || !alert.blocks());
        let blocked = || {
            let state = shared.state.borrow();
            let entry = alert.window.and_then(|window| state.windows.get(&window));
            let native = entry.map(|entry| entry.window.clone().upcast::<gtk4::Window>());
            shared.sheets.borrow().blocks(native.as_ref())
        };
        alerts.shown.iter().any(|a| after(a.window, a.blocks()))
            || alerts
                .queued
                .range(..index)
                .any(|a| after(a.window, a.blocks()))
            || (!alert.blocks() && blocked())
    };
    let count = shared.alerts.borrow().queued.len();
    let index = (0..count).find(|&index| !waits(index))?;
    shared.alerts.borrow_mut().queued.remove(index)
}

/// Hold the buttons of every alert up that does not block the whole app
/// (`held`: something does), or let them work again.
pub(super) fn hold_buttons(shared: &Shared, held: bool) {
    let changed: Vec<gtk4::Widget> = {
        let mut alerts = shared.alerts.borrow_mut();
        let others = alerts.shown.iter_mut();
        let changed = others.filter(|alert| !alert.blocks_app() && alert.held != held);
        changed
            .filter_map(|alert| {
                alert.held = held;
                alert.root()
            })
            .collect()
    };
    for root in changed {
        super::refuse::hold(&root, held);
    }
}

/// The app's active window, else any visible one.
fn active_window(shared: &Shared) -> Option<gtk4::Window> {
    let state = shared.state.borrow();
    let mut windows: Vec<(&WindowId, &gtk4::ApplicationWindow)> = state
        .windows
        .iter()
        .map(|(id, entry)| (id, &entry.window))
        .filter(|(_, window)| window.is_visible())
        .collect();
    windows.sort_by_key(|(id, window)| (!window.is_active(), **id));
    let (_, window) = windows.first()?;
    Some((*window).clone().upcast())
}

/// One of the app's windows became active: the notice with no window
/// belongs over that one now.
pub(super) fn follow_active(shared: &Shared, window: &gtk4::ApplicationWindow) {
    for dialog in windowless_notices(shared) {
        if dialog.transient_for().as_ref() != Some(window.upcast_ref()) {
            dialog.set_transient_for(Some(window));
        }
    }
}

fn windowless_notices(shared: &Shared) -> Vec<gtk4::Window> {
    shared
        .alerts
        .borrow()
        .shown
        .iter()
        .filter(|a| a.window.is_none() && matches!(a.modality, Modality::None))
        .filter_map(|a| a.dialog.clone())
        .collect()
}

/// `window` closed: take its alert down and drop those queued for it,
/// reporting nothing.
pub(super) fn close_window(shared: &Shared, window: WindowId) {
    // A notice with no window goes over another one: with the one it is
    // transient for it would lose its place above the app's windows.
    let closing = {
        let state = shared.state.borrow();
        let entry = state.windows.get(&window);
        entry.map(|entry| entry.window.clone().upcast::<gtk4::Window>())
    };
    for dialog in windowless_notices(shared) {
        if closing.is_some() && dialog.transient_for() == closing {
            let other = {
                let state = shared.state.borrow();
                let mut others = state.windows.iter().filter(|(id, _)| **id != window);
                others.next().map(|(_, entry)| entry.window.clone())
            };
            dialog.set_transient_for(other.as_ref());
        }
    }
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

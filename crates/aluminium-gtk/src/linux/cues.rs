//! When the focus ring shows: "The ring follows what was used last" in
//! `docs/BACKEND_CONTRACT.md`.
//!
//! GTK keeps this per window (`focus-visible`), and [`ring`](super::ring)
//! draws by it. It decides as a key is let go: the ring shows if the key
//! moved the focus, and goes if it did not and no ring was there; and it
//! goes by itself 3 seconds after it came, which is left to GTK. Three
//! things are different here:
//!
//! * A press of the pointer hides it at once.
//! * A key that closes what it was pressed in does not bring it, though the
//!   focus moves back. GTK's word is taken back then ([`Cues::attach`],
//!   `notify::focus-visible`).
//! * A key that a focused surface takes shows it ([`Cues::used`]): GTK's
//!   focus stays on a list of ours while the selection moves.

use super::Shared;
use aluminium_core::protocol::{WidgetId, WindowId};
use aluminium_core::SurfaceCounts;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// What a window knows of its ring.
#[derive(Default)]
pub(crate) struct Cues {
    /// What was used last, of all that counts, is the keyboard.
    by_key: Cell<bool>,
    /// The key that is down.
    key: RefCell<Option<KeyPress>>,
    /// The key that was let go last, if nothing was used since.
    last: RefCell<Option<KeyPress>>,
    /// The last input was a key's, whether it counts or not.
    keyed: Cell<bool>,
    /// The dialogs and popovers opened so far ([`after_batch`]).
    opened: Cell<u64>,
}

/// A key, as it was pressed.
struct KeyPress {
    key: gdk::Key,
    focus: Option<glib::WeakRef<gtk4::Widget>>,
    /// What the core does not count: the popover of GTK's (a drop-down's list)
    /// or the alert of libadwaita's that the focus was in.
    inside: Option<glib::WeakRef<gtk4::Widget>>,
    surfaces: SurfaceCounts,
}

impl KeyPress {
    fn new(shared: &Shared, window: &gtk4::Window, key: gdk::Key) -> KeyPress {
        let focus = RootExt::focus(window);
        let around = std::iter::successors(focus.clone(), |w| w.parent());
        let inside = around.into_iter().find(is_surface);
        KeyPress {
            key,
            focus: focus.map(|w| w.downgrade()),
            inside: inside.map(|w| w.downgrade()),
            surfaces: shared.core.surface_counts(),
        }
    }

    /// Whether the focus is elsewhere now than where the key was pressed.
    fn moved(&self, window: &gtk4::Window) -> bool {
        let was = self.focus.as_ref().and_then(|w| w.upgrade());
        was != RootExt::focus(window)
    }

    /// Whether it closed a surface: one that the core counts, or the one it
    /// was pressed in, which the focus has left. Escape only ever closes, and
    /// does not count whatever it did.
    fn closes(&self, shared: &Shared, window: &gtk4::Window) -> bool {
        let left = self.inside.as_ref().is_some_and(|inside| {
            let (inside, now) = (inside.upgrade(), RootExt::focus(window));
            let still = inside.zip(now);
            !still.is_some_and(|(inside, now)| now == inside || now.is_ancestor(&inside))
        });
        let closed = shared.core.surface_counts().closed != self.surfaces.closed;
        left || closed || self.key == gdk::Key::Escape
    }

    /// Whether it moved the focus, and closed nothing.
    fn counts(&self, shared: &Shared, window: &gtk4::Window) -> bool {
        self.moved(window) && !self.closes(shared, window)
    }
}

/// Whether `widget` holds the focus until it closes, and the core does not
/// know of it.
fn is_surface(widget: &gtk4::Widget) -> bool {
    #[cfg(feature = "libadwaita")]
    if widget.is::<libadwaita::Dialog>() {
        return true;
    }
    widget.is::<gtk4::Popover>()
}

impl Cues {
    /// Follow what is used in `window`, its popovers included.
    pub(super) fn attach(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) -> Rc<Cues> {
        let cues = Rc::new(Cues::default());
        // (GTK asks the controller added last first, so this hears of a key
        // before `keys.rs`, and before GTK's own.)
        let controller = gtk4::EventControllerLegacy::new();
        controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
        controller.set_propagation_limit(gtk4::PropagationLimit::None);
        let (kept, weak) = (cues.clone(), Rc::downgrade(shared));
        controller.connect_event(move |controller, event| {
            let window = controller.widget().and_downcast::<gtk4::Window>();
            if let Some(window) = window {
                kept.follow(&weak, &window, event);
            }
            glib::Propagation::Proceed
        });
        window.add_controller(controller);
        // A key that is down then is let go in another window, which this one
        // does not hear of.
        let kept = cues.clone();
        window.connect_is_active_notify(move |window| {
            if !window.is_active() {
                kept.forget();
            }
        });
        let kept = cues.clone();
        window.connect_focus_visible_notify(move |window| {
            if GtkWindowExt::gets_focus_visible(window) && !kept.by_key.get() {
                GtkWindowExt::set_focus_visible(window, false);
            }
        });
        cues
    }

    fn follow(&self, shared: &Weak<Shared>, window: &gtk4::Window, event: &gdk::Event) {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        match event.event_type() {
            gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => self.pressed(window),
            gdk::EventType::KeyPress => {
                let Some(key) = event.downcast_ref::<gdk::KeyEvent>() else {
                    return;
                };
                let key = key.keyval();
                // Alt shows a window's mnemonics and its ring: GTK's own.
                if matches!(
                    key,
                    gdk::Key::Tab
                        | gdk::Key::ISO_Left_Tab
                        | gdk::Key::KP_Tab
                        | gdk::Key::Alt_L
                        | gdk::Key::Alt_R
                ) {
                    self.by_key.set(true);
                }
                self.keyed.set(true);
                // (Held, it comes again: the first press stands.)
                if self.key.borrow().as_ref().is_some_and(|d| d.key == key) {
                    return;
                }
                self.last.take();
                self.key.replace(Some(KeyPress::new(&shared, window, key)));
            }
            gdk::EventType::KeyRelease => {
                let Some(press) = self.key.take() else {
                    return;
                };
                if press.counts(&shared, window) {
                    self.show(window);
                }
                self.last.replace(Some(press));
            }
            _ => {}
        }
    }

    /// The pointer was pressed in `window`.
    fn pressed(&self, window: &gtk4::Window) {
        self.by_key.set(false);
        self.keyed.set(false);
        self.forget();
        GtkWindowExt::set_focus_visible(window, false);
    }

    fn forget(&self) {
        self.key.take();
        self.last.take();
    }

    fn show(&self, window: &impl IsA<gtk4::Window>) {
        self.by_key.set(true);
        GtkWindowExt::set_focus_visible(window.as_ref(), true);
    }
}

fn with(shared: &Shared, window: WindowId, f: impl FnOnce(&Cues, &gtk4::Window)) {
    let found = {
        let state = shared.state.borrow();
        let entry = state.windows.get(&window);
        entry.map(|entry| (entry.cues.clone(), entry.window.clone()))
    };
    if let Some((cues, window)) = found {
        f(&cues, window.upcast_ref());
    }
}

/// The key that is down opens a menu over `window`, which has the keyboard
/// from here on ([`menu_key`]).
pub(super) fn menu_asked(shared: &Shared, window: WindowId) {
    used(shared, window);
    menu_key(shared, window, None, false);
}

/// `key` is down in the menu over `window`, or none is any more. The window
/// hears of neither keys nor presses there. It counts if it `moves`.
pub(super) fn menu_key(shared: &Shared, window: WindowId, key: Option<gdk::Key>, moves: bool) {
    with(shared, window, |cues, window| {
        cues.forget();
        cues.key
            .replace(key.map(|key| KeyPress::new(shared, window, key)));
        if moves {
            cues.show(window);
        }
    });
}

/// The user closed the menu over `window`: with the key that is down in it,
/// which does not count, or else with the pointer.
pub(super) fn menu_closed(shared: &Shared, window: WindowId) {
    with(shared, window, |cues, window| {
        if cues.key.take().is_none() {
            cues.pressed(window);
        }
    });
}

/// A test driver clicks something in `window` without a press of the pointer:
/// it counts as one.
pub(super) fn clicked(shared: &Shared, window: WindowId) {
    with(shared, window, |cues, window| cues.pressed(window));
}

/// The window that `widget` is in.
pub(super) fn window_of(shared: &Shared, widget: &gtk4::Widget) -> Option<WindowId> {
    let root = widget.root()?;
    let state = shared.state.borrow();
    let mut windows = state.windows.iter();
    let found = windows.find(|(_, entry)| entry.window.upcast_ref::<gtk4::Root>() == &root);
    found.map(|(id, _)| *id)
}

/// A focused surface of `window` took the key that is down.
pub(super) fn used(shared: &Shared, window: WindowId) {
    with(shared, window, |cues, window| {
        let key = cues.key.borrow();
        let closes = key.as_ref().is_some_and(|key| key.closes(shared, window));
        drop(key);
        if !closes {
            cues.show(window);
        }
    });
}

/// The app moved the focus to `widget`. If the last key did that, it counts
/// as one that moved it itself: GTK's buttons click a while after Return, and
/// after Space is let go.
pub(super) fn focus_asked(shared: &Shared, widget: WidgetId) {
    let root = {
        let state = shared.state.borrow();
        state.widgets.get(&widget).map(|entry| entry.native.root())
    };
    let window = root.and_then(|root| window_of(shared, &root));
    let Some(window) = window else {
        return;
    };
    with(shared, window, |cues, window| {
        let last = cues.last.borrow();
        let counts = last.as_ref().is_some_and(|key| key.counts(shared, window));
        drop(last);
        if counts {
            cues.show(window);
        }
    });
}

/// An alert opens over `window`, or a dialog or a popover in it. If the last
/// input was a key, that key opens it: a button that Space presses clicks
/// only after the key is up.
pub(super) fn opened(shared: &Shared, window: WindowId) {
    with(shared, window, |cues, window| {
        if cues.keyed.get() {
            cues.show(window);
        }
    });
}

/// After a batch: whether it opened a dialog or a popover in the window that
/// the user is in.
pub(super) fn after_batch(shared: &Shared) {
    let now = shared.core.surface_counts().opened;
    let active: Vec<WindowId> = {
        let state = shared.state.borrow();
        let more = state
            .windows
            .iter()
            .filter(|(_, entry)| entry.cues.opened.replace(now) != now && entry.window.is_active());
        more.map(|(id, _)| *id).collect()
    };
    for window in active {
        opened(shared, window);
    }
}

//! When a list shows its focus ring: "The ring follows what was used last" in
//! `docs/BACKEND_CONTRACT.md`.
//!
//! AppKit draws the ring of a view while that is the first responder, whatever
//! brought it there, and its own tables have none. So a window keeps what was
//! used last here, and a surface that goes by it ([`SurfaceView::sync_ring`])
//! has a `focusRingType` of `None` while that was the pointer. Other surfaces
//! have AppKit's ring, always.
//!
//! A menu, an alert and a file panel take their keys and presses in windows
//! and loops of AppKit's: what is used inside them is not seen here.

use std::cell::Cell;

use aluminium_core::protocol::WindowId;
use aluminium_core::SurfaceCounts;
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventType, NSResponder};

use super::app::Shared;
use super::surface::SurfaceView;
use super::window::AluWindow;

/// `kVK_Escape` and `kVK_Tab`.
const ESCAPE: u16 = 53;
const TAB: u16 = 48;

/// What a window knows of its ring.
#[derive(Default)]
pub(super) struct Cues {
    /// What was used last, of all that counts, is the keyboard.
    by_key: Cell<bool>,
    /// The last input was a key's, whether it counts or not.
    keyed: Cell<bool>,
    /// The focused surface used the key that is being handled for itself.
    used: Cell<bool>,
    /// The key that went down last here.
    down: Cell<Option<Down>>,
}

/// A key from its first key-down on. Once it has closed something, its repeats
/// do not count either: what has the focus then gets them by accident.
#[derive(Clone, Copy)]
struct Down {
    key: u16,
    /// What the core had closed when it went down, or `None` if that was not
    /// here: in an alert, a menu or another window, which closed by it.
    before: Option<u64>,
}

/// A key, as it was pressed.
pub(super) struct KeyPress {
    focus: Option<Retained<NSResponder>>,
    surfaces: SurfaceCounts,
    /// [`Down::before`].
    before: Option<u64>,
    escape: bool,
    tab: bool,
}

impl Cues {
    pub(super) fn by_key(&self) -> bool {
        self.by_key.get()
    }
}

/// What `event`, which `window` is to handle, does to its ring at once; for a
/// key, what [`finish`] needs.
pub(super) fn begin(shared: &Shared, window: &AluWindow, event: &NSEvent) -> Option<KeyPress> {
    let cues = window.cues();
    match event.r#type() {
        NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown => {
            cues.keyed.set(false);
            show(window, false);
            None
        }
        NSEventType::KeyDown => {
            cues.keyed.set(true);
            cues.used.set(false);
            let (key, surfaces) = (event.keyCode(), shared.core.surface_counts());
            let down = match (event.isARepeat(), cues.down.get()) {
                (true, Some(down)) if down.key == key => down,
                (repeat, _) => Down {
                    key,
                    before: (!repeat).then_some(surfaces.closed),
                },
            };
            cues.down.set(Some(down));
            Some(KeyPress {
                focus: window.firstResponder(),
                surfaces,
                before: down.before,
                escape: key == ESCAPE,
                tab: key == TAB,
            })
        }
        _ => None,
    }
}

/// The key is handled, and so is what the app did for it. It shows the ring
/// if it opened a surface, moved the focus or did something where that is, but
/// not if it closed a surface, held on too. Escape only ever closes.
pub(super) fn finish(shared: &Shared, window: &AluWindow, press: Option<KeyPress>) {
    let Some(press) = press else {
        return;
    };
    let now = shared.core.surface_counts();
    // Tab is for moving the focus, also where there is nowhere to go (with
    // the system's keyboard navigation off, buttons are passed over).
    let used = window.cues().used.take() || press.tab;
    let moved = used || window.firstResponder() != press.focus;
    let closed = press.escape || press.before != Some(now.closed);
    if now.opened != press.surfaces.opened || moved && !closed {
        show(window, true);
    }
}

/// `surface`, which has the focus, used the key that is being handled.
pub(super) fn used(surface: &SurfaceView) {
    let window = surface
        .window()
        .and_then(|w| w.downcast::<AluWindow>().ok());
    if let Some(window) = window {
        window.cues().used.set(true);
    }
}

/// A menu, an alert or a file panel opens over `window` (`None`: the one with
/// the focus). If the last input was a key, that key opens it.
pub(super) fn opened(shared: &Shared, window: Option<WindowId>) {
    let over = {
        let st = shared.state.borrow();
        let entry = window.or(st.focus_window);
        let entry = entry.and_then(|id| st.windows.get(&id));
        entry.map(|entry| entry.window.clone())
    };
    if let Some(window) = over.and_then(|w| w.downcast::<AluWindow>().ok()) {
        if window.cues().keyed.get() {
            show(&window, true);
        }
    }
}

fn show(window: &AluWindow, by_key: bool) {
    if window.cues().by_key.replace(by_key) != by_key {
        let on = window.firstResponder();
        if let Some(on) = on.and_then(|on| on.downcast::<SurfaceView>().ok()) {
            on.sync_ring(window);
        }
    }
}

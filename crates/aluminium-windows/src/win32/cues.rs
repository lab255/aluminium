//! When the focus visual shows: "The ring follows what was used last" in
//! `docs/BACKEND_CONTRACT.md`.
//!
//! Windows keeps this per window (`UISF_HIDEFOCUS`), and everything drawn
//! here asks for it (`window::focus_cues_shown`). Windows' own dialog code
//! and controls would change it too, and not by what this window saw: the
//! dialog manager turns it on for a press of the pointer if the last input of
//! the whole session was a key, another program's too. So a window and a drawn
//! alert take it from this module only ([`refuse`]), and a new window has none.
//! [`follow`] turns it off at a press of the pointer, and on for the keys
//! that move the focus or a selection wherever they are taken, an open menu
//! among them. [`KeyPress`] looks at what any other key did: one that moved
//! the focus (F4 into a calendar), or opened a surface, turns it on; one that
//! closed the surface it was pressed in leaves it as it was, held on too
//! ([`Down`]). What opens later
//! than its key does is asked about with that key ([`surface_asked`]), or
//! says itself that the keyboard opened it (`drawn_menu.rs`).
//! `keyboard.rs` turns it on for a key that a focused surface or a drop-down
//! takes (a letter selects a row).

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, VIRTUAL_KEY, VK_DOWN, VK_END, VK_ESCAPE, VK_F6, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR,
    VK_RIGHT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, SendMessageW, GA_ROOT, MSG, WM_CHANGEUISTATE, WM_KEYDOWN,
    WM_KEYFIRST, WM_KEYLAST, WM_SYSKEYDOWN,
};

use aluminium_core::protocol::WindowId;
use aluminium_core::SurfaceCounts;

use super::line::Stroke;
use super::state::Shared;
use super::window::focus_cues_shown;
use super::window::is_pointer_press;

const UIS_SET: usize = 1;
const UIS_CLEAR: usize = 2;
const UIS_INITIALIZE: usize = 3;
const UISF_HIDEFOCUS: usize = 0x1;
const UISF_HIDEACCEL: usize = 0x2;

thread_local! {
    /// The key being delivered, if one is.
    static KEY: Cell<Option<Did>> = const { Cell::new(None) };
    /// The key that went down last.
    static DOWN: Cell<Option<Down>> = const { Cell::new(None) };
    /// This module changes the state of a window.
    static OURS: Cell<bool> = const { Cell::new(false) };
}

/// A key from its first key-down on. Once it has closed something, its repeats
/// do not count either: what has the focus then gets them by accident.
#[derive(Clone, Copy)]
struct Down {
    key: VIRTUAL_KEY,
    /// What the core had closed when it went down.
    before: u64,
    /// It closed an alert or a menu, or went down where this module sees no
    /// keys (a dialog of Windows' own).
    closed: bool,
}

/// Bit 30 of a key-down's `lParam`: the key was down already.
const REPEATED: isize = 1 << 30;

impl Stroke {
    fn of(msg: &MSG) -> Self {
        Stroke {
            key: VIRTUAL_KEY(msg.wParam.0 as u16),
            repeated: msg.lParam.0 & REPEATED != 0,
        }
    }
}

impl Down {
    fn follow(shared: &Shared, Stroke { key, repeated }: Stroke) {
        if repeated && DOWN.get().is_some_and(|down| down.key == key) {
            return;
        }
        DOWN.set(Some(Down {
            key,
            before: shared.core.surface_counts().closed,
            closed: repeated,
        }));
    }

    fn has_closed(self, shared: &Shared) -> bool {
        self.closed || self.before != shared.core.surface_counts().closed
    }
}

/// Whether the key that is down has closed a surface.
pub(super) fn has_closed(shared: &Shared) -> bool {
    DOWN.get().is_some_and(|down| down.has_closed(shared))
}

/// What a key did that neither the focus nor the core tells.
#[derive(Clone, Copy, Default)]
struct Did {
    /// A focused surface took it.
    used: bool,
    /// It closed an alert or a menu.
    closed: bool,
}

/// Show or hide the focus visual of `window`, which `msg` is for, if it is a
/// press of the pointer or a key that moves the focus. An open menu's are
/// those of the window it belongs to.
pub(super) fn follow(window: HWND, msg: &MSG) {
    let shown = if is_pointer_press(msg.message) {
        false
    } else if msg.message == WM_KEYDOWN && moves_focus(VIRTUAL_KEY(msg.wParam.0 as u16)) {
        true
    } else {
        return;
    };
    set(window, shown);
}

/// Show the focus visual of `hwnd`'s window: a key was used there.
pub(super) fn show(hwnd: HWND) {
    set(hwnd, true);
}

/// A focused surface in `hwnd`'s window took the key being delivered.
pub(super) fn used(hwnd: HWND) {
    if !note(|did| did.used = true) {
        show(hwnd);
    }
}

/// An alert or a menu closed: the key being delivered, if one is, did it.
pub(super) fn closed() {
    note(|did| did.closed = true);
}

/// Change what is known of the key being delivered. False if none is.
fn note(change: impl FnOnce(&mut Did)) -> bool {
    let did = KEY.get();
    if let Some(mut did) = did {
        change(&mut did);
        KEY.set(Some(did));
    }
    did.is_some()
}

/// The app asks for an alert or a file dialog over `window` (`None`: over all
/// of them), which comes once the queue is empty. If a key made it ask, that
/// key opens it.
pub(super) fn surface_asked(shared: &Shared, window: Option<WindowId>) {
    if KEY.get().is_none() {
        return;
    }
    let over: Vec<HWND> = {
        let st = shared.state.borrow();
        let its = |id: &u32| window.is_none_or(|w| w.0 == *id);
        let windows = st.windows.iter().filter(|(id, _)| its(id));
        windows.map(|(_, w)| w.hwnd).collect()
    };
    over.into_iter().for_each(show);
}

/// `to` has the keyboard after `from`, an alert and its window: what was used
/// last in the one is what was for the other.
pub(super) fn hand_on(from: HWND, to: HWND) {
    set(to, focus_cues_shown(from));
}

/// Held while a key's message is delivered: when it goes, what the key did
/// decides whether the focus visual shows where the focus is now.
pub(super) struct KeyPress<'a> {
    shared: &'a Shared,
    focus: HWND,
    /// Where the key is used if this thread has no focus after it.
    window: HWND,
    surfaces: SurfaceCounts,
    escape: bool,
    /// The key itself: another one may have its turn before this one is done.
    down: Option<Down>,
    outer: Option<Did>,
}

impl<'a> KeyPress<'a> {
    pub(super) fn enter(shared: &'a Shared, msg: &MSG) -> Option<Self> {
        if !(WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message) {
            return None;
        }
        if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            Down::follow(shared, Stroke::of(msg));
        }
        let escape = VIRTUAL_KEY(msg.wParam.0 as u16) == VK_ESCAPE;
        Some(Self::begin(shared, msg.hwnd, escape))
    }

    /// For a key whose message went to another program, a page's browser, as its
    /// turn comes in `window`.
    pub(super) fn of_page(shared: &'a Shared, window: HWND, stroke: Stroke) -> Self {
        Down::follow(shared, stroke);
        Self::begin(shared, window, stroke.key == VK_ESCAPE)
    }

    fn begin(shared: &'a Shared, window: HWND, escape: bool) -> Self {
        KeyPress {
            shared,
            // SAFETY: a plain query.
            focus: unsafe { GetFocus() },
            window,
            surfaces: shared.core.surface_counts(),
            escape,
            down: DOWN.get(),
            outer: KEY.replace(Some(Did::default())),
        }
    }
}

impl Drop for KeyPress<'_> {
    fn drop(&mut self) {
        let did = KEY.replace(self.outer).unwrap_or_default();
        // SAFETY: a plain query.
        let focus = unsafe { GetFocus() };
        let surfaces = self.shared.core.surface_counts();
        let opened = surfaces.opened != self.surfaces.opened;
        let down = self.down.map(|down| Down {
            closed: down.closed || did.closed,
            ..down
        });
        if did.closed {
            DOWN.set(down);
        }
        let closed = did.closed || down.is_some_and(|down| down.has_closed(self.shared));
        let moved = did.used || focus != self.focus;
        // Escape only ever closes (a search field, too).
        if opened || (moved && !closed && !self.escape) {
            let at = if focus.is_invalid() {
                self.window
            } else {
                focus
            };
            show(at);
        }
    }
}

/// A window is new: no focus visual until a key is used in it. Whether the
/// letters of its mnemonics are underlined goes by Windows.
pub(super) fn start(hwnd: HWND) {
    change(hwnd, UIS_INITIALIZE);
    set(hwnd, false);
}

/// For a test driver: show or hide the focus visual of `hwnd`'s window and the
/// underlined letters, as a key or a press there would.
pub(super) fn pin(hwnd: HWND, shown: bool) {
    let action = if shown { UIS_CLEAR } else { UIS_SET };
    change(hwnd, action | ((UISF_HIDEFOCUS | UISF_HIDEACCEL) << 16));
}

/// A `WM_CHANGEUISTATE` that arrives at a top-level window. One that is not
/// this module's leaves the focus visual as it is, and changes the rest.
pub(super) fn refuse(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if OURS.get() {
        return None;
    }
    let rest = wparam.0 & !(UISF_HIDEFOCUS << 16);
    if rest == wparam.0 && rest & 0xFFFF != UIS_INITIALIZE {
        return None;
    }
    if rest >> 16 == 0 {
        return Some(LRESULT(0));
    }
    // SAFETY: standard forwarding, of a live window's own message.
    Some(unsafe { DefWindowProcW(hwnd, WM_CHANGEUISTATE, WPARAM(rest), lparam) })
}

pub(super) fn set(hwnd: HWND, shown: bool) {
    if hwnd.0.is_null() || focus_cues_shown(hwnd) == shown {
        return;
    }
    let action = if shown { UIS_CLEAR } else { UIS_SET };
    change(hwnd, action | (UISF_HIDEFOCUS << 16));
}

fn change(hwnd: HWND, what: usize) {
    let outer = OURS.replace(true);
    // SAFETY: plain messages to live windows of this thread; the default
    // procedure records the state and tells every window inside
    // (`WM_UPDATEUISTATE`), which repaint.
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        SendMessageW(root, WM_CHANGEUISTATE, Some(WPARAM(what)), None);
    }
    OURS.set(outer);
}

/// Tab, F6 (between the command bar and the content), and the keys that
/// move in toolbars, lists, tabs, radio groups, drop-downs, sliders and
/// calendars.
fn moves_focus(key: VIRTUAL_KEY) -> bool {
    [
        VK_TAB, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_F6,
    ]
    .contains(&key)
}

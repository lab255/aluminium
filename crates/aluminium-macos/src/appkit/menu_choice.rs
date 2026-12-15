//! Which item of an open status menu the user chose, and as it read when
//! they chose it.
//!
//! AppKit sends a chosen item's action only once the menu has blinked and
//! closed, about half a second after the click, and its tracking loop goes
//! on running the app's timers and posted work meanwhile. A status menu is
//! updated in place (`status_item.rs`), so by then the `NSMenuItem` may
//! stand for a newer item than the one the user chose: "Start" where they
//! clicked "Stop".
//!
//! * **The choice.** A run loop observer looks, before anything else runs
//!   in each pass of the tracking loop, whether the user has just chosen:
//!   the event AppKit handled last is a mouse button's release or a key
//!   that is not one for moving around, over a highlighted item; or the
//!   highlight is gone without the delegate having been told, which is the
//!   blink, whatever started it (an accessibility press has no event).
//! * **After it** nothing changes in the menu until it has closed: updates
//!   and state changes wait. Should the menu stay open after all (a
//!   release over an item that cannot be chosen, say), they go on after
//!   [`HOLD`].
//! * **Just before it.** An update may have been applied between the click
//!   and the moment AppKit took it from the queue. So the menu's earlier
//!   readings are kept for a while, each with its time, and the action
//!   reports the item the menu showed at the event's own time.

use std::cell::{Cell, RefCell};

use aluminium_core::protocol::MenuItemId;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventTrackingRunLoopMode, NSEventType, NSMenu, NSMenuItem,
};
use objc2_core_foundation::{
    kCFRunLoopCommonModes, CFRetained, CFRunLoop, CFRunLoopActivity, CFRunLoopObserver,
};
use objc2_foundation::{NSProcessInfo, NSRunLoop};

/// How long updates wait after a choice for the menu to close, in seconds.
/// AppKit takes about half of it.
pub(super) const HOLD: f64 = 1.0;

/// How long a reading of the menu is kept once another has replaced it, in
/// seconds: longer than an event waits in the queue.
const KEEP: f64 = 5.0;

/// What one native item stood for: its address, the item's id and whether
/// it was enabled.
pub(super) type Standing = (usize, MenuItemId, bool);

/// What the items of a menu on screen stood for, from `at` on.
struct Reading {
    at: f64,
    items: Vec<Standing>,
}

/// One opening of a status menu.
#[derive(Default)]
pub(super) struct MenuChoice {
    /// The time of the last event that is no choice still to be noted: the
    /// menu's opening, the release that opened it, or the last choice.
    spent: Cell<f64>,
    readings: RefCell<Vec<Reading>>,
    /// The menu (or submenu) with a highlighted item that can be chosen.
    highlighted: RefCell<Option<Retained<NSMenu>>>,
    /// The highlight has not blinked since it was set.
    steady: Cell<bool>,
    chosen_at: Cell<Option<f64>>,
    holding: Cell<bool>,
    observer: RefCell<Option<Observer>>,
}

/// A run loop observer, removed when dropped.
struct Observer(CFRetained<CFRunLoopObserver>);

impl Drop for Observer {
    fn drop(&mut self) {
        self.0.invalidate();
    }
}

/// The clock of events' timestamps.
pub(super) fn now() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

impl MenuChoice {
    /// The menu opens, its items standing for `items`. `each_pass` runs as
    /// each pass of the run loop begins, until it closes.
    pub(super) fn open(&self, items: Vec<Standing>, each_pass: impl Fn() + 'static) {
        self.spent.set(now());
        self.readings.borrow_mut().clear();
        self.highlighted.replace(None);
        self.chosen_at.set(None);
        self.holding.set(false);
        self.record(items);
        let block = block2::RcBlock::new(move |_: *mut CFRunLoopObserver, _| each_pass());
        // SAFETY: a repeating observer whose block matches the handler's
        // signature; it is only called on this thread's run loop.
        let observer = unsafe {
            CFRunLoopObserver::with_handler(
                None,
                CFRunLoopActivity::BeforeTimers.0 | CFRunLoopActivity::BeforeSources.0,
                true,
                // Before every other observer.
                isize::MIN,
                Some(&block),
            )
        };
        if let (Some(observer), Some(run_loop)) = (&observer, CFRunLoop::current()) {
            // SAFETY: the mode is Core Foundation's immutable constant; the
            // common modes include menu tracking.
            run_loop.add_observer(Some(observer), unsafe { kCFRunLoopCommonModes });
        }
        self.observer.replace(observer.map(Observer));
    }

    /// The menu closed. What it read and what was chosen stay, for the
    /// action still to come.
    pub(super) fn close(&self) {
        self.observer.replace(None);
        self.highlighted.replace(None);
    }

    /// The closed menu's action, if any, has been sent.
    pub(super) fn settle(&self) {
        self.readings.borrow_mut().clear();
        self.chosen_at.set(None);
        self.holding.set(false);
    }

    /// The menu on screen was updated: its items stand for `items` now.
    pub(super) fn record(&self, items: Vec<Standing>) {
        let at = now();
        let mut readings = self.readings.borrow_mut();
        readings.push(Reading { at, items });
        // All but the last one replaced more than `KEEP` ago.
        let stale = readings.iter().skip(1).take_while(|r| r.at < at - KEEP);
        let stale = stale.count();
        readings.drain(..stale);
    }

    /// `menu`, the status menu or a submenu, highlights `item`.
    pub(super) fn highlight(&self, menu: &NSMenu, item: Option<&NSMenuItem>) {
        let mut highlighted = self.highlighted.borrow_mut();
        if item.is_some_and(|item| !item.hasSubmenu()) {
            *highlighted = Some(objc2::Message::retain(menu));
            self.steady.set(true);
        } else if highlighted
            .as_deref()
            .is_some_and(|h| std::ptr::eq(h, menu))
        {
            *highlighted = None;
        }
    }

    /// Whether the user has chosen since the last look: updates wait from
    /// now on, for [`HOLD`] anew if they waited already.
    pub(super) fn look(&self, mtm: MainThreadMarker) -> bool {
        let event = NSApplication::sharedApplication(mtm)
            .currentEvent()
            .filter(|event| chooses(event) && event.timestamp() > self.spent.get());
        let highlighted = self.highlighted.borrow();
        // Over nothing to choose: the release of the click that opened the
        // menu, say. Or the release of the key that chose. It stays the
        // last event AppKit handled, and must not pass for a later choice.
        let released = |event: &NSEvent| event.r#type() == NSEventType::KeyUp;
        let spent =
            |event: &NSEvent| highlighted.is_none() || (self.holding.get() && released(event));
        if let Some(event) = event.as_deref().filter(|event| spent(event)) {
            self.spent.set(event.timestamp());
            return false;
        }
        let Some(menu) = highlighted.as_deref() else {
            return false;
        };
        let blinks = || self.steady.get() && menu.highlightedItem().is_none();
        let at = event.map(|event| event.timestamp());
        let Some(at) = at.or_else(|| blinks().then(now)) else {
            return false;
        };
        self.steady.set(false);
        self.spent.set(at);
        self.chosen_at.set(Some(at));
        self.holding.set(true);
        true
    }

    /// Whether the menu must stay as it is: the user has chosen from it.
    pub(super) fn holds(&self) -> bool {
        self.holding.get()
    }

    /// When the user last chose.
    pub(super) fn chosen_at(&self) -> Option<f64> {
        self.chosen_at.get()
    }

    /// The menu is still open `HOLD` after the choice: let updates in.
    pub(super) fn release(&self) {
        self.holding.set(false);
    }

    /// What the native item at `item` stood for when the user chose, if
    /// they did and it is one of this menu's.
    pub(super) fn chosen(&self, item: usize) -> Option<(MenuItemId, bool)> {
        let at = self.chosen_at.get()?;
        let readings = self.readings.borrow();
        let reading = readings.iter().rev().find(|r| r.at <= at);
        reading
            .or(readings.first())?
            .items
            .iter()
            .find(|(native, ..)| *native == item)
            .map(|&(_, id, enabled)| (id, enabled))
    }
}

/// Whether the user may just have chosen from an open menu of any kind: a
/// menu is tracking, and the event AppKit handled last chooses. For menus
/// other than status items', whose highlights nothing reports.
pub(super) fn just_chosen(mtm: MainThreadMarker) -> bool {
    let mode = NSRunLoop::currentRunLoop().currentMode();
    // SAFETY: AppKit's immutable constant.
    let tracking = mode.is_some_and(|mode| *mode == *unsafe { NSEventTrackingRunLoopMode });
    let event = NSApplication::sharedApplication(mtm).currentEvent();
    tracking && event.is_some_and(|event| chooses(&event) && now() - event.timestamp() < HOLD)
}

/// Whether `event`, over a highlighted item, chooses it. A key does unless
/// it is one for moving around or closing the menu.
fn chooses(event: &NSEvent) -> bool {
    /// Tab, Escape, Home, Page Up, End, Page Down and the arrows.
    const MOVES: [u16; 10] = [48, 53, 115, 116, 119, 121, 123, 124, 125, 126];
    match event.r#type() {
        NSEventType::LeftMouseUp | NSEventType::RightMouseUp | NSEventType::OtherMouseUp => true,
        NSEventType::KeyDown | NSEventType::KeyUp => !MOVES.contains(&event.keyCode()),
        _ => false,
    }
}

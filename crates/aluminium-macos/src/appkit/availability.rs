//! Checks for AppKit API newer than the oldest macOS this crate supports.
//!
//! Every call site that has a fallback for an older system asks here
//! rather than `respondsToSelector:` or `NSClassFromString` directly, so the
//! test driver can take the fallbacks on a current system
//! (`MacosTestDriver::pretend_legacy_macos`): with the pretence on, every
//! newer API reads as missing, as before macOS 26 (where
//! `NSGlassEffectView` does not exist) or earlier still
//! (`performAsCurrentDrawingAppearance:` and `hasDestructiveAction` are
//! macOS 11, `contentTintColor` and `controlAccentColor` macOS 10.14).

use std::cell::Cell;

use objc2::runtime::{AnyClass, Sel};
use objc2::Message;
use objc2_foundation::{NSClassFromString, NSObjectProtocol, NSString};

thread_local! {
    static LEGACY: Cell<bool> = const { Cell::new(false) };
}

/// Pretend (or stop pretending) that the newer API is missing.
pub(crate) fn pretend_legacy(on: bool) {
    LEGACY.with(|legacy| legacy.set(on));
}

pub(super) fn legacy() -> bool {
    LEGACY.with(Cell::get)
}

/// Whether `object` implements `selector` (and the system is not
/// pretending to predate it).
pub(super) fn responds<T: NSObjectProtocol + Message>(object: &T, selector: Sel) -> bool {
    !legacy() && object.respondsToSelector(selector)
}

/// Whether `class` itself implements the class method `selector`, such as a
/// system colour's (and the system is not pretending to predate it).
/// `AnyClass::responds_to` is no use for this: it asks about the class's
/// instances, so it says no to every class method.
pub(super) fn class_responds(class: &AnyClass, selector: Sel) -> bool {
    !legacy() && class.metaclass().responds_to(selector)
}

/// The class named `name`, if the system has it (and is not pretending
/// not to).
pub(super) fn class(name: &NSString) -> Option<&'static AnyClass> {
    if legacy() {
        None
    } else {
        NSClassFromString(name)
    }
}

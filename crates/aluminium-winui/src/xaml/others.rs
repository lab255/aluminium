//! What is done for other programs alone: screen readers, and whatever else listens by UI
//! Automation. One of them may go in the middle of it. That costs the one message, and never
//! the app, which goes on.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::Result;
use crate::bindings::*;

/// How many of these failed.
static LOST: AtomicUsize = AtomicUsize::new(0);

/// For tests, which fail by it.
#[doc(hidden)]
pub fn lost_for_others() -> usize {
    LOST.load(Ordering::SeqCst)
}

/// `done` was for other programs alone: if it failed it is counted, and the first time said.
pub(crate) fn for_others(done: Result<()>) {
    if let Err(why) = done {
        if LOST.fetch_add(1, Ordering::SeqCst) == 0 {
            eprintln!("aluminium-winui: not told to assistive technology: {why}");
        }
    }
}

/// Whether anybody listens for `event`.
pub(crate) fn hears(event: AutomationEvents) -> bool {
    AutomationPeer::ListenerExists(event).unwrap_or_else(|why| {
        for_others(Err(why));
        false
    })
}

pub(crate) fn raise(peer: &AutomationPeer, event: AutomationEvents) {
    for_others(peer.RaiseAutomationEvent(event));
}

/// Others are in `peer` than before.
pub(crate) fn raise_children(peer: &AutomationPeer) {
    let all = AutomationStructureChangeType::ChildrenInvalidated;
    for_others(peer.RaiseStructureChangedEvent(all, None));
}

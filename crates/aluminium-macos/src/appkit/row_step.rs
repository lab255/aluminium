//! Where the row step (`aluminium_core::rows::step`) runs on AppKit, beside
//! the end of the outermost [`Shared::apply`] (WAVE6.md §2.1).
//!
//! A native scroll or resize moves a clip view with no batch at all, so the
//! step runs then too, before the display pass that would show the rows:
//!
//! - as the clip view posts that its bounds (the wheel, the scroller, an
//!   accessibility scroll) or its frame changed, which is before layout;
//! - in an observer of the main run loop, as the loop is about to wait and as
//!   a run of it ends (one that handled a source or only polled never waits).
//!   Core Animation commits from an observer of the same activities, which
//!   AppKit's layout and drawing are part of; ours has the lower order, so it
//!   runs first.

use std::cell::OnceCell;
use std::rc::Rc;

use block2::RcBlock;
use objc2::sel;
use objc2_app_kit::{
    NSScrollView, NSViewBoundsDidChangeNotification, NSViewFrameDidChangeNotification,
};
use objc2_core_foundation::{
    kCFRunLoopCommonModes, CFIndex, CFRetained, CFRunLoop, CFRunLoopActivity, CFRunLoopObserver,
};
use objc2_foundation::NSNotificationCenter;

use super::app::Shared;
use super::delegate::AluDelegate;

/// Before Core Animation's commit, whose observer has order 2,000,000.
const OBSERVER_ORDER: CFIndex = 1_000_000;

/// The run loop's observer; it goes with the controller.
#[derive(Default)]
pub(super) struct RowStepObserver(OnceCell<CFRetained<CFRunLoopObserver>>);

impl Drop for RowStepObserver {
    fn drop(&mut self) {
        if let Some(observer) = self.0.get() {
            observer.invalidate();
        }
    }
}

/// Run the step as the main loop is about to wait or a run of it ends, in
/// every common mode (live resize, a menu and a modal alert run loops of
/// their own).
pub(super) fn observe_run_loop(shared: &Rc<Shared>) {
    let Some(main) = CFRunLoop::main() else {
        return;
    };
    let weak = Rc::downgrade(shared);
    let step = RcBlock::new(move |_: *mut CFRunLoopObserver, _: CFRunLoopActivity| {
        if let Some(shared) = weak.upgrade() {
            shared.run_row_step_outside_batch();
        }
    });
    // SAFETY: the default allocator; the observer copies the block, which is
    // called on the main thread only, where this runs too.
    let observer = unsafe {
        CFRunLoopObserver::with_handler(
            None,
            (CFRunLoopActivity::BeforeWaiting | CFRunLoopActivity::Exit).0,
            true,
            OBSERVER_ORDER,
            Some(&step),
        )
    };
    let Some(observer) = observer else { return };
    // SAFETY: CoreFoundation's immutable constant.
    let modes = unsafe { kCFRunLoopCommonModes };
    main.add_observer(Some(&observer), modes);
    let _ = shared.row_step_observer.0.set(observer);
}

/// Have the delegate told when `scroll`'s clip view moves or changes size.
pub(super) fn observe_clip(delegate: &AluDelegate, scroll: &NSScrollView) {
    let clip = scroll.contentView();
    clip.setPostsBoundsChangedNotifications(true);
    clip.setPostsFrameChangedNotifications(true);
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the selector is defined on `AluDelegate` and takes the
    // notification; the centre drops the observer when it deallocates, and
    // the names are AppKit's immutable constants.
    unsafe {
        for name in [
            NSViewBoundsDidChangeNotification,
            NSViewFrameDidChangeNotification,
        ] {
            center.addObserver_selector_name_object(
                delegate,
                sel!(aluClipChanged:),
                Some(name),
                Some(&clip),
            );
        }
    }
}

impl Shared {
    /// Run the row step, unless a batch is being applied: the outermost
    /// `apply` runs it once that is done.
    pub(super) fn run_row_step_outside_batch(self: &Rc<Self>) {
        let idle = self
            .state
            .try_borrow()
            .is_ok_and(|st| !st.applying && !st.quit);
        if idle {
            self.core.run_row_step();
            // The native tables' rounds (`table/`, W6-G).
            self.tables_step();
        }
    }
}

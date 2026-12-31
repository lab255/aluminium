//! `Event::EnvironmentChanged`: the user's accessibility and display
//! settings, from `NSWorkspace` and the accent colour.
//!
//! Read once after `init`'s batch, and again on
//! `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` (reduce
//! motion, increase contrast) and `NSSystemColorsDidChangeNotification`
//! (the accent colour); each change reports the whole environment when it
//! differs from the last report. macOS has no app-wide text-size setting,
//! so `text_scale` stays 1.0.
//!
//! `NSCurrentLocaleDidChangeNotification` reports the environment again even
//! though it is the same: the core re-reads `calendar_locale` then. So do
//! `NSSystemTimeZoneDidChangeNotification` and
//! `NSCalendarDayChangedNotification` (midnight, or a clock that was set):
//! today is another day, and a date picker shows which.

use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{Environment, Event, Rgba};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSColor, NSColorSpace, NSPreferredScrollerStyleDidChangeNotification, NSScroller,
    NSScrollerStyle, NSSystemColorsDidChangeNotification, NSWorkspace,
    NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
};
use objc2_foundation::{
    NSCalendarDayChangedNotification, NSCurrentLocaleDidChangeNotification, NSNotification,
    NSNotificationCenter, NSObjectProtocol, NSOperationQueue,
    NSSystemTimeZoneDidChangeNotification,
};

use super::app::Shared;

/// The platform's environment now.
pub(super) fn read() -> Environment {
    let workspace = NSWorkspace::sharedWorkspace();
    let mut environment = Environment::default();
    environment.reduce_motion = workspace.accessibilityDisplayShouldReduceMotion();
    environment.increase_contrast = workspace.accessibilityDisplayShouldIncreaseContrast();
    environment.accent = rgba(&NSColor::controlAccentColor());
    environment
}

pub(super) fn rgba(color: &NSColor) -> Option<Rgba> {
    let srgb = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Rgba::new(
        byte(srgb.redComponent()),
        byte(srgb.greenComponent()),
        byte(srgb.blueComponent()),
        byte(srgb.alphaComponent()),
    ))
}

/// A block observer: its notification centre and the token to remove.
type Observer = (
    Retained<NSNotificationCenter>,
    Retained<ProtocolObject<dyn NSObjectProtocol>>,
);

/// The notification observers; removed when dropped.
pub(super) struct EnvironmentObservers {
    tokens: Vec<Observer>,
    pub(super) scroller: Observer,
}

impl Drop for EnvironmentObservers {
    fn drop(&mut self) {
        for (center, token) in self.tokens.iter().chain([&self.scroller]) {
            // SAFETY: the token came from this centre's block observer.
            unsafe { center.removeObserver(token.as_ref()) };
        }
    }
}

impl Shared {
    /// Report the environment after `init`'s batch if it is not the
    /// default, and observe its changes.
    pub(super) fn start_environment(self: &Rc<Self>) {
        let weak: Weak<Self> = Rc::downgrade(self);
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(shared) = weak.upgrade() {
                shared.report_environment();
            }
        });
        let weak: Weak<Self> = Rc::downgrade(self);
        let locale_block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(shared) = weak.upgrade() {
                shared.follow_locale();
                let environment = shared.state.borrow().environment;
                shared.dispatch(Event::EnvironmentChanged(environment));
            }
        });
        let weak = Rc::downgrade(self);
        let scroller_block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if let Some(shared) = weak.upgrade() {
                shared.follow_scroller_style();
            }
        });
        let workspace_center = NSWorkspace::sharedWorkspace().notificationCenter();
        let default_center = NSNotificationCenter::defaultCenter();
        // SAFETY: the notification names are immutable strings exported by
        // AppKit; the block only upgrades a weak reference on the main
        // thread, where both centres post these notifications (no queue:
        // delivered on the posting thread).
        let tokens = unsafe {
            vec![
                (
                    workspace_center.clone(),
                    workspace_center.addObserverForName_object_queue_usingBlock(
                        Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                        None,
                        None,
                        &block,
                    ),
                ),
                (
                    default_center.clone(),
                    default_center.addObserverForName_object_queue_usingBlock(
                        Some(NSSystemColorsDidChangeNotification),
                        None,
                        None,
                        &block,
                    ),
                ),
                // Posted on the thread that changes the preference, or on
                // Foundation's own: the main queue brings it here.
                (
                    default_center.clone(),
                    default_center.addObserverForName_object_queue_usingBlock(
                        Some(NSCurrentLocaleDidChangeNotification),
                        None,
                        Some(&NSOperationQueue::mainQueue()),
                        &locale_block,
                    ),
                ),
                (
                    default_center.clone(),
                    default_center.addObserverForName_object_queue_usingBlock(
                        Some(NSSystemTimeZoneDidChangeNotification),
                        None,
                        Some(&NSOperationQueue::mainQueue()),
                        &locale_block,
                    ),
                ),
                (
                    default_center.clone(),
                    default_center.addObserverForName_object_queue_usingBlock(
                        Some(NSCalendarDayChangedNotification),
                        None,
                        Some(&NSOperationQueue::mainQueue()),
                        &locale_block,
                    ),
                ),
            ]
        };
        // SAFETY: AppKit's immutable notification name. The queue keeps
        // the weak controller and all access to the UI on the main thread.
        let token = unsafe {
            default_center.addObserverForName_object_queue_usingBlock(
                Some(NSPreferredScrollerStyleDidChangeNotification),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &scroller_block,
            )
        };
        self.state.borrow_mut().environment_observers = Some(EnvironmentObservers {
            tokens,
            scroller: (default_center, token),
        });
        // Catch a switch while the first windows were being built.
        self.follow_scroller_style();
        self.report_environment();
    }

    /// AppKit retiles its scroll views, but their documents are laid out
    /// by the core. Replacing metrics resets even a previously reserved
    /// gutter when the new scroller overlays the content.
    pub(super) fn follow_scroller_style(self: &Rc<Self>) {
        if self.state.borrow().applying {
            self.scroller_style_pending.set(true);
            return;
        }
        let mtm = self.state.borrow().mtm;
        self.set_scroller_style(NSScroller::preferredScrollerStyle(mtm));
    }

    pub(super) fn set_scroller_style(self: &Rc<Self>, style: NSScrollerStyle) {
        let mtm = self.state.borrow().mtm;
        let scroll = super::metrics::scroll_metrics(mtm, style);
        if self.core.metrics().scroll_metrics() == scroll {
            return;
        }
        if let Some(metrics) = &self.metrics {
            let mut metrics = metrics.clone();
            metrics.scroll = scroll;
            self.core.set_metrics(metrics);
        } else {
            self.core
                .set_metrics(super::metrics::ConformanceMetrics::new(mtm, scroll));
        }
        self.apply(self.core.flush());
    }

    /// Report the environment if it differs from the last report (the
    /// default before the first). The test driver's simulated environment
    /// holds while it is set.
    pub(super) fn report_environment(self: &Rc<Self>) {
        let environment = {
            let st = self.state.borrow();
            if st.environment_simulated {
                return;
            }
            let environment = read();
            if environment == st.environment {
                return;
            }
            environment
        };
        self.send_environment(environment);
    }

    /// Record and report `environment`.
    pub(super) fn send_environment(self: &Rc<Self>, environment: Environment) {
        self.state.borrow_mut().environment = environment;
        self.dispatch(Event::EnvironmentChanged(environment));
    }
}

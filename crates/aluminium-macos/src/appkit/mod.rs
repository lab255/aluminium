//! The AppKit implementation of the Aluminium backend contract.
//!
//! Architecture: a single [`Shared`](app::Shared) controller (`Rc`) owns the
//! [`UiCore`](aluminium_core::UiCore) plus a flat `WidgetId -> native view`
//! map. One Objective-C delegate object
//! ([`AluDelegate`](delegate::AluDelegate)) receives every target/action
//! callback, text-field delegate notification, and window delegate callback,
//! translates it into a protocol [`Event`](aluminium_core::Event), and feeds
//! it to the core; the returned mutation batch is applied synchronously, all
//! on the main thread.
//!
//! Module map:
//!
//! * [`app`] — the backend entry point, the controller, batch application.
//! * [`window`] — windows, the flipped root view, appearance reporting.
//! * [`delegate`] — the Objective-C delegate that turns callbacks into events.
//! * [`menu`] — the main menu bar, standard or the app's.
//! * [`context_menu`] — context menu requests and presentation.
//! * [`dialog`] — alerts and open and save panels, app-modal or as sheets.
//! * [`widget`] — the native widget handle, creation, props, destruction.
//! * One module per widget family: [`text`] (labels and text entry),
//!   [`button`] (buttons, checkboxes, switches), [`choice`] (selects, radio
//!   groups), [`range`] (sliders, progress bars, number inputs), [`image`],
//!   [`surface`], and [`container`] (scroll views, dividers, placeholders).
//! * [`focus`] and [`keyboard`] — the focus and the keys; [`behind`] — what
//!   a modal surface keeps them from.
//! * [`color`] — colour conversion.
//! * [`wake`] — the cross-thread waker and the app's life without windows.
//! * [`pointer`] — pointer events with capture, and cursors; [`shape`] —
//!   `Shape` on a `CAShapeLayer`.
//! * [`animation`] — transactions; [`environment`] — the user's
//!   accessibility and display settings.
//! * The app-level kinds (WS-4 Phase E): [`web_view`] (`WKWebView`),
//!   [`log_view`], [`status_item`] (`NSStatusItem`), and [`services`]
//!   (the clipboard, opening URLs, the activation policy).

use std::fmt;

use aluminium_core::protocol::Rect;
use objc2_foundation::{NSPoint, NSRect, NSSize};

mod a11y;
mod animation;
mod app;
mod app_alert;
mod availability;
mod ax_dump;
mod behind;
mod button;
mod cell_grid;
mod choice;
mod color;
mod container;
mod context_menu;
mod cues;
mod delegate;
mod dialog;
mod downloads;
mod driver;
mod driver_kinds;
mod environment;
mod focus;
mod hover;
mod icons;
mod image;
mod keyboard;
mod locale;
mod log_view;
mod menu;
mod menu_tracking;
mod metrics;
mod pickers;
mod pointer;
mod range;
mod row_step;
mod services;
mod shape;
mod sidebar;
mod split;
mod status_item;
mod status_popover;
mod surface;
mod surface_role;
mod table;
mod text;
mod toolbar;
mod wake;
mod web_view;
mod widget;
mod window;
mod window_controls;

pub use app::MacosBackend;
pub use driver::MacosTestDriver;
pub use log_view::LogStats;

/// Stand-in for an unbounded extent. Large enough for any real document,
/// small enough to stay numerically safe as a `CGFloat`.
const UNBOUNDED: f64 = 1.0e6;

/// Contract-violation handling: loud in debug, ignored (logged) in release.
fn violation(args: fmt::Arguments<'_>) {
    if cfg!(debug_assertions) {
        panic!("aluminium-macos: protocol violation: {args}");
    } else {
        eprintln!("aluminium-macos: ignoring protocol violation: {args}");
    }
}

fn ns_rect(frame: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(f64::from(frame.x), f64::from(frame.y)),
        NSSize::new(f64::from(frame.width), f64::from(frame.height)),
    )
}

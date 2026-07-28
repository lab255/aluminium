//! Responsive-layout hooks: window size and breakpoints as reactive values.
//!
//! Combine with [`crate::view::Dyn`] to adapt structure to size:
//!
//! ```ignore
//! Dyn::new(|| match use_breakpoint().get() {
//!     Breakpoint::Compact => phone_layout(),
//!     _ => desktop_layout(),
//! })
//! ```

use crate::protocol::Size;
use crate::reactive::{memo, Memo, Signal};

/// Size classes shared by desktop and mobile targets. Thresholds follow
/// common adaptive-design guidance (600 / 1000 logical points).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Breakpoint {
    /// Phones, narrow panes (< 600 pt wide).
    Compact,
    /// Tablets portrait, split views (600–999 pt).
    Medium,
    /// Desktop, tablets landscape (≥ 1000 pt).
    Expanded,
}

impl Breakpoint {
    pub fn from_width(width: f32) -> Self {
        if width < 600.0 {
            Breakpoint::Compact
        } else if width < 1000.0 {
            Breakpoint::Medium
        } else {
            Breakpoint::Expanded
        }
    }
}

/// The current window's content size as a reactive signal (read-only by
/// convention). Only callable while building UI (inside a window's content
/// builder or a `Dyn` rebuild).
///
/// # Panics
/// Panics when called outside UI building.
pub fn use_window_size() -> Signal<Size> {
    crate::runtime::current_window_size()
        .expect("use_window_size() must be called while building a window's UI")
}

/// The current window's [`Breakpoint`] as a memo: dependents re-run only
/// when the breakpoint actually changes, not on every resize pixel.
pub fn use_breakpoint() -> Memo<Breakpoint> {
    let size = use_window_size();
    memo(move || Breakpoint::from_width(size.get().width))
}

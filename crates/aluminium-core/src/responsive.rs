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
    /// The end of [`Breakpoint::Compact`], in logical points: a width below
    /// it is compact, a width of exactly this is [`Breakpoint::Medium`].
    /// Components that collapse at compact width (a navigation split's
    /// sidebar) compare against it.
    pub const COMPACT_MAX: f32 = 600.0;
    /// The end of [`Breakpoint::Medium`], in logical points: a width of
    /// this or more is [`Breakpoint::Expanded`].
    pub const MEDIUM_MAX: f32 = 1000.0;

    /// The breakpoint of a window `width` points wide.
    pub fn from_width(width: f32) -> Self {
        if width < Self::COMPACT_MAX {
            Breakpoint::Compact
        } else if width < Self::MEDIUM_MAX {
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

#[cfg(test)]
mod tests {
    use super::Breakpoint;

    #[test]
    fn breakpoint_constants_are_the_thresholds_from_width_uses() {
        assert_eq!(Breakpoint::COMPACT_MAX, 600.0);
        assert_eq!(Breakpoint::MEDIUM_MAX, 1000.0);
        let below = Breakpoint::COMPACT_MAX - 0.5;
        assert_eq!(Breakpoint::from_width(below), Breakpoint::Compact);
        assert_eq!(
            Breakpoint::from_width(Breakpoint::COMPACT_MAX),
            Breakpoint::Medium
        );
        assert_eq!(
            Breakpoint::from_width(Breakpoint::MEDIUM_MAX - 0.5),
            Breakpoint::Medium
        );
        assert_eq!(
            Breakpoint::from_width(Breakpoint::MEDIUM_MAX),
            Breakpoint::Expanded
        );
    }
}

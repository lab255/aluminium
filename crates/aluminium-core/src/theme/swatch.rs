//! The colour picker's one component style of its own (`WAVE6.md` §5.5).

use super::components::{ComponentStyle, StateStyle};
use super::{ColorToken as T, MetricToken as M};

/// A colour to choose. At rest the border is the colour's own edge, so that
/// a colour like the window's still has one. The `selected` and `focused`
/// borders are drawn around it, clear of the colour, where they read against
/// the window: half a focus ring in the ring's colour for the chosen one,
/// a whole one in the text's colour for the one with the focus, so that the
/// two are told apart where a theme's focus ring is the colour of its text.
#[inline(never)]
pub(super) fn swatch() -> ComponentStyle {
    ComponentStyle {
        rest: StateStyle::default()
            .radius(M::RadiusSmall)
            .border(T::Separator, M::BorderWidth),
        selected: StateStyle::default().border(T::FocusRing, M::FocusRingWidth.times(0.5)),
        focused: StateStyle::default().border(T::Label, M::FocusRingWidth),
        ..ComponentStyle::default()
    }
}

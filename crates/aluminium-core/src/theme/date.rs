//! The calendar's one component style of its own (`WAVE6.md` §4.5).

use super::components::{ComponentStyle, StateStyle};
use super::{ColorToken as T, MetricToken as M};

/// A day of a month: a list row's washes while the pointer is on it, a
/// list row's selection colours while it is the chosen day (the system
/// accent under white text misses 4.5:1). The focused day has a border of its
/// own, in the focus ring's colour, so the ring sits on the day's edge.
///
/// A day that cannot be chosen is `disabled`; should it be the value all
/// the same (the app set it), it keeps a fill that says so.
#[inline(never)]
pub(super) fn calendar_day() -> ComponentStyle {
    ComponentStyle {
        rest: StateStyle::default()
            .foreground(T::Label)
            .radius(M::RadiusSmall),
        hover: StateStyle::default().background(T::FillHover),
        pressed: StateStyle::default().background(T::FillPressed),
        selected: StateStyle::default()
            .background(T::SelectedBackground)
            .foreground(T::SelectedLabel),
        focused: StateStyle::default().border(T::FocusRing, M::FocusRingWidth),
        disabled: StateStyle::default().foreground(T::TertiaryLabel),
        selected_disabled: StateStyle::default()
            .background(T::FillPressed)
            .foreground(T::SecondaryLabel),
        ..ComponentStyle::default()
    }
}

//! The table's one component style of its own (`WAVE6.md` §3, "Look"),
//! and when a table is sent a drawn look.

use super::components::{ComponentStyle, StateStyle};
use super::{ColorToken as T, MetricToken as M, Platform, Space, Theme, TypeStyle};

/// A table's column header row: secondary text on the control background,
/// with a hairline separator under it. A clickable header washes on hover
/// and press as a list row does; the sorted column's title is the label's
/// colour, so it stands out from the others.
#[inline(never)]
pub(super) fn table_header() -> ComponentStyle {
    ComponentStyle {
        rest: StateStyle::default()
            .background(T::ControlBackground)
            .foreground(T::SecondaryLabel)
            .border(T::Separator, M::StrokeHairline),
        hover: StateStyle::default().background(T::FillHover),
        pressed: StateStyle::default().background(T::FillPressed),
        selected: StateStyle::default().foreground(T::Label),
        disabled: StateStyle::default().foreground(T::TertiaryLabel),
        ..ComponentStyle::default()
    }
}

/// The least height of a table's column header, in points.
pub const TABLE_HEADER_MIN: f32 = 32.0;

/// The height of a table's column header, in points: one line of `body`
/// (the theme's `TextRole::Body`, which the header's titles use) with
/// `Space::Sm` above and below, at least [`TABLE_HEADER_MIN`].
///
/// The contract for every backend: a table with `TableModel::header`
/// draws its header this tall inside its frame, and its rows' viewport is
/// the frame less this height. The headless reference counts it the same
/// way, so rows in view agree (W6-F; AppKit's `NSTableHeaderView` and
/// GTK's column view header are sized to it in W6-G and W6-I).
pub fn table_header_height(theme: &Theme, body: &TypeStyle) -> f32 {
    (body.line_height + 2.0 * theme.space(Space::Sm)).max(TABLE_HEADER_MIN)
}

/// Whether a table drawn on `platform` under `theme` is sent a
/// `TableLook`: when the theme is not the platform's own preset (a kit,
/// another platform's preset), and always on Win32, which draws its rows.
/// The platform's own table draws the platform's own theme.
pub fn sends_table_look(theme: &Theme, platform: Platform) -> bool {
    platform == Platform::Windows || theme.native_palette != Some(platform)
}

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

/// The height of a table's column header under a macOS theme: AppKit's
/// own `NSTableHeaderView`, whose titles keep AppKit's font. AppKit draws
/// the header's line for this height and lets the rows start under it; in
/// a taller header the line stood above the edge, a second one was drawn
/// at it, and the first row was partly hidden beneath it (W6-BF).
const TABLE_HEADER_MACOS: f32 = 28.0;

/// The height of a table's column header, in points: one line of `body`
/// (the theme's `TextRole::Body`, which the header's titles use) with
/// `Space::Sm` above and below, at least [`TABLE_HEADER_MIN`]. A macOS
/// theme's is AppKit's own height, 28 points.
///
/// The contract for every backend: a table with `TableModel::header`
/// draws its header this tall inside its frame, and its rows' viewport is
/// the frame less this height. The headless reference counts it the same
/// way, so rows in view agree (W6-F; GTK's column view header is sized to
/// it in W6-I). On macOS the header keeps AppKit's height under every
/// theme.
pub fn table_header_height(theme: &Theme, body: &TypeStyle) -> f32 {
    if theme.idiom.platform == Platform::MacOS {
        return TABLE_HEADER_MACOS;
    }
    (body.line_height + 2.0 * theme.space(Space::Sm)).max(TABLE_HEADER_MIN)
}

/// The space, in points, between a row's leading and trailing edges and
/// what is in it: a list's or sidebar's row, a table's cells and its
/// header's titles, and the captions over a sidebar's rows, which start
/// where the rows' icons do. Every backend that draws a row reads it here,
/// so they stay in line (POL-2).
///
/// [`Space::Sm`], or [`Space::Md`] on Windows, where the selection marker
/// stands inside the focus ring and needs the room. A theme that gives
/// `Components::list_row` (or `sidebar_row`) a padding of its own has that
/// padding's leading edge instead.
pub fn row_inset(theme: &Theme, sidebar: bool) -> f32 {
    let (row, stock) = if sidebar {
        (
            &theme.components.sidebar_row,
            super::components::stock_rows().1,
        )
    } else {
        (
            &theme.components.list_row,
            super::components::stock_rows().0,
        )
    };
    match row.rest.padding {
        Some(padding) if Some(padding) != stock.rest.padding => padding.resolve(theme).left,
        _ if theme.idiom.platform == Platform::Windows => theme.space(Space::Md),
        _ => theme.space(Space::Sm),
    }
}

/// Whether a table drawn on `platform` under `theme` is sent a
/// `TableLook`: when the theme is not the platform's own preset (a kit,
/// another platform's preset), and always on Win32, which draws its rows.
/// The platform's own table draws the platform's own theme. A backend on
/// Windows that has a look of its own is sent less
/// ([`PlatformMetrics::own_table_look`](crate::metrics::PlatformMetrics::own_table_look)).
pub fn sends_table_look(theme: &Theme, platform: Platform) -> bool {
    platform == Platform::Windows || theme.native_palette != Some(platform)
}

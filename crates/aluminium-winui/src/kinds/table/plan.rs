//! What a table shows now: where each fill, line, icon and text goes, and in
//! which colour. Plain data, worked out from the core's state of the table and
//! tested on every system; `parts.rs` gives it to XAML.

use aluminium_core::protocol::{
    CellKey, CellTone, ColorValue, CornerRadii, Figures, HostedPlacement, Icon, Rect, Rgba,
    RowRange, RowSeparators, SortDirection, TableCell, TableIcon, TableLook, TableModel,
    TableSemantics, TableStyle, TextAlign, TextMeasurer, TextStyle, Truncation,
};
use aluminium_core::rows::TableState;
use aluminium_core::theme::{FocusRingBands, TextRole, ThemeSnapshot, TypeStyle};
use aluminium_windows::table_rules::{ring_row, Measures, RowState, SORT_MARK};

use super::columns::Head;
use crate::kinds::middle;

/// How far in from the edge a scroll bar of WinUI's comes, at its widest.
pub(crate) const BAR: f32 = 13.0;

/// What the table takes from its theme and its window.
#[derive(Clone, PartialEq, Debug)]
pub struct Dress {
    /// With colours that are known, no system's by name.
    pub sizes: Measures,
    pub body: TextStyle,
    pub digits: TextStyle,
    pub detail: TextStyle,
    /// How far in from an edge a focus ring reaches, points.
    pub ring: f32,
    /// Pixels for a point.
    pub scale: f64,
    pub high_contrast: bool,
    /// The count of the core's fonts: the same family may have another face.
    pub fonts: u64,
}

impl Dress {
    pub fn of(theme: &ThemeSnapshot, model: &TableModel, scale: f64, high_contrast: bool) -> Self {
        let body = text_style(theme.type_style(TextRole::Body));
        let mut digits = body.clone();
        digits.figures = Figures::Tabular;
        Self {
            sizes: Measures::of(theme, model.header, model.style == TableStyle::Sidebar),
            digits,
            body,
            detail: text_style(theme.type_style(TextRole::Footnote)),
            ring: FocusRingBands::within(&theme.theme().metrics).depth(),
            scale,
            high_contrast,
            fonts: aluminium_core::fonts::generation(),
        }
    }

    /// The nearest place at which a pixel begins.
    fn snap(&self, at: f64) -> f64 {
        (at * self.scale).round() / self.scale
    }

    /// At least a pixel, and whole ones.
    fn line(&self, width: f32) -> f64 {
        (f64::from(width) * self.scale).round().max(1.0) / self.scale
    }
}

/// As the core measures and the label draws it: with the font's own lines.
fn text_style(of: TypeStyle) -> TextStyle {
    let mut style = TextStyle::new(of.size);
    style.weight = of.weight;
    style.family = of.family;
    style.figures = of.figures;
    style
}

/// A colour of WinUI's by its name, which follows the theme, or one of the
/// app's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ink {
    Theme(&'static str),
    App(Rgba),
}

/// In points: left, top, width and height.
pub type Area = (f64, f64, f64, f64);

#[derive(Clone, PartialEq, Debug)]
pub struct Fill {
    pub area: Area,
    pub radius: f32,
    pub ink: Ink,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Sign {
    pub at: (f64, f64),
    pub side: f64,
    pub icon: Icon,
    pub ink: Ink,
}

/// The row or the column it is of, and which of its texts it is: one that is
/// shown again is the same element.
pub type Key = (u64, usize, u8);

#[derive(Clone, PartialEq, Debug)]
pub struct Words {
    pub key: Key,
    /// Where its first line begins.
    pub at: (f64, f64),
    pub width: f64,
    pub text: String,
    pub style: TextStyle,
    pub ink: Ink,
    pub align: TextAlign,
    pub lines: u8,
    /// Cut at its end, with an ellipsis, where it is too long.
    pub ends: bool,
}

/// From back to front.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Plan {
    pub fills: Vec<Fill>,
    /// What marks a selected row, and the lines.
    pub marks: Vec<Fill>,
    pub signs: Vec<Sign>,
    pub words: Vec<Words>,
    /// How many of the rows in view are not there yet.
    pub blank: usize,
}

/// The colours of one row.
#[derive(Clone, Copy, PartialEq, Debug)]
struct RowInks {
    background: Option<Ink>,
    title: Ink,
    detail: Ink,
}

/// Whose colours the table has.
#[derive(Clone, Copy)]
enum Look<'t> {
    /// WinUI's for its own lists.
    Own {
        high_contrast: bool,
    },
    App(&'t TableLook),
}

/// `color`, which the content has looked up.
fn known(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(color) => color,
        _ => Rgba::new(0, 0, 0, 0),
    }
}

fn seen(color: ColorValue) -> Option<Ink> {
    let color = known(color);
    (color.a > 0).then_some(Ink::App(color))
}

const TEXT: Ink = Ink::Theme("TextFillColorPrimaryBrush");
const QUIET: Ink = Ink::Theme("TextFillColorSecondaryBrush");
const LINE: Ink = Ink::Theme("DividerStrokeColorDefaultBrush");

impl<'t> Look<'t> {
    fn of(table: &'t TableState, dress: &Dress) -> Self {
        match &table.look {
            Some(look) => Self::App(look),
            None => Self::Own {
                high_contrast: dress.high_contrast,
            },
        }
    }

    fn row(self, state: RowState) -> RowInks {
        let high = match self {
            Self::App(look) => {
                let row = state.colors(look);
                return RowInks {
                    background: seen(row.background),
                    title: Ink::App(known(row.title)),
                    detail: Ink::App(known(row.detail)),
                };
            }
            Self::Own { high_contrast } => high_contrast,
        };
        let (background, title) = match state {
            RowState::Rest => (None, "ListViewItemForeground"),
            // WinUI has no such list. In high contrast a fill means more.
            RowState::Alternate => (
                (!high).then_some("SubtleFillColorTertiaryBrush"),
                "ListViewItemForeground",
            ),
            RowState::Hovered => (
                Some("ListViewItemBackgroundPointerOver"),
                "ListViewItemForegroundPointerOver",
            ),
            RowState::Selected | RowState::Unfocused => (
                Some("ListViewItemBackgroundSelected"),
                "ListViewItemForegroundSelected",
            ),
            RowState::Disabled => (None, "TextFillColorDisabledBrush"),
        };
        let title = Ink::Theme(title);
        RowInks {
            background: background.map(Ink::Theme),
            title,
            // Each fill of high contrast has one colour that can be read on it.
            detail: match state {
                RowState::Disabled => title,
                _ if high => title,
                _ => QUIET,
            },
        }
    }

    fn line(self) -> Option<Ink> {
        match self {
            Self::App(look) => seen(look.separator),
            Self::Own { .. } => Some(LINE),
        }
    }

    fn line_width(self, dress: &Dress) -> f64 {
        dress.line(match self {
            Self::App(look) => look.separator_width,
            Self::Own { .. } => 1.0,
        })
    }

    fn marker(self, dress: &Dress, focused: bool) -> Option<Ink> {
        match (self, focused) {
            (Self::Own { .. }, _) => Some(Ink::Theme("ListViewItemSelectionIndicatorBrush")),
            (_, true) => dress.sizes.indicator_selected.and_then(seen),
            (_, false) => dress.sizes.indicator_unfocused.and_then(seen),
        }
    }
}

/// What the table around its rows looks like. `None`: WinUI's own look.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Face {
    pub background: Rgba,
    pub border: Rgba,
    pub width: f32,
    pub radius: f32,
}

impl Face {
    pub fn of(look: &TableLook) -> Self {
        Self {
            background: known(look.background),
            border: known(look.border),
            width: look.border_width.max(0.0),
            radius: look.corner_radius,
        }
    }
}

/// `ControlCornerRadius`.
const CORNER: f32 = 4.0;

/// How far in from its row a fill of WinUI's is, sideways and up or down. A
/// sidebar has room around its rows.
fn margin(look: Look, model: &TableModel) -> (f64, f64) {
    match (look, model.style) {
        (Look::App(_), _) | (_, TableStyle::Sidebar) => (0.0, 0.0),
        _ => (4.0, 2.0),
    }
}

/// The rows in view, from the top of the table.
pub fn rows(
    table: &TableState,
    dress: &Dress,
    is_enabled: bool,
    is_focused: bool,
    pressed: Option<u32>,
    measure: &dyn TextMeasurer,
) -> Plan {
    let mut plan = Plan::default();
    let (Some(model), Some(range)) = (table.model.as_ref(), table.visible()) else {
        return plan;
    };
    let look = Look::of(table, dress);
    let (width, _) = table.viewport();
    let from = f64::from(dress.sizes.header) - table.offset();
    let (aside, above) = margin(look, model);
    let radius = match look {
        Look::App(look) => look.row_radius,
        Look::Own { .. } => CORNER,
    };
    for index in range.first..range.first + range.count {
        let top = from + table.top_of(index);
        let bottom = dress.snap(top + f64::from(table.height_of(index)));
        let top = dress.snap(top);
        let row = table.row(index);
        let enabled = is_enabled && row.is_none_or(|row| row.enabled);
        let state = RowState::of(table, index, enabled, is_focused, pressed);
        let inks = look.row(state);
        if let Some(ink) = inks.background {
            plan.fills.push(Fill {
                area: (
                    aside,
                    top + above,
                    (width - 2.0 * aside).max(0.0),
                    (bottom - top - 2.0 * above).max(0.0),
                ),
                radius,
                ink,
            });
        }
        if let (true, Some((w, h, radius)), Some(ink)) = (
            state.is_selected(),
            dress.sizes.indicator,
            look.marker(dress, is_focused),
        ) {
            let (w, h) = (dress.line(w), dress.line(h).min(bottom - top));
            // Inside a focus ring, there or not.
            let left = aside.max(dress.ring.into());
            plan.marks.push(Fill {
                area: (dress.snap(left), dress.snap((top + bottom - h) / 2.0), w, h),
                radius,
                ink,
            });
        }
        if model.separators == RowSeparators::Lines && index + 1 < table.count {
            let high = look.line_width(dress);
            plan.marks.extend(look.line().map(|ink| Fill {
                area: (0.0, bottom - high, width, high),
                radius: 0.0,
                ink,
            }));
        }
        // One that is not there yet has its place, its fill, and no more.
        let Some(row) = row else {
            plan.blank += 1;
            continue;
        };
        let mut right = -table.sideways();
        for (column, (cell, spec)) in row.cells.iter().zip(&model.columns).enumerate() {
            let left = right;
            right += f64::from(table.width_of(column));
            if right > 0.0 && left < width {
                let place = Place {
                    key: (row.id.0, column),
                    sides: (left, right),
                    ends: (top, bottom),
                    align: spec.align,
                };
                cell_of(&mut plan, cell, &place, inks, dress, measure);
            }
        }
    }
    plan
}

/// The row at `at` of the table, whose header is `header` high. `None`: on the
/// header, under the last row, outside, or on the bar.
pub fn row_at(table: &TableState, header: f64, (x, y): (f64, f64)) -> Option<u32> {
    let (width, height) = table.viewport();
    let free = match table.max_offset() > 0.0 {
        true => width - f64::from(BAR),
        false => width,
    };
    let y = y - header;
    let inside = (0.0..free).contains(&x) && (0.0..height).contains(&y);
    table.row_at(y).filter(|_| inside)
}

/// Where what is in cell `key` goes, in the table: all of the cell, or behind its text
/// at the end, in the middle of the row. Of any row that is there, in view or not.
pub fn cell_at(table: &TableState, dress: &Dress, key: CellKey) -> Option<(f64, f64)> {
    let (row, column) = (table.index_of(key.row)?, table.column_at(key.column)?);
    let hosted = table.row(row)?.cells.get(column)?.hosted?;
    let left = table.column_x(key.column) - table.sideways();
    let top = f64::from(dress.sizes.header) + table.top_of(row) - table.offset();
    let (left, top) = match hosted.placement {
        HostedPlacement::Fill => (left, top),
        _ => {
            let free = table.width_of(column) - dress.sizes.pad - hosted.width;
            let above = f64::from(table.height_of(row) - hosted.height) / 2.0;
            (left + f64::from(free.max(0.0)), dress.snap(top) + above)
        }
    };
    Some((dress.snap(left), dress.snap(top)))
}

/// In which order the cells are read. The ones of rows that are gone come last.
pub fn cell_rank(table: &TableState, key: CellKey) -> (u32, usize, u32) {
    let row = table.index_of(key.row).unwrap_or(u32::MAX);
    let column = table.column_at(key.column).unwrap_or(usize::MAX);
    (row, column, key.mount)
}

/// Whether the row of cell `key` is in view, if only in part.
pub fn is_in_view(table: &TableState, key: CellKey) -> bool {
    let row = table.index_of(key.row);
    row.is_some_and(|row| is_row_in_view(table, row))
}

pub fn is_row_in_view(table: &TableState, row: u32) -> bool {
    let shows = |range: RowRange| row >= range.first && row - range.first < range.count;
    table.visible().is_some_and(shows)
}

/// How far a table has to scroll, sideways and down, to show the widget at `frame` in
/// cell `key`: its row, if that fits into the view, and the widget. One that is wider
/// than the view fills it, with `part` of it, from its left edge, in view.
pub fn to_show(
    table: &TableState,
    dress: &Dress,
    key: CellKey,
    frame: &Rect,
    part: (f32, f32),
) -> Option<(f64, f64)> {
    let (left, top) = cell_at(table, dress, key)?;
    let row = table.index_of(key.row)?;
    let (width, height) = table.viewport();
    let (x, wide) = (left + f64::from(frame.x), f64::from(frame.width));
    let across = match wide <= width {
        true => least(width, x, wide),
        false => {
            let caret = least(width, x + f64::from(part.0), f64::from(part.1));
            caret.clamp(x, x + wide - width)
        }
    };
    let high = f64::from(table.height_of(row));
    let down = match high <= height {
        true => least(height, table.top_of(row) - table.offset(), high),
        false => {
            let at = top - f64::from(dress.sizes.header) + f64::from(frame.y);
            least(height, at, frame.height.into())
        }
    };
    Some((across, down))
}

/// The least way to show what begins at `start`, from the edge of a view `page` long.
/// Of what is longer than that, its start.
fn least(page: f64, start: f64, extent: f64) -> f64 {
    if start < 0.0 {
        start
    } else {
        (start + extent - page).min(start).max(0.0)
    }
}

/// Whose menu is asked for, and where: for the row under the pointer, `at`, or by
/// the keyboard (`None`) for the one it moves from. In the table, and in its view.
pub fn menu_at(
    table: &TableState,
    header: f64,
    at: Option<(f64, f64)>,
) -> (Option<u32>, (f64, f64)) {
    let (width, height) = table.viewport();
    if let Some((x, y)) = at {
        // No bar is in the way of a menu.
        let row = (y >= header).then(|| table.row_at(y - header));
        return (row.flatten(), (x, y));
    }
    let Some(lead) = table.lead.filter(|lead| *lead < table.count) else {
        return (None, (width / 2.0, (header + height) / 2.0));
    };
    let middle = table.top_of(lead) - table.offset() + f64::from(table.height_of(lead)) / 2.0;
    (Some(lead), (4.0, header + middle.clamp(0.0, height)))
}

/// Where the focus ring is, in the table, and its corners. `title`: the keyboard is in
/// the header, at this column. `around`: of a ring round all of it.
pub fn ring(
    table: &TableState,
    dress: &Dress,
    title: Option<usize>,
    around: CornerRadii,
) -> (Rect, CornerRadii) {
    let header = f64::from(dress.sizes.header);
    let (width, height) = table.viewport();
    let whole = Rect {
        x: 0.0,
        y: 0.0,
        width: width as f32,
        height: (header + height) as f32,
    };
    let look = Look::of(table, dress);
    let Some(model) = table.model.as_ref() else {
        return (whole, around);
    };
    let frame = |x: f64, y: f64, right: f64, bottom: f64| Rect {
        x: x as f32,
        y: y as f32,
        width: (right - x).max(0.0) as f32,
        height: (bottom - y).max(0.0) as f32,
    };
    if let Some(title) = title {
        let left: f64 = (0..title).map(|i| f64::from(table.width_of(i))).sum();
        let left = left - table.sideways();
        let right = dress.snap(left + f64::from(table.width_of(title)));
        let (left, right) = (dress.snap(left).max(0.0), right.min(width));
        // Rounder in a corner of the table.
        let corner = match look {
            Look::App(look) => look.corner_radius.max(CORNER),
            Look::Own { .. } => CORNER,
        };
        let at = |touches: bool| if touches { corner } else { CORNER };
        let radii = CornerRadii {
            top_left: at(left <= 0.0),
            top_right: at(right >= width),
            ..CornerRadii::all(CORNER)
        };
        return (frame(left, 0.0, right, header), radii);
    }
    let Some(row) = ring_row(table, dress.scale) else {
        // The core knows nothing of WinUI's card.
        let is_card = matches!(look, Look::Own { .. }) && model.semantics == TableSemantics::Table;
        return match is_card {
            true => (whole, CornerRadii::all(CORNER)),
            false => (whole, around),
        };
    };
    let top = header + table.top_of(row) - table.offset();
    let bottom = dress.snap(top + f64::from(table.height_of(row)));
    let top = dress.snap(top);
    let look = match look {
        Look::App(look) => look,
        Look::Own { .. } => {
            // Round its fill, and not over what marks it, as far as the row has room.
            let (aside, above) = margin(look, model);
            let out = f64::from(dress.ring);
            let (x, y) = ((aside - out).max(0.0), (above - out).max(0.0));
            let radius = CORNER + (above - y) as f32;
            let frame = frame(x, top + y, width - x, bottom - y);
            return (frame, CornerRadii::all(radius));
        }
    };
    // Short of the bar, and rounder where the row fills a corner of the table.
    let right = match table.max_offset() > 0.0 {
        true => width - f64::from(BAR),
        false => width,
    };
    let own = look.row_radius.max(4.0);
    let corner = CornerRadii::all(look.corner_radius)
        .fitted(whole.width, whole.height)
        .bottom_left
        .max(own);
    let at = |touches: bool| if touches { corner } else { own };
    let (first, last) = (top <= 0.0, bottom >= header + height);
    let radii = CornerRadii {
        top_left: at(first),
        top_right: at(first && right >= width),
        bottom_right: at(last && right >= width),
        bottom_left: at(last),
    };
    (frame(0.0, top, right, bottom), radii)
}

struct Place {
    key: (u64, usize),
    sides: (f64, f64),
    ends: (f64, f64),
    align: TextAlign,
}

fn cell_of(
    plan: &mut Plan,
    cell: &TableCell,
    place: &Place,
    inks: RowInks,
    dress: &Dress,
    measure: &dyn TextMeasurer,
) {
    let sizes = &dress.sizes;
    let (pad, gap) = (f64::from(sizes.pad), f64::from(sizes.gap));
    let (mut left, mut right) = (place.sides.0 + pad, place.sides.1 - pad);
    let (top, bottom) = place.ends;
    match cell.hosted {
        // The widget is the whole cell.
        Some(hosted) if hosted.placement == HostedPlacement::Fill => return,
        Some(hosted) if hosted.width > 0.0 => right -= f64::from(hosted.width) + gap,
        _ => {}
    }
    if let Some(TableIcon::Icon(icon)) = cell.icon {
        let side = f64::from(sizes.icon);
        plan.signs.push(Sign {
            at: (dress.snap(left), dress.snap((top + bottom - side) / 2.0)),
            side,
            icon,
            ink: inks.title,
        });
        left += side + gap;
    }
    if right <= left {
        return;
    }
    let (left, width) = (dress.snap(left), right - left);
    let title = Part {
        which: 0,
        text: &cell.text,
        style: if cell.digits {
            &dress.digits
        } else {
            &dress.body
        },
        lines: cell.text_lines,
        cut: cell.truncation,
        ink: match cell.tone {
            CellTone::Secondary => inks.detail,
            _ => inks.title,
        },
    };
    let detail = Part {
        which: 1,
        text: &cell.detail,
        style: &dress.detail,
        lines: cell.detail_lines,
        cut: cell.detail_truncation,
        ink: inks.detail,
    };
    let parts = [title, detail].map(|part| {
        let high = part.height(width, measure);
        (part, high)
    });
    let high: f64 = parts.iter().map(|(_, high)| high).sum();
    let mut y = top + (bottom - top - high) / 2.0;
    for (part, high) in parts {
        if high > 0.0 {
            let (row, column) = place.key;
            plan.words.push(Words {
                key: (row, column, part.which),
                at: (left, dress.snap(y)),
                width,
                text: part.shown(width, measure),
                style: part.style.clone(),
                ink: part.ink,
                align: place.align,
                lines: part.lines.max(1),
                ends: part.cut != Truncation::None,
            });
        }
        y += high;
    }
}

/// The title of a cell, or its detail.
struct Part<'t> {
    which: u8,
    text: &'t str,
    style: &'t TextStyle,
    lines: u8,
    cut: Truncation,
    ink: Ink,
}

impl Part<'_> {
    fn height(&self, width: f64, measure: &dyn TextMeasurer) -> f64 {
        if self.text.is_empty() {
            return 0.0;
        }
        let one = measure.measure("x", self.style, None).height;
        let high = match self.lines {
            0 | 1 => one,
            lines => measure
                .measure(self.text, self.style, Some(width as f32))
                .height
                .clamp(one, one * f32::from(lines)),
        };
        f64::from(high)
    }

    fn shown(&self, width: f64, measure: &dyn TextMeasurer) -> String {
        let whole = self.text.to_string();
        if self.cut != Truncation::Middle || self.lines > 1 {
            return whole;
        }
        let fits = |text: &str| {
            let wide = measure.measure(text, self.style, None).width;
            Ok::<_, std::convert::Infallible>(f64::from(wide) <= width)
        };
        match middle::cut(self.text, fits) {
            Ok(Some((cut, _))) => cut,
            Ok(None) => whole,
        }
    }
}

/// The header, if the table has one.
pub fn header(table: &TableState, dress: &Dress, head: Head, measure: &dyn TextMeasurer) -> Plan {
    let mut plan = Plan::default();
    let high = f64::from(dress.sizes.header);
    let Some(model) = table.model.as_ref().filter(|_| high > 0.0) else {
        return plan;
    };
    let look = Look::of(table, dress);
    let (width, _) = table.viewport();
    let (title, sorted, mark, background) = match look {
        Look::App(look) => {
            let title = Ink::App(known(look.header.title));
            (
                title,
                dress
                    .sizes
                    .header_sorted
                    .map_or(title, |c| Ink::App(known(c))),
                Ink::App(known(look.header.detail)),
                seen(look.header.background),
            )
        }
        Look::Own { .. } => (QUIET, TEXT, QUIET, None),
    };
    plan.fills.extend(background.map(|ink| Fill {
        area: (0.0, 0.0, width, high),
        radius: 0.0,
        ink,
    }));
    let thin = look.line_width(dress);
    let (pad, gap) = (f64::from(dress.sizes.pad), f64::from(dress.sizes.gap));
    let one = f64::from(measure.measure("x", &dress.body, None).height);
    let mut right = -table.sideways();
    for (i, column) in model.columns.iter().enumerate() {
        let left = right;
        right += f64::from(table.width_of(i));
        if right <= 0.0 || left >= width {
            continue;
        }
        let (is_pressed, is_hovered) = (head.pressed == Some(i), head.hovered == Some(i));
        let wash = match look {
            Look::App(_) if is_pressed => dress.sizes.header_pressed.and_then(seen),
            Look::App(_) if is_hovered => dress.sizes.header_hover.and_then(seen),
            Look::Own { .. } if is_pressed => Some(Ink::Theme("ListViewItemBackgroundPressed")),
            Look::Own { .. } if is_hovered => Some(Ink::Theme("ListViewItemBackgroundPointerOver")),
            _ => None,
        };
        plan.fills.extend(wash.map(|ink| {
            // As the fill of a row, and clear of the lines.
            let (inset, radius) = match look {
                Look::App(_) => (0.0, 0.0),
                Look::Own { .. } => (2.0, CORNER),
            };
            let (from, to) = (dress.snap(left), dress.snap(right));
            Fill {
                area: (
                    from + inset,
                    inset,
                    (to - from - 2.0 * inset).max(0.0),
                    (dress.snap(high) - 2.0 * inset).max(0.0),
                ),
                radius,
                ink,
            }
        }));
        // Each fill of high contrast has one colour that can be read on it.
        let on_wash = match look {
            Look::Own { high_contrast } if high_contrast && is_pressed => {
                Some(Ink::Theme("ListViewItemForegroundPressed"))
            }
            Look::Own { high_contrast } if high_contrast && is_hovered => {
                Some(Ink::Theme("ListViewItemForegroundPointerOver"))
            }
            _ => None,
        };
        let order = model.sort.filter(|sort| sort.column == column.id);
        let mut end = right - pad;
        if let Some(order) = order {
            let side = f64::from(SORT_MARK);
            end -= side;
            plan.signs.push(Sign {
                at: (dress.snap(end), dress.snap((high - side) / 2.0)),
                side,
                icon: match order.direction {
                    SortDirection::Descending => Icon::ChevronDown,
                    _ => Icon::ChevronUp,
                },
                ink: on_wash.unwrap_or(mark),
            });
            end -= gap;
        }
        let from = dress.snap(left + pad);
        if end > from && !column.title.is_empty() {
            plan.words.push(Words {
                key: (column.id.0.into(), i, 0),
                at: (from, dress.snap((high - one) / 2.0)),
                width: end - from,
                text: column.title.clone(),
                style: dress.body.clone(),
                ink: on_wash.unwrap_or(if order.is_some() { sorted } else { title }),
                align: column.align,
                lines: 1,
                ends: true,
            });
        }
        if i + 1 < model.columns.len() {
            plan.marks.extend(look.line().map(|ink| Fill {
                area: (
                    dress.snap(right) - thin,
                    dress.snap(high * 0.25),
                    thin,
                    dress.snap(high * 0.5),
                ),
                radius: 0.0,
                ink,
            }));
        }
    }
    plan.marks.extend(look.line().map(|ink| Fill {
        area: (0.0, dress.snap(high) - thin, width, thin),
        radius: 0.0,
        ink,
    }));
    if let Some(gap) = head.gap {
        let left: f64 = (0..gap).map(|i| f64::from(table.width_of(i))).sum();
        let wide = dress.line(2.0);
        let left = dress.snap(left - table.sideways() - wide / 2.0);
        let ink = match look {
            Look::App(look) => (dress.sizes.indicator_selected.and_then(seen))
                .unwrap_or(Ink::App(known(look.header.title))),
            // There the accent cannot be told from what is behind it.
            Look::Own { high_contrast } if high_contrast => TEXT,
            Look::Own { .. } => Ink::Theme("AccentFillColorDefaultBrush"),
        };
        plan.marks.push(Fill {
            area: (left.min(width - wide).max(0.0), 0.0, wide, high),
            radius: 0.0,
            ink,
        });
    }
    plan
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use aluminium_core::protocol::{
        ColumnId, HeuristicMeasurer, HostedCell, RowEdit, RowId, TableColumnSpec, TableRow,
        WidgetId,
    };
    use aluminium_core::rows::TablePolicy;
    use aluminium_windows::table_rules;

    const ID: WidgetId = WidgetId(7);

    pub(in super::super) fn dress(scale: f64) -> Dress {
        let body = TextStyle::new(14.0);
        Dress {
            sizes: Measures {
                header: 0.0,
                pad: 12.0,
                gap: 8.0,
                icon: 16.0,
                indicator: Some((3.0, 16.0, 1.5)),
                indicator_selected: None,
                indicator_unfocused: None,
                header_hover: None,
                header_pressed: None,
                header_sorted: None,
            },
            digits: body.clone(),
            body,
            detail: TextStyle::new(12.0),
            ring: 3.0,
            scale,
            high_contrast: false,
            fonts: 0,
        }
    }

    /// Four rows of 40 in a view of 100 high, the last of which is not there.
    fn table(semantics: TableSemantics) -> TableState {
        let mut t = TableState::new(TablePolicy::WIN32);
        let column = |id| TableColumnSpec::new(ColumnId(id), format!("column {id}"), 100.0);
        let mut model = TableModel::new(vec![column(1), column(2)], 40.0);
        model.semantics = semantics;
        t.set_model(ID, model);
        t.set_viewport(200.0, 100.0);
        let edit = aluminium_core::protocol::Mutation::EditRows {
            id: ID,
            revision: 1,
            edit: RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 4,
            },
            anchor: aluminium_core::protocol::AnchorRule::KeepTop,
        };
        table_rules::apply(&mut t, &edit);
        let row = |i: u32| {
            let cells = vec![TableCell::text(format!("row {i}")), TableCell::text("b")];
            TableRow::new(RowId(u64::from(i) + 100), i, 40.0, cells)
        };
        t.put(ID, (0..3).map(row).collect());
        t
    }

    fn change(t: &mut TableState, change: impl FnOnce(&mut TableRow)) {
        let mut row = t.row(0).unwrap().clone();
        change(&mut row);
        t.put(ID, vec![row]);
    }

    fn drawn(t: &TableState, dress: &Dress) -> Plan {
        rows(t, dress, true, true, None, &HeuristicMeasurer)
    }

    fn texts(plan: &Plan) -> Vec<&str> {
        plan.words.iter().map(|w| &*w.text).collect()
    }

    #[test]
    fn only_what_is_in_view_is_drawn() {
        let mut t = table(TableSemantics::Table);
        let plan = drawn(&t, &dress(1.0));
        assert_eq!(texts(&plan), ["row 0", "b", "row 1", "b", "row 2", "b"]);
        assert_eq!((plan.fills.len(), plan.blank), (0, 0));
        t.scroll_to_offset(f64::MAX);
        let plan = drawn(&t, &dress(1.0));
        assert_eq!(texts(&plan), ["row 1", "b", "row 2", "b"]);
        assert_eq!(plan.blank, 1, "the last one is not there yet");
        // A column that is scrolled out at the side.
        t.set_viewport(50.0, 100.0);
        t.scroll_to_offset(0.0);
        assert_eq!(texts(&drawn(&t, &dress(1.0))), ["row 0", "row 1", "row 2"]);
        t.scroll_sideways_to(120.0);
        assert_eq!(texts(&drawn(&t, &dress(1.0))), ["b", "b", "b"]);
    }

    #[test]
    fn a_selected_row_looks_as_in_winui_or_as_the_app_has_it() {
        let selected = |t: &mut TableState| t.select(ID, vec![RowRange::new(1, 1).unwrap()], None);
        let mut t = table(TableSemantics::Table);
        selected(&mut t);
        let plan = drawn(&t, &dress(1.0));
        assert_eq!(plan.fills[0].area, (4.0, 42.0, 192.0, 36.0));
        assert_eq!(
            plan.fills[0].ink,
            Ink::Theme("ListViewItemBackgroundSelected")
        );
        assert_eq!(plan.marks[0].area, (4.0, 52.0, 3.0, 16.0));
        // In a sidebar: all of the row.
        t.model.as_mut().unwrap().style = TableStyle::Sidebar;
        assert_eq!(
            drawn(&t, &dress(1.0)).fills[0].area,
            (0.0, 40.0, 200.0, 40.0)
        );

        let app = |c: u8| ColorValue::Rgba(Rgba::rgb(c, c, c));
        let paint = |c| aluminium_core::protocol::RowLook::new(app(c), app(c + 1), app(c + 2));
        let clear = ColorValue::Rgba(Rgba::new(9, 9, 9, 0));
        let mut look = TableLook::new(clear, paint(10));
        look.selected = paint(40);
        look.selected_unfocused = paint(50);
        look.row.background = clear;
        t.set_look(Some(look));
        let mut dress = dress(1.0);
        dress.sizes.indicator_selected = Some(app(1));
        let plan = drawn(&t, &dress);
        let of = |c: u8| Ink::App(Rgba::rgb(c, c, c));
        assert_eq!(plan.fills.len(), 1, "what is clear is not drawn");
        assert_eq!((plan.fills[0].ink, plan.marks[0].ink), (of(40), of(1)));
        assert_eq!(plan.marks[0].area.0, 3.0, "clear of a focus ring");
        let behind = rows(&t, &dress, true, false, None, &HeuristicMeasurer);
        assert_eq!((behind.fills[0].ink, behind.marks.len()), (of(50), 0));
    }

    #[test]
    fn all_rows_of_a_disabled_table_are_disabled() {
        let mut t = table(TableSemantics::Table);
        t.select(ID, vec![RowRange::new(0, 2).unwrap()], None);
        let plan = rows(&t, &dress(1.0), false, true, None, &HeuristicMeasurer);
        let off = Ink::Theme("TextFillColorDisabledBrush");
        assert!(plan.words.iter().all(|w| w.ink == off));
        assert!(plan.fills.is_empty() && plan.marks.is_empty());
        change(&mut t, |row| row.enabled = false);
        let plan = drawn(&t, &dress(1.0));
        assert_eq!(
            [plan.words[0].ink == off, plan.words[2].ink == off],
            [true, false]
        );
    }

    #[test]
    fn a_cell_has_its_texts_in_the_middle_of_its_row() {
        let mut t = table(TableSemantics::Table);
        change(&mut t, |row| {
            row.cells[0].detail = "more".into();
            row.cells[0].icon = Some(TableIcon::Icon(Icon::Check));
            row.cells[1].hosted = Some(HostedCell::new(0, 30.0, 20.0, HostedPlacement::Trailing));
        });
        let dress = dress(1.0);
        let plan = drawn(&t, &dress);
        let high = |style| f64::from(HeuristicMeasurer.measure("x", style, None).height);
        let (title, detail) = (high(&dress.body), high(&dress.detail));
        let top = ((40.0 - title - detail) / 2.0_f64).round();
        assert_eq!(plan.words[0].at, (36.0, top));
        assert_eq!(plan.words[0].width, 100.0 - 12.0 - 36.0);
        let under = ((40.0 - title - detail) / 2.0 + title).round();
        assert_eq!(plan.words[1].at, (36.0, under));
        assert_eq!(plan.signs[0].at, (12.0, 12.0));
        // Beside what is hosted.
        assert_eq!(plan.words[2].width, 100.0 - 24.0 - 38.0);
        // Or under it.
        change(&mut t, |row| {
            row.cells[1].hosted = Some(HostedCell::new(0, 30.0, 20.0, HostedPlacement::Fill));
        });
        assert_eq!(texts(&drawn(&t, &dress))[..3], ["row 0", "more", "row 1"]);
    }

    #[test]
    fn what_is_in_a_cell_goes_with_its_row() {
        let mut t = table(TableSemantics::Table);
        let hosted = |t: &mut TableState, placement| {
            change(t, |row| {
                row.cells[1].hosted = Some(HostedCell::new(5, 30.0, 20.0, placement));
            });
        };
        let key = |row, column| CellKey::new(ID, RowId(row), ColumnId(column), 5);
        let mut dress = dress(1.0);
        dress.sizes.header = 32.0;
        assert_eq!(cell_at(&t, &dress, key(100, 2)), None, "nothing is in it");
        hosted(&mut t, HostedPlacement::Fill);
        assert_eq!(cell_at(&t, &dress, key(100, 2)), Some((100.0, 32.0)));
        // At the end of its cell, in the middle of the row.
        hosted(&mut t, HostedPlacement::Trailing);
        assert_eq!(cell_at(&t, &dress, key(100, 2)), Some((158.0, 42.0)));
        assert_eq!(cell_at(&t, &dress, key(100, 1)), None, "nor in the other");
        // Out of view it has its place too.
        t.scroll_to_offset(60.0);
        assert!(!is_in_view(&t, key(100, 2)) && is_in_view(&t, key(101, 2)));
        assert_eq!(cell_at(&t, &dress, key(100, 2)), Some((158.0, -18.0)));
        t.set_viewport(50.0, 100.0);
        t.scroll_sideways_to(120.0);
        assert_eq!(cell_at(&t, &dress, key(100, 2)), Some((38.0, -18.0)));
        // Of a row that is gone.
        assert_eq!(cell_at(&t, &dress, key(900, 2)), None);
        assert!(!is_in_view(&t, key(900, 2)));
    }

    #[test]
    fn cells_are_read_row_by_row() {
        let t = table(TableSemantics::Table);
        let key = |row, column| CellKey::new(ID, RowId(row), ColumnId(column), 0);
        let mut keys = [(900, 1), (101, 2), (100, 2), (101, 1), (100, 1)];
        keys.sort_by_key(|(row, column)| cell_rank(&t, key(*row, *column)));
        assert_eq!(keys, [(100, 1), (100, 2), (101, 1), (101, 2), (900, 1)]);
    }

    #[test]
    fn the_pointer_is_on_what_it_sees() {
        let mut t = table(TableSemantics::Table);
        let header = 32.0;
        for (at, row) in [
            ((10.0, 33.0), Some(0)),
            ((10.0, 31.0), None),
            ((10.0, 131.0), Some(2)),
            ((10.0, 133.0), None),
            ((-1.0, 50.0), None),
            ((186.0, 50.0), Some(0)),
            ((188.0, 50.0), None),
        ] {
            assert_eq!(row_at(&t, header, at), row, "{at:?}");
        }
        t.scroll_to_offset(30.0);
        assert_eq!(row_at(&t, header, (10.0, 43.0)), Some(1));
        // With no bar, all of the row, and nothing under the last one.
        t.set_viewport(200.0, 300.0);
        assert_eq!(row_at(&t, header, (199.0, 43.0)), Some(0));
        assert_eq!(row_at(&t, header, (10.0, header + 161.0)), None);
    }

    #[test]
    fn a_menu_is_for_the_row_under_the_pointer_or_the_lead() {
        let mut t = table(TableSemantics::Table);
        let asked = |t: &TableState, at| menu_at(t, 32.0, at);
        assert_eq!(asked(&t, None), (None, (100.0, 66.0)));
        assert_eq!(asked(&t, Some((9.0, 40.0))), (Some(0), (9.0, 40.0)));
        assert_eq!(asked(&t, Some((9.0, 10.0))), (None, (9.0, 10.0)));
        t.select(ID, Vec::new(), Some(1));
        assert_eq!(asked(&t, None), (Some(1), (4.0, 92.0)));
        // One that is scrolled away: at the edge that it is behind.
        t.select(ID, Vec::new(), Some(3));
        assert_eq!(asked(&t, None), (Some(3), (4.0, 132.0)));
    }

    #[test]
    fn the_ring_is_round_what_a_row_fills() {
        let mut t = table(TableSemantics::Table);
        let (d, around) = (dress(1.0), CornerRadii::all(8.0));
        let frame = |t: &TableState| {
            let (r, radii) = ring(t, &d, None, around);
            ((r.x, r.y, r.width, r.height), radii)
        };
        let card = ((0.0, 0.0, 200.0, 100.0), CornerRadii::all(4.0));
        assert_eq!(frame(&t), card, "no row");
        let list = table(TableSemantics::List);
        assert_eq!(frame(&list), (card.0, around), "with no card");
        t.select(ID, vec![RowRange::new(1, 1).unwrap()], Some(1));
        let (at, radii) = frame(&t);
        assert_eq!(at, (1.0, 40.0, 198.0, 40.0));
        assert_eq!(radii, CornerRadii::all(6.0));
        let mark = drawn(&t, &d).marks[0].area;
        assert!(mark.0 >= f64::from(at.0 + d.ring), "the marker shows in it");
        // A sidebar has no room round its fills.
        t.model.as_mut().unwrap().style = TableStyle::Sidebar;
        assert_eq!(frame(&t), ((0.0, 40.0, 200.0, 40.0), CornerRadii::all(4.0)));
        assert_eq!(drawn(&t, &d).marks[0].area.0, 3.0);
        t.model.as_mut().unwrap().style = TableStyle::Plain;
        t.scroll_to_offset(45.0);
        assert_eq!(frame(&t), card, "cut by the edge");

        // In the app's look: up to the bar, with the corners of the table.
        t.scroll_to_offset(0.0);
        t.select(ID, vec![RowRange::new(0, 1).unwrap()], Some(0));
        let app = ColorValue::Rgba(Rgba::rgb(1, 1, 1));
        let paint = aluminium_core::protocol::RowLook::new(app, app, app);
        let mut look = TableLook::new(app, paint);
        look.corner_radius = 10.0;
        t.set_look(Some(look));
        let (at, radii) = frame(&t);
        assert_eq!(at, (0.0, 0.0, 187.0, 40.0));
        assert_eq!(
            [radii.top_left, radii.top_right, radii.bottom_left],
            [10.0, 4.0, 4.0]
        );
        t.set_viewport(200.0, 160.0);
        let (at, radii) = frame(&t);
        assert_eq!((at.2, radii.top_right), (200.0, 10.0));
    }

    #[test]
    fn a_name_keeps_its_ending() {
        let mut t = table(TableSemantics::Table);
        change(&mut t, |row| {
            row.cells[0] = TableCell::text("a-very-long-name-of-a-file.tar.gz");
            row.cells[0].truncation = Truncation::Middle;
        });
        let plan = drawn(&t, &dress(1.0));
        let text = texts(&plan)[0];
        assert!(text.contains('…') && text.ends_with("gz"), "{text}");
    }

    #[test]
    fn rows_meet_on_whole_pixels() {
        let mut t = table(TableSemantics::List);
        t.model.as_mut().unwrap().style = TableStyle::Sidebar;
        t.select(ID, vec![RowRange::new(0, 3).unwrap()], None);
        t.scroll_to_offset(7.3);
        let plan = drawn(&t, &dress(1.5));
        let mut under = None;
        for fill in &plan.fills {
            let (_, top, _, high) = fill.area;
            for edge in [top * 1.5, (top + high) * 1.5] {
                assert!((edge - edge.round()).abs() < 1e-9, "{edge}");
            }
            assert!(under.is_none_or(|under: f64| (under - top).abs() < 1e-9));
            under = Some(top + high);
        }
        assert_eq!(plan.fills.len(), 3);
    }

    /// The least way: of a row all of it, and of a widget too, or the part that is
    /// asked for if it is wider than the view.
    #[test]
    fn a_widget_in_a_cell_is_shown() {
        let mut t = table(TableSemantics::Table);
        change(&mut t, |row| {
            row.cells[1].hosted = Some(HostedCell::new(5, 90.0, 20.0, HostedPlacement::Fill));
        });
        // The cell is from 100 to 200 in a view of 150, its row from 0 to 40.
        t.set_viewport(150.0, 100.0);
        let dress = dress(1.0);
        let shown = |t: &TableState, x, width, part| {
            let frame = Rect::new(x, 5.0, width, 20.0);
            let key = CellKey::new(ID, RowId(100), ColumnId(2), 5);
            to_show(t, &dress, key, &frame, part)
        };
        let all = (0.0, 90.0);
        assert_eq!(shown(&t, 10.0, 40.0, all), Some((0.0, 0.0)), "in view");
        assert_eq!(shown(&t, 5.0, 90.0, all), Some((45.0, 0.0)));
        let caret = (80.0, 8.0);
        assert_eq!(shown(&t, 5.0, 90.0, caret), Some((45.0, 0.0)), "it fits");
        let caret = (180.0, 8.0);
        assert_eq!(shown(&t, 0.0, 200.0, caret), Some((138.0, 0.0)));
        let all = (0.0, 200.0);
        assert_eq!(shown(&t, 0.0, 200.0, all), Some((100.0, 0.0)), "its start");
        let caret = (0.0, 8.0);
        assert_eq!(shown(&t, 0.0, 200.0, caret), Some((100.0, 0.0)), "it fills");
        // Out of view at the left and at the top.
        t.scroll_sideways_to(50.0);
        t.scroll_to_offset(30.0);
        assert_eq!(shown(&t, -60.0, 40.0, all), Some((-10.0, -30.0)));
    }

    #[test]
    fn the_header_has_its_titles_over_their_columns() {
        let mut t = table(TableSemantics::Table);
        let mut model = t.model.clone().unwrap();
        model.header = true;
        model.sort = Some(aluminium_core::protocol::TableSort::new(
            ColumnId(2),
            SortDirection::Descending,
        ));
        t.set_model(ID, model);
        let mut dress = dress(1.0);
        assert_eq!(
            header(&t, &dress, Head::default(), &HeuristicMeasurer),
            Plan::default()
        );
        dress.sizes.header = 32.0;
        let plan = header(&t, &dress, Head::default(), &HeuristicMeasurer);
        assert_eq!(texts(&plan), ["column 1", "column 2"]);
        assert_eq!([plan.words[0].ink, plan.words[1].ink], [QUIET, TEXT]);
        assert_eq!(
            (plan.signs[0].icon, plan.signs[0].at),
            (Icon::ChevronDown, (176.0, 10.0))
        );
        assert_eq!(plan.words[1].width, 100.0 - 24.0 - 12.0 - 8.0);
        let lines: Vec<_> = plan.marks.iter().map(|m| m.area).collect();
        assert_eq!(lines, [(99.0, 8.0, 1.0, 16.0), (0.0, 31.0, 200.0, 1.0)]);
        // The rows are below it.
        assert_eq!(drawn(&t, &dress).words[0].key, (100, 0, 0));
        assert!(drawn(&t, &dress).words[0].at.1 > 32.0);
    }

    /// The same table with a header of 32, in a view that is too narrow for it.
    fn with_header() -> (TableState, Dress) {
        let mut t = table(TableSemantics::Table);
        t.model.as_mut().unwrap().header = true;
        t.set_viewport(150.0, 100.0);
        t.scroll_sideways_to(50.0);
        let mut dress = dress(1.0);
        dress.sizes.header = 32.0;
        (t, dress)
    }

    #[test]
    fn the_header_shows_what_the_user_does_with_it() {
        let (t, dress) = with_header();
        let shown = |head| header(&t, &dress, head, &HeuristicMeasurer);
        let rest = shown(Head::default());
        assert!(rest.fills.is_empty());
        let head = Head {
            hovered: Some(0),
            pressed: Some(1),
            gap: Some(1),
        };
        let plan = shown(head);
        let fills: Vec<_> = plan
            .fills
            .iter()
            .map(|fill| (fill.area, fill.ink))
            .collect();
        let hovered = Ink::Theme("ListViewItemBackgroundPointerOver");
        let pressed = Ink::Theme("ListViewItemBackgroundPressed");
        let all = [
            ((-48.0, 2.0, 96.0, 28.0), hovered),
            ((52.0, 2.0, 96.0, 28.0), pressed),
        ];
        assert_eq!(fills, all);
        // Where the title would go, over the line that is there.
        assert_eq!(plan.marks.len(), rest.marks.len() + 1);
        assert_eq!(plan.marks.last().unwrap().area, (49.0, 0.0, 2.0, 32.0));
        let mut high = dress.clone();
        high.high_contrast = true;
        let plan = header(&t, &high, head, &HeuristicMeasurer);
        assert_eq!(plan.marks.last().unwrap().ink, TEXT);
        // At an end it is still seen.
        let last = shown(Head {
            gap: Some(2),
            ..head
        });
        assert_eq!(last.marks.last().unwrap().area.0, 148.0);
    }

    #[test]
    fn the_ring_is_round_a_title_as_far_as_it_shows() {
        let (t, dress) = with_header();
        let at = |title| {
            let around = CornerRadii::all(9.0);
            let (r, _) = ring(&t, &dress, Some(title), around);
            (r.x, r.y, r.width, r.height)
        };
        assert_eq!(
            [at(0), at(1)],
            [(0.0, 0.0, 50.0, 32.0), (50.0, 0.0, 100.0, 32.0)]
        );
    }
}

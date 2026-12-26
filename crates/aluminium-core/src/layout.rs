//! Taffy integration: converts [`Style`] to taffy styles and provides the
//! text-measurement bridge for leaf widgets.
//!
//! Layout runs centrally in the core so every platform produces identical
//! geometry; backends only ever receive final frames. Control chrome and
//! default sizes come from the backend's
//! [`PlatformMetrics`].

use crate::components::layout::{ColumnWidth, GridCollapse};
use crate::metrics::{ContentPlacement, ControlMetrics, PlatformMetrics};
use crate::protocol::{ControlSize, Size, TextMeasurer, TextStyle, WidgetKind};
use crate::runtime::tree::store::{LKey, Node, TextPolicy};
use crate::style::{Align, Dim, Edges, Justify, Style};
use crate::view::{ElementKind, View, ViewNode};
use slotmap::{SecondaryMap, SlotMap};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use taffy::prelude::*;

/// Make a window's root view fill the window. The window root is a
/// virtual column pinned to the window's content size. A column-like root
/// view (`Column`, `Scroll`, `Surface`) grows along it unless the app gave
/// it a height or a grow factor of its own, and is stretched across it as
/// before, so its `justify`, `Spacer`s and growing children act on the
/// whole window.
///
/// A `Row` or a single control at the root keeps its content height: a
/// filled row would stretch its children to the window's height (flexbox
/// stretches on the cross axis), and native bezels do not stretch.
///
/// The rule passes through a `Dyn` (its host, a column, fills, and so does
/// every view it builds) and a `ThemeScope` (which takes its child's
/// place), so wrapping the root in either changes nothing.
pub(crate) fn fill_window(view: View) -> View {
    let node = match view.node {
        ViewNode::Element(mut el) => {
            // A themed control keeps its control's size, like the native
            // control would.
            if matches!(
                el.kind,
                ElementKind::Column | ElementKind::Scroll | ElementKind::Surface
            ) && el.style.control_kind.is_none()
            {
                fill(&mut el.style);
            }
            ViewNode::Element(el)
        }
        ViewNode::Dyn(mut dv) => {
            fill(&mut dv.style);
            let build = dv.builder;
            dv.builder = Rc::new(move || fill_window(build()));
            ViewNode::Dyn(dv)
        }
        ViewNode::Scoped(mut sv) => {
            let build = sv.build;
            sv.build = Box::new(move || fill_window(build()));
            ViewNode::Scoped(sv)
        }
        // A keyed list at the root is several siblings; they stack.
        node @ ViewNode::Keyed(_) => node,
        // A client node a composite adopts keeps the style its client set.
        node @ ViewNode::Adopt(_) => node,
    };
    View { node }
}

fn fill(style: &mut Style) {
    if style.height != Dim::Auto {
        return;
    }
    // An app's own grow factor is kept.
    if style.flex_grow == 0.0 {
        style.flex_grow = 1.0;
    }
    // Exactly the window's height, not at least its content's: content
    // taller than the window then overflows as its `justify` says (evenly
    // when centred) instead of stretching the root past the window, and a
    // growing `Scroll` inside gets the window's height to scroll in.
    // Start-aligned content is placed exactly as before.
    if style.min_height == Dim::Auto {
        style.min_height = Dim::Px(0.0);
    }
}

/// Context attached to taffy leaf nodes that need text measurement.
pub(crate) struct MeasureCtx {
    pub kind: WidgetKind,
    pub text: String,
    /// `RadioGroup` only: one row per item.
    pub items: Vec<String>,
    pub text_style: TextStyle,
    pub wrap: bool,
    pub reserve_bold: bool,
    pub min_lines: usize,
    /// Cached longest-word width, the floor for wrapped measurement.
    pub word_floor: WordFloor,
    /// The control's size class; picks its [`ControlMetrics`].
    pub control_size: ControlSize,
    /// `Shape` only: its path's view box, the shape's natural size.
    pub view_box: Option<crate::protocol::Size>,
    /// A view onto content of any size whose component knows its content's
    /// height (a table's rows): its natural height
    /// (`Tree::set_natural_height`).
    pub natural_height: Option<f32>,
}

/// The native widget an element kind becomes, if any (`Column`, `Row` and
/// `Spacer` are virtual).
pub(crate) fn widget_kind(kind: ElementKind) -> Option<WidgetKind> {
    Some(match kind {
        ElementKind::Label => WidgetKind::Label,
        ElementKind::Button => WidgetKind::Button,
        ElementKind::TextInput => WidgetKind::TextInput,
        ElementKind::Checkbox => WidgetKind::Checkbox,
        ElementKind::Slider => WidgetKind::Slider,
        ElementKind::Scroll => WidgetKind::Scroll,
        ElementKind::TextArea => WidgetKind::TextArea,
        ElementKind::Image => WidgetKind::Image,
        ElementKind::ProgressBar => WidgetKind::ProgressBar,
        ElementKind::Select => WidgetKind::Select,
        ElementKind::Switch => WidgetKind::Switch,
        ElementKind::RadioGroup => WidgetKind::RadioGroup,
        ElementKind::NumberInput => WidgetKind::NumberInput,
        ElementKind::Divider => WidgetKind::Divider,
        ElementKind::Surface => WidgetKind::Surface,
        ElementKind::SecureInput => WidgetKind::SecureInput,
        ElementKind::Shape => WidgetKind::Shape,
        ElementKind::SplitView => WidgetKind::SplitView,
        ElementKind::WebView => WidgetKind::WebView,
        ElementKind::LogView => WidgetKind::LogView,
        ElementKind::CellGrid => WidgetKind::CellGrid,
        ElementKind::Table => WidgetKind::Table,
        ElementKind::DatePicker => WidgetKind::DatePicker,
        ElementKind::ColorWell => WidgetKind::ColorWell,
        ElementKind::Column | ElementKind::Row | ElementKind::Spacer => return None,
    })
}

/// The control metrics layout uses for `kind` at `size`.
fn control_metrics(
    kind: WidgetKind,
    size: ControlSize,
    metrics: &dyn PlatformMetrics,
) -> ControlMetrics {
    metrics.control_metrics(kind, size)
}

/// The chrome a measured widget adds around its text, from the platform's
/// metrics for its kind and size class.
pub(crate) fn chrome(ctx: &MeasureCtx, metrics: &dyn PlatformMetrics) -> Size {
    control_metrics(ctx.kind, ctx.control_size, metrics).chrome
}

/// Vertical gap between a `RadioGroup`'s rows, in logical points. Public so
/// backends can place rows on exactly the pitch the core measured.
pub const RADIO_ROW_GAP: f32 = 8.0;

/// Thickness of a `Divider` along its parent stack's main axis.
pub(crate) const DIVIDER_THICKNESS: f32 = 1.0;

/// Dividers are special-cased on the parent stack's axis: 1pt thick along
/// the main axis and stretched across the cross axis (full width in a
/// `Column`, full height in a `Row`). Explicit user dimensions and
/// alignment still win.
///
/// The thickness is also the divider's minimum along the main axis, set
/// here in the core whatever the backend's metrics report, so a crowded
/// stack cannot shrink a divider to nothing (GTK's measured metrics have no
/// divider minimum; it collapsed to 0 at 320 × 400).
pub(crate) fn divider_axis(taffy_style: &mut taffy::Style, s: &Style, parent_is_row: bool) {
    let floor = |min: &mut Dimension| {
        let current = min.into_option().unwrap_or(0.0);
        if current < DIVIDER_THICKNESS {
            *min = length(DIVIDER_THICKNESS);
        }
    };
    if parent_is_row {
        if s.width == Dim::Auto {
            taffy_style.size.width = length(DIVIDER_THICKNESS);
            if s.min_width == Dim::Auto {
                floor(&mut taffy_style.min_size.width);
            }
        }
    } else if s.height == Dim::Auto {
        taffy_style.size.height = length(DIVIDER_THICKNESS);
        if s.min_height == Dim::Auto {
            floor(&mut taffy_style.min_size.height);
        }
    }
    if s.align_self.is_none() {
        taffy_style.align_self = Some(AlignItems::STRETCH);
    }
}

/// Whether a leaf's padding is space around its widget rather than part of
/// its frame. A label has no box of its own to draw a padding in (a backend
/// would draw the text in the corner of a bigger frame), so its frame is
/// its box less the padding. A control's frame is its bezel, which padding
/// makes bigger.
pub(crate) fn pads_content(kind: ElementKind) -> bool {
    kind == ElementKind::Label
}

/// Whether `kind` is a view onto content of any size (a page, a log)
/// rather than a control with a size of its own: it takes the space its
/// container gives it, and its default size is only its natural size, for
/// where there is none to take (a scroll view's height, an `align` other
/// than stretch).
pub(crate) fn fills_its_space(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::WebView | WidgetKind::LogView | WidgetKind::CellGrid | WidgetKind::Table
    )
}

/// Default frame size for controls whose style leaves an axis `Auto`, from
/// the platform's [`ControlMetrics`]. Text fields grow with their font (see
/// [`ControlMetrics::height_per_font_point`]); kinds without a default size
/// stay `auto` and are measured or flexed.
fn default_size(
    kind: ElementKind,
    style: &Style,
    metrics: &dyn PlatformMetrics,
) -> (Dimension, Dimension) {
    if let Some(control) = style.control_kind {
        // A themed control: its native twin's default width only.
        let m = control_metrics(control, style.control_size, metrics);
        return (m.default_width.map_or_else(auto, length), auto());
    }
    let Some(kind) = widget_kind(kind) else {
        return (auto(), auto());
    };
    // Its default size is its natural one, which [`measure`] gives it where
    // nothing else sizes it; a fixed size would keep it from stretching.
    if fills_its_space(kind) {
        return (auto(), auto());
    }
    let m = control_metrics(kind, style.control_size, metrics);
    let font_size = style.text_style(metrics).size;
    let body_size = metrics.body_font().size;
    // The platform's default width is a preferred width: in a grid cell
    // that stretches its content (a `fill` column), the control takes the
    // cell's width instead.
    let stretched = style
        .semantics()
        .and_then(|s| s.cell)
        .is_some_and(|cell| cell.justify.is_none() || cell.justify == Some(Align::Stretch));
    (
        if stretched {
            auto()
        } else {
            m.default_width.map_or_else(auto, length)
        },
        m.default_height_for(font_size, body_size)
            .map_or_else(auto, length),
    )
}

fn dim(d: Dim) -> Dimension {
    match d {
        Dim::Auto => auto(),
        Dim::Px(v) => length(v),
        Dim::Percent(p) => percent(p / 100.0),
    }
}

fn padding_rect(e: Edges) -> taffy::Rect<LengthPercentage> {
    taffy::Rect {
        left: length(e.left),
        right: length(e.right),
        top: length(e.top),
        bottom: length(e.bottom),
    }
}

fn margin_rect(e: Edges) -> taffy::Rect<LengthPercentageAuto> {
    taffy::Rect {
        left: length(e.left),
        right: length(e.right),
        top: length(e.top),
        bottom: length(e.bottom),
    }
}

fn align_items(a: Align) -> AlignItems {
    match a {
        Align::Start => AlignItems::FLEX_START,
        Align::Center => AlignItems::CENTER,
        Align::End => AlignItems::FLEX_END,
        Align::Stretch => AlignItems::STRETCH,
        // Children start at the top; the semantic pass then moves each one
        // down by margin until the baselines meet. Taffy's own baseline
        // alignment cannot be used: its leaves have no baseline, so it
        // would align their bottom edges.
        Align::Baseline => AlignItems::FLEX_START,
    }
}

fn justify(j: Justify) -> JustifyContent {
    match j {
        Justify::Start => JustifyContent::FLEX_START,
        Justify::Center => JustifyContent::CENTER,
        Justify::End => JustifyContent::FLEX_END,
        Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
        Justify::SpaceAround => JustifyContent::SPACE_AROUND,
        Justify::SpaceEvenly => JustifyContent::SPACE_EVENLY,
    }
}

/// Convert an element's style to a taffy style.
pub(crate) fn to_taffy(
    kind: ElementKind,
    s: &Style,
    metrics: &dyn PlatformMetrics,
) -> taffy::Style {
    let (default_w, default_h) = default_size(kind, s, metrics);
    let width = match s.width {
        Dim::Auto => default_w,
        other => dim(other),
    };
    let height = match s.height {
        Dim::Auto => default_h,
        other => dim(other),
    };

    let mut style = taffy::Style {
        display: Display::Flex,
        flex_direction: match kind {
            // A split view lays its panes out side by side.
            ElementKind::Row | ElementKind::SplitView => FlexDirection::Row,
            _ => FlexDirection::Column,
        },
        size: taffy::Size { width, height },
        min_size: taffy::Size {
            width: dim(s.min_width),
            height: dim(s.min_height),
        },
        max_size: taffy::Size {
            width: dim(s.max_width),
            height: dim(s.max_height),
        },
        flex_grow: s.flex_grow,
        flex_shrink: s.flex_shrink,
        flex_basis: dim(s.flex_basis),
        padding: padding_rect(s.padding),
        margin: margin_rect(s.margin),
        gap: taffy::Size {
            width: length(s.gap),
            height: length(s.gap),
        },
        align_items: s.align_items.map(align_items),
        justify_content: s.justify_content.map(justify),
        align_self: s.align_self.map(align_items),
        ..Default::default()
    };

    apply_min_size(&mut style, kind, s, metrics);
    apply_grid(&mut style, s);

    if let Some([left, top, right, bottom]) = s.absolute {
        let inset = |v: Option<f32>| match v {
            Some(v) => LengthPercentageAuto::length(v),
            None => LengthPercentageAuto::auto(),
        };
        style.position = Position::Absolute;
        style.inset = taffy::Rect {
            left: inset(left),
            right: inset(right),
            top: inset(top),
            bottom: inset(bottom),
        };
    }

    if kind == ElementKind::Scroll {
        style.overflow = taffy::Point {
            x: taffy::style::Overflow::Hidden,
            y: taffy::style::Overflow::Scroll,
        };
        style.min_size = taffy::Size {
            width: match s.min_width {
                Dim::Auto => length(0.0_f32),
                other => dim(other),
            },
            height: match s.min_height {
                Dim::Auto => length(0.0_f32),
                other => dim(other),
            },
        };
    }

    // Like a scroll view, it shows part of its content in any frame.
    if s.control_kind.is_none() && widget_kind(kind).is_some_and(fills_its_space) {
        if s.min_width == Dim::Auto {
            style.min_size.width = length(0.0_f32);
        }
        if s.min_height == Dim::Auto {
            style.min_size.height = length(0.0_f32);
        }
    }

    // Containers default to stretching children on the cross axis, matching
    // what stack layouts do on every native platform.
    if matches!(
        kind,
        ElementKind::Column | ElementKind::Row | ElementKind::Surface | ElementKind::SplitView
    ) && style.align_items.is_none()
    {
        style.align_items = Some(AlignItems::STRETCH);
    }

    style
}

/// The most rows or columns a grid addresses; cells and spans past it are
/// clamped (taffy's grid lines are `i16`).
pub(crate) const GRID_MAX_TRACKS: u16 = 1 << 14;

/// The one-based grid line that starts zero-based track `index`, clamped.
fn grid_line(index: u16) -> i16 {
    // At most GRID_MAX_TRACKS (16384), which fits an i16.
    i16::try_from(index.min(GRID_MAX_TRACKS - 1) + 1).unwrap_or(i16::MAX)
}

/// The taffy display mode of a visible node with `s`: a grid for the
/// `Grid` primitive, else a flex container.
pub(crate) fn display(s: &Style) -> Display {
    if s.semantics().is_some_and(|sem| sem.grid.is_some()) {
        Display::Grid
    } else {
        Display::Flex
    }
}

/// A grid container's tracks and gaps, and a grid child's cell.
fn apply_grid(style: &mut taffy::Style, s: &Style) {
    let Some(semantics) = s.semantics() else {
        return;
    };
    if let Some(grid) = &semantics.grid {
        // A hidden grid stays hidden: `collapse_grid` applies this to the
        // style a node has now, visibility included.
        if style.display != Display::None {
            style.display = Display::Grid;
        }
        // A collapsing grid's tracks are `collapse_grid`'s once it has set
        // them (stacked, or fill columns at their cells' minimum): a
        // restyle keeps them, so it does not cost another layout round.
        let managed = grid.collapse == GridCollapse::Stack
            && (style.grid_template_columns.len() == grid.columns.len()
                || style.grid_template_columns.len() == 1);
        if !managed {
            style.grid_template_columns = grid.columns.iter().map(|c| c.track()).collect();
        }
        style.gap.height = length(grid.row_gap);
        // Rows are packed at the top at their content's height; a grid
        // taller than its rows (one that fills a window) does not spread
        // them out.
        style.align_content = Some(AlignContent::START);
    }
    if let Some(cell) = semantics.cell {
        style.grid_row = taffy::Line {
            start: line(grid_line(cell.row)),
            end: span(cell.row_span.clamp(1, GRID_MAX_TRACKS)),
        };
        style.grid_column = taffy::Line {
            start: line(grid_line(cell.column)),
            end: span(cell.span.clamp(1, GRID_MAX_TRACKS)),
        };
        style.justify_self = cell.justify.map(align_items);
    }
}

/// Floor a control's size under flex shrink at its effective minimum
/// ([`ControlMetrics::effective_min_size`]). Per axis:
///
/// - an explicit `min_width`/`min_height` wins outright (0 opts out);
/// - an explicit size in points is the preferred size, not a licence to
///   shrink to nothing: the floor is the smaller of it and the effective
///   minimum, so a 10pt slider stays 10pt and a 200pt one shrinks no
///   further than the platform minimum;
/// - but a number input is never narrower than the effective minimum,
///   whatever width it asks for: less would cut off one of its buttons;
/// - a percentage size gets no floor (there is no length to compare);
/// - an automatic size is floored at the effective minimum.
///
/// Only positive minimums: an explicit taffy minimum replaces flexbox's
/// content-based automatic one, so a zero would let a measured control
/// shrink further than it does today.
fn apply_min_size(
    style: &mut taffy::Style,
    kind: ElementKind,
    s: &Style,
    metrics: &dyn PlatformMetrics,
) {
    let themed = s.control_kind.is_some();
    let Some(kind) = s.control_kind.or_else(|| widget_kind(kind)) else {
        return;
    };
    let m = control_metrics(kind, s.control_size, metrics);
    let font_size = s.text_style(metrics).size;
    let Some(min) = m.effective_min_size(font_size, metrics.body_font().size) else {
        return;
    };
    let (width, min_width) = if kind == WidgetKind::NumberInput {
        // In a themed field the editor keeps its minimum inside the frame.
        let frame = if themed {
            horizontal_padding(style)
        } else {
            0.0
        };
        let width = match s.width {
            Dim::Px(_) => Dim::Auto,
            other => other,
        };
        let frame = if min.width > 0.0 { frame } else { 0.0 };
        (width, min.width + frame)
    } else {
        (s.width, min.width)
    };
    if let Some(floor) = floor_for(width, s.min_width, min_width) {
        style.min_size.width = length(floor);
    }
    // A themed control's height is the theme's.
    if themed {
        return;
    }
    if let Some(floor) = floor_for(s.height, s.min_height, min.height) {
        style.min_size.height = length(floor);
    }
}

/// The minimum one axis gets from [`apply_min_size`], if any.
fn floor_for(size: Dim, explicit_min: Dim, effective_min: f32) -> Option<f32> {
    if explicit_min != Dim::Auto {
        return None;
    }
    let floor = match size {
        Dim::Auto => effective_min,
        Dim::Px(preferred) => preferred.min(effective_min),
        Dim::Percent(_) => return None,
    };
    (floor > 0.0).then_some(floor)
}

/// The taffy measure function for leaf nodes with a [`MeasureCtx`].
pub(crate) fn measure(
    known: taffy::Size<Option<f32>>,
    available: taffy::Size<AvailableSpace>,
    ctx: Option<&MeasureCtx>,
    measurer: &dyn TextMeasurer,
    metrics: &dyn PlatformMetrics,
) -> taffy::Size<f32> {
    let Some(ctx) = ctx else {
        return taffy::Size {
            width: known.width.unwrap_or(0.0),
            height: known.height.unwrap_or(0.0),
        };
    };
    if ctx.kind == WidgetKind::Shape {
        let natural = ctx.view_box.unwrap_or_default();
        return taffy::Size {
            width: known.width.unwrap_or(natural.width),
            height: known.height.unwrap_or(natural.height),
        };
    }
    if fills_its_space(ctx.kind) {
        let m = control_metrics(ctx.kind, ctx.control_size, metrics);
        // It can be as narrow as its container: what it shows wraps or
        // scrolls. Its height is kept in a scroll view's content, whose
        // own height is its children's least; where there is a height to
        // fill it can shrink to nothing too (`to_taffy`).
        let width = match available.width {
            AvailableSpace::MinContent => 0.0,
            _ => m.default_width.unwrap_or(0.0),
        };
        return taffy::Size {
            width: known.width.unwrap_or(width),
            height: known
                .height
                .or(ctx.natural_height)
                .or(m.default_height)
                .unwrap_or(0.0),
        };
    }
    let insets = chrome(ctx, metrics);
    // A RadioGroup measures as a stack of rows: each item is one text line
    // plus the per-row chrome, rows separated by `RADIO_ROW_GAP`; the width
    // is the widest item plus the glyph inset. Radio items never wrap.
    if ctx.kind == WidgetKind::RadioGroup {
        let (width, line_h) = items_extent(ctx, measurer);
        let rows = ctx.items.len().max(1) as f32;
        return taffy::Size {
            width: known.width.unwrap_or(width + insets.width),
            height: known
                .height
                .unwrap_or(rows * (line_h + insets.height) + (rows - 1.0) * RADIO_ROW_GAP),
        };
    }
    // A Select measures like a single radio row: the widest item title plus
    // the bezel/chevron chrome. Item titles never wrap.
    if ctx.kind == WidgetKind::Select {
        let (width, line_h) = items_extent(ctx, measurer);
        return taffy::Size {
            width: known.width.unwrap_or(width + insets.width),
            height: known.height.unwrap_or(line_h + insets.height),
        };
    }
    // Min-content of wrapped text is its narrowest wrap: the widest word,
    // NOT the full single-line width (otherwise a wrapping label in a Row
    // could never wrap) and never narrower (words don't break). The
    // longest word is measured here rather than trusted to the measurer:
    // the contract asks measurers to floor a wrap width at it, but one that
    // does not (AppKit's passes the width straight through) would collapse
    // the label to a sliver one character wide. The floor only raises the
    // intrinsic minimum width; every other measurement wraps at the width
    // actually available, so a fixed or allocated width gets the height its
    // text really needs there.
    let min_content =
        ctx.wrap && known.width.is_none() && available.width == AvailableSpace::MinContent;
    if min_content {
        let floor = ctx.word_floor.get(&ctx.text, &ctx.text_style, measurer);
        let mut text = crate::protocol::Size::from_measure(ctx, Some(floor.max(1.0)), measurer);
        text.width = text.width.max(floor);
        return taffy::Size {
            width: text.width + insets.width,
            height: known.height.unwrap_or(text.height + insets.height),
        };
    }
    let max_width = if ctx.wrap {
        known
            .width
            .or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
            })
            .map(|w| (w - insets.width).max(1.0))
    } else {
        None
    };
    let text = crate::protocol::Size::from_measure(ctx, max_width, measurer);
    taffy::Size {
        width: known.width.unwrap_or(text.width + insets.width),
        height: known.height.unwrap_or(text.height + insets.height),
    }
}

/// The width of a text's longest whitespace-delimited word, cached against
/// the text and style it was measured for. Lives in [`MeasureCtx`], so it
/// is dropped with the widget; a changed text or style re-measures.
#[derive(Default)]
pub(crate) struct WordFloor(RefCell<Option<(String, TextStyle, f32)>>);

impl WordFloor {
    fn get(&self, text: &str, style: &TextStyle, measurer: &dyn TextMeasurer) -> f32 {
        if let Some((t, s, floor)) = &*self.0.borrow() {
            if t == text && s == style {
                return *floor;
            }
        }
        let floor = text
            .split_whitespace()
            .map(|word| measurer.measure(word, style, None).width)
            .fold(0.0f32, f32::max);
        *self.0.borrow_mut() = Some((text.to_owned(), style.clone(), floor));
        floor
    }
}

impl Size {
    fn from_measure(ctx: &MeasureCtx, max_width: Option<f32>, measurer: &dyn TextMeasurer) -> Size {
        let mut measured = measurer.measure(&ctx.text, &ctx.text_style, max_width);
        if ctx.min_lines > 0 {
            let line_height = measurer.measure("", &ctx.text_style, None).height;
            measured.height = measured.height.max(line_height * ctx.min_lines as f32);
        }
        measured
    }
}

/// The extent of an item list: (widest item width, tallest line height).
/// The line height is at least the font's empty-text line height, so an
/// empty list still measures one line tall.
fn items_extent(ctx: &MeasureCtx, measurer: &dyn TextMeasurer) -> (f32, f32) {
    let mut width = 0.0f32;
    let mut line_h = measurer.measure("", &ctx.text_style, None).height;
    for item in &ctx.items {
        let s = measurer.measure(item, &ctx.text_style, None);
        width = width.max(s.width);
        line_h = line_h.max(s.height);
    }
    (width, line_h)
}

/// The most times a layout is recomputed after the semantic pass moves
/// children. A pass reads the frames of the previous layout, so nested
/// baseline rows settle about one level per round and the layout runs to a
/// fixpoint: the pass is monotone (each round only moves children that
/// still differ by more than [`MARGIN_EPSILON`]), so it stops long before
/// this. Reaching the cap means a tree that does not settle, a bug: debug
/// builds assert, release builds keep the last round.
pub(crate) const SEMANTIC_ROUNDS: usize = 64;

/// The layout semantics that need a node's parent and its computed frames,
/// applied as margins on taffy styles between layout computations:
///
/// - **Alignment rects.** In a container whose style asks for them (the
///   layout primitives), each control's frame is pushed out by its
///   [`ControlMetrics::alignment_insets`] on the cross axis (left and right
///   in a column or grid, top and bottom in a row), so the *visible* edges
///   of a label, a field and a button line up instead of their frames. A
///   layout-only container among the children is pushed out by the insets
///   of what is at its left and right edges (`SemanticPass::side_insets`).
///   The main axis is untouched: gaps stay between frames.
/// - **First baselines.** In a `Row` aligned [`Align::Baseline`] (and each
///   row of a grid so aligned), every participating child gets the top
///   margin that brings its first baseline to the lowest one in the row.
///
/// Every child's margins are recomputed from its own style each time, so
/// nothing is left behind when a container's alignment changes. Returns
/// whether any taffy style changed, in which case the caller lays out again
/// (see [`SEMANTIC_ROUNDS`]); when nothing changed the last layout stands,
/// so a settled tree costs one walk and no extra layout.
///
/// Only what changed is visited: a node taffy had marked dirty before the
/// layout, or one whose frame size the layout changed (`state` recorded
/// both before it). A subtree with neither lays out as it did, so its
/// semantics stand.
pub(crate) fn apply_semantics(
    nodes: &SlotMap<LKey, Node>,
    taffy: &mut TaffyTree<MeasureCtx>,
    root: LKey,
    measurer: &dyn TextMeasurer,
    metrics: &dyn PlatformMetrics,
    state: &mut SemanticState<'_>,
) -> bool {
    let mut pass = SemanticPass {
        nodes,
        taffy,
        measurer,
        metrics,
        state,
        changed: false,
        floor_width: std::cell::Cell::new(None),
        stacked: std::cell::Cell::new(false),
    };
    if pass.needs_visit(root) {
        pass.visit(root);
    }
    if pass.changed {
        // What the coming layout must look at: the nodes this pass
        // restyled, and their ancestors.
        pass.state.dirty.clear();
        pass.state.sizes.clear();
        pass.record(root);
    }
    #[cfg(test)]
    if pass.changed {
        SEMANTIC_ROUNDS_RUN.with(|n| n.set(n.get() + 1));
    }
    pass.changed
}

/// What the semantic passes of one window layout share.
pub(crate) struct SemanticState<'a> {
    /// The labels' line limits and truncation, which the layout's measure
    /// function applies, so the passes measure as it does.
    policies: &'a HashMap<taffy::NodeId, TextPolicy>,
    /// The nodes taffy had marked dirty before the coming layout (a node
    /// whose style or content changed, and its ancestors).
    dirty: HashSet<LKey>,
    /// Frame sizes before the coming layout: the root's, and those of the
    /// children of every dirty node.
    sizes: HashMap<LKey, (f32, f32)>,
    /// Scroll views whose gutter this layout turned on from a layout at
    /// the gutter-less width (see [`SemanticPass::scroll_gutter`]).
    gutters_decided: HashSet<LKey>,
    /// Scroll views whose gutter this layout dropped to decide it again at
    /// the gutter-less width; once per layout.
    gutters_redecided: HashSet<LKey>,
    /// Every node dirty in any round of this layout: what the frame
    /// emission must walk (see [`Self::touched`]).
    touched: HashSet<LKey>,
    /// What the last layout left, kept between layouts.
    memo: &'a mut SecondaryMap<LKey, NodeMemo>,
}

impl<'a> SemanticState<'a> {
    pub(crate) fn new(
        policies: &'a HashMap<taffy::NodeId, TextPolicy>,
        memo: &'a mut SecondaryMap<LKey, NodeMemo>,
    ) -> Self {
        Self {
            policies,
            dirty: HashSet::new(),
            sizes: HashMap::new(),
            gutters_decided: HashSet::new(),
            gutters_redecided: HashSet::new(),
            touched: HashSet::new(),
            memo,
        }
    }

    /// The nodes dirty in any round of this layout. A node outside it laid
    /// out from the same style and subtree as before, so if its box is the
    /// same its subtree's frames are too.
    pub(crate) fn touched(self) -> HashSet<LKey> {
        self.touched
    }
}

/// What the scroll-ancestor relaxation found for a subtree: whether a
/// `Scroll` lives in it, and whether its height was bounded (a node is
/// relaxed only in a bounded region, so the answer holds for that bound).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct ScrollWalk {
    pub(crate) contains: bool,
    pub(crate) bounded: bool,
}

/// What the layout pass knew of a node after the last layout (WS-9 Phase
/// D), so the next layout looks only at what changed. Kept per node in
/// `Tree::layout_memo`; a removed node's entry goes with its key.
#[derive(Default)]
pub(crate) struct NodeMemo {
    /// Whether a `Scroll` lives in the subtree (`None` until known), for
    /// the scroll-ancestor relaxation, and the bound it was walked with.
    pub(crate) contains_scroll: Option<ScrollWalk>,
    /// How a column last placed its children (see [`Placed`]).
    placed: Option<Placed>,
    /// A scroll view's committed gutter decision (see [`ScrollMemo`]).
    scroll: Option<ScrollMemo>,
    /// How far right what the thumb must not cover reaches in the node, and
    /// the node's width then (see [`SemanticPass::content_edge`]); dropped
    /// when anything in it changes.
    edge: Option<(f32, f32)>,
    /// What the frame emission last sent for the node and its children.
    pub(crate) emitted: Option<crate::runtime::tree::layout_pass::Emitted>,
}

/// A column's children as the semantic pass last gave them their
/// margins: while the column keeps these children and its alignment, a
/// clean child keeps the margins it has (a column sets no baseline).
#[derive(PartialEq)]
struct Placed {
    alignment_rects: bool,
    children: Vec<LKey>,
}

/// A scroll view's viewport size, content height and what its thumb would
/// need when its gutter was last looked at.
#[derive(Clone, Copy)]
struct ScrollMemo {
    viewport: (f32, f32),
    content_height: f32,
    /// How much of the clearance the content did not leave by itself.
    lacking: f32,
}

/// Whether a scroll thumb must not cover `node` itself (see
/// [`SemanticPass::content_edge`]).
fn keeps_clear(node: &Node) -> bool {
    use crate::protocol::{AccessibilityRole, Prop};
    match node.kind {
        ElementKind::Column
        | ElementKind::Row
        | ElementKind::Spacer
        | ElementKind::Scroll
        | ElementKind::SplitView
        | ElementKind::Shape
        | ElementKind::Divider => false,
        ElementKind::Surface => {
            let has = |prop: Prop| node.applied_props.contains(&prop);
            let row = has(Prop::AccessibilityRole(AccessibilityRole::List))
                || has(Prop::AccessibilityRole(AccessibilityRole::ListItem));
            !row && (node.style.control_kind.is_some()
                || node.explicit_focusable == Some(true)
                || has(Prop::Focusable(true)))
        }
        _ => true,
    }
}

/// See [`SemanticPass::through`].
fn through(nodes: &SlotMap<LKey, Node>, mut key: LKey) -> LKey {
    while nodes[key].layout_transparent && nodes[key].children.len() == 1 {
        key = nodes[key].children[0];
    }
    key
}

/// Give every collapsing grid under `root` the columns its style asks for
/// again, for a window that has a new width. The tracks a grid settled on
/// at the old one (`SemanticPass::collapse_grid`) are part of its
/// min-content size, and would hold what is around it at that width: it
/// would then never see that it no longer fits, or fits again. Decided
/// afresh, a window resized to a width lays out as one opened at it.
pub(crate) fn unstack_grids(
    nodes: &SlotMap<LKey, Node>,
    taffy: &mut TaffyTree<MeasureCtx>,
    root: LKey,
) {
    let mut left = vec![root];
    while let Some(key) = left.pop() {
        let node = &nodes[key];
        left.extend(&node.children);
        let Some(grid) = node.style.semantics().and_then(|s| s.grid.as_ref()) else {
            continue;
        };
        if grid.collapse != GridCollapse::Stack {
            continue;
        }
        let current = taffy.style(node.taffy).expect("taffy style");
        let plain: Vec<_> = grid.columns.iter().map(|c| c.track()).collect();
        if current.grid_template_columns == plain {
            continue;
        }
        let stacked = current.grid_template_columns.len() != plain.len();
        let mut container = current.clone();
        container.grid_template_columns = plain;
        taffy
            .set_style(node.taffy, container)
            .expect("taffy set_style");
        if !stacked {
            continue;
        }
        for &c in &node.children {
            // A keyed row's or a `Dyn`'s cell is its own child's.
            let cell = &nodes[through(nodes, c)];
            let mut style = taffy.style(nodes[c].taffy).expect("taffy style").clone();
            apply_grid(&mut style, &cell.style);
            taffy
                .set_style(nodes[c].taffy, style)
                .expect("taffy set_style");
        }
    }
}

/// The part of [`apply_semantics`] that needs no computed layout, applied
/// before the layout is computed so the semantic pass after it finds
/// nothing to change unless a baseline moved (WS-9 Phase D: a rebuilt
/// subtree otherwise cost a second layout every time).
///
/// It walks only the nodes taffy has marked dirty (what changed since the
/// last layout, and its ancestors), and records them and their children's
/// sizes in `state` for the passes after the layout.
pub(crate) fn apply_static_semantics(
    nodes: &SlotMap<LKey, Node>,
    taffy: &mut TaffyTree<MeasureCtx>,
    root: LKey,
    measurer: &dyn TextMeasurer,
    metrics: &dyn PlatformMetrics,
    state: &mut SemanticState<'_>,
) {
    let mut pass = SemanticPass {
        nodes,
        taffy,
        measurer,
        metrics,
        state,
        changed: false,
        floor_width: std::cell::Cell::new(None),
        stacked: std::cell::Cell::new(false),
    };
    let size = pass.size(root);
    pass.state.sizes.insert(root, size);
    pass.place_statically(root);
}

#[cfg(test)]
thread_local! {
    /// Semantic passes that changed something (so the layout ran again),
    /// on this thread. Tests compare it to show a settled tree costs no
    /// extra layout.
    pub(crate) static SEMANTIC_ROUNDS_RUN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Nodes the semantic passes (before and after each layout) visited, on
    /// this thread. Tests compare it to show the passes walk the changed
    /// path, not the tree.
    pub(crate) static SEMANTIC_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Nodes asked how far their visible edges are in, on this thread.
    pub(crate) static EDGE_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Margins the semantic passes looked at (`set_margin` calls), on this
    /// thread.
    pub(crate) static MARGINS_SET: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Which of `grid`'s fill columns get less than their minimum when the
/// fill columns share `room` (the grid's width less its gaps and padding)
/// by their shares alone. One given its minimum leaves the others less, so
/// this looks again until none is added.
fn short_columns(grid: &crate::style::GridTemplate, mins: &[f32], room: f32) -> Vec<bool> {
    let share = |i: usize| match grid.columns[i].width {
        ColumnWidth::Fill(share) => Some(share.max(0.0)),
        _ => None,
    };
    let mut short = vec![false; mins.len()];
    loop {
        let flexible = |i: &usize| share(*i).is_some() && !short[*i];
        let taken: f32 = (0..mins.len())
            .filter(|i| !flexible(i))
            .map(|i| mins[i])
            .sum();
        let shares: f32 = (0..mins.len()).filter(flexible).filter_map(share).sum();
        let next = (0..mins.len()).filter(flexible).find(|&i| {
            let width = (room - taken) * share(i).unwrap_or(0.0) / shares.max(f32::EPSILON);
            width + MARGIN_EPSILON < mins[i]
        });
        match next {
            Some(i) => short[i] = true,
            None => return short,
        }
    }
}

struct SemanticPass<'a, 's> {
    nodes: &'a SlotMap<LKey, Node>,
    taffy: &'a mut TaffyTree<MeasureCtx>,
    measurer: &'a dyn TextMeasurer,
    metrics: &'a dyn PlatformMetrics,
    state: &'a mut SemanticState<'s>,
    changed: bool,
    /// The content width of the grid whose columns are being decided, for
    /// a [`GridFloor`](crate::style::GridFloor) in its cells; none while
    /// no grid is (a floor then counts as nothing).
    floor_width: std::cell::Cell<Option<f32>>,
    /// Whether [`SemanticPass::min_width`] counts a collapsing grid as
    /// stacked, its narrowest, rather than at its columns.
    stacked: std::cell::Cell<bool>,
}

/// How a container lays its children out, for the semantic pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Row,
    Column,
    Grid,
}

impl SemanticPass<'_, '_> {
    fn visit(&mut self, key: LKey) {
        #[cfg(test)]
        SEMANTIC_VISITS.with(|n| n.set(n.get() + 1));
        let nodes = self.nodes;
        let node = &nodes[key];
        if node.children.is_empty() {
            return;
        }
        // Hidden, it and everything in it is 0 wide: a grid would stack for
        // want of room, and one sized by its content would then stay
        // stacked once shown. Showing it marks it dirty, and its subtree
        // is visited at its real size.
        if self.is_hidden(node) {
            return;
        }
        // Whether this subtree's content changed in this pass: a scroll
        // view decides its gutter only once its content has settled at the
        // width it has (a grid inside may change its shape first).
        let outer = std::mem::take(&mut self.changed);
        for &child in &node.children {
            if self.needs_visit(child) {
                self.visit(child);
            }
        }
        self.collapse_grid(key);
        self.place_children(key);
        if node.kind == ElementKind::Scroll {
            let settled = !self.changed;
            self.scroll_gutter(key, settled);
        }
        self.changed |= outer;
    }

    /// Whether `node` is left out of the layout.
    fn is_hidden(&self, node: &Node) -> bool {
        self.taffy
            .style(node.taffy)
            .is_ok_and(|s| s.display == Display::None)
    }

    /// Whether the layout just computed may have changed `key`'s
    /// semantics: it was dirty before the layout, or the layout changed its
    /// frame size (or its size was not recorded). Otherwise it and its
    /// subtree laid out exactly as before.
    fn needs_visit(&self, key: LKey) -> bool {
        self.state.dirty.contains(&key)
            || self
                .state
                .sizes
                .get(&key)
                .is_none_or(|&before| before != self.size(key))
    }

    /// `key`'s frame size in the current layout.
    fn size(&self, key: LKey) -> (f32, f32) {
        let size = self.layout(key).size;
        (size.width, size.height)
    }

    /// Record the dirty nodes under `key` and their children's sizes for
    /// the passes after the coming layout, changing nothing.
    fn record(&mut self, key: LKey) {
        let nodes = self.nodes;
        let node = &nodes[key];
        if !self.taffy.dirty(node.taffy).unwrap_or(true) {
            return;
        }
        self.mark_dirty(key);
        for &child in &node.children {
            let size = self.size(child);
            self.state.sizes.insert(child, size);
            self.record(child);
        }
    }

    fn mark_dirty(&mut self, key: LKey) {
        self.state.dirty.insert(key);
        self.state.touched.insert(key);
        if let Some(memo) = self.state.memo.get_mut(key) {
            memo.edge = None;
        }
    }

    /// Whether the grid `node` is laid out stacked: its taffy columns are
    /// not the ones its style asks for.
    fn is_collapsed(&self, node: &Node) -> bool {
        let Some(grid) = node.style.semantics().and_then(|s| s.grid.as_ref()) else {
            return false;
        };
        grid.collapse == GridCollapse::Stack
            && grid.columns.len() > 1
            && self
                .taffy
                .style(node.taffy)
                .is_ok_and(|t| t.grid_template_columns.len() != grid.columns.len())
    }

    /// `Grid::collapse(GridCollapse::Stack)` (WS-9 Phase D): a grid whose
    /// own width is less than its columns' minimum widths plus gaps lays
    /// its cells out as one column, in row-major order, and goes back to
    /// its columns when it is wide enough again. Only taffy styles change:
    /// no widget is created or destroyed. The minimums come from the
    /// cells' content (see [`Self::min_width`]), so the decision is the
    /// same whichever way the grid is laid out now.
    fn collapse_grid(&mut self, key: LKey) {
        let nodes = self.nodes;
        let node = &nodes[key];
        let Some(grid) = node.style.semantics().and_then(|s| s.grid.as_ref()) else {
            return;
        };
        if grid.collapse != GridCollapse::Stack || grid.columns.len() < 2 {
            return;
        }
        let width = self.layout(key).size.width;
        let padding = horizontal_padding(self.taffy.style(node.taffy).expect("taffy style"));
        // The minimums with the cells' grid floors decide; the tracks
        // keep the minimums without them, so a floor (a share of the
        // grid's width now) never becomes the grid's own min-content and
        // holds it at this width.
        let outer = self.floor_width.replace(Some(width - padding));
        let (mins, extra) = self.grid_column_mins(key);
        self.floor_width.set(None);
        let (content_mins, _) = self.grid_column_mins(key);
        self.floor_width.set(outer);
        let floored = mins != content_mins;
        // While a floor holds, each fit column is at most what the other
        // columns' minimums (with their floors) leave.
        let cap = |i: usize| {
            let others: f32 = mins
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, &m)| m)
                .sum();
            (width - extra - others).max(mins[i])
        };
        let collapse = width + MARGIN_EPSILON < mins.iter().sum::<f32>() + extra;
        let was = self.is_collapsed(node);
        let mut changed = false;
        // A line that leaves its edges to its parent (a form's entry) gives
        // a minimum only to the columns whose share is less than it. The
        // others then get what is left, which is enough, and the line's own
        // min-content is less than what it stacks at: with every minimum
        // in it, the line would hold its container at its columns' width
        // and never see the narrower one.
        let raw = node.style.semantics().is_some_and(|s| !s.alignment_rects);
        let short = raw.then(|| short_columns(grid, &content_mins, width - extra));
        let least = |i: usize, min: f32| match &short {
            Some(short) if !short[i] => 0.0,
            _ => min,
        };
        // The tracks: one while stacked; else the columns, each fill column
        // at least its cells' content minimum and each fit column within
        // its cap, so a grid that keeps its columns has room for them.
        let template: Vec<taffy::GridTemplateComponent<String>> = if collapse {
            vec![taffy::GridTemplateComponent::Single(minmax(
                length(self.stacked_min_width(key)),
                fr(1.0_f32),
            ))]
        } else {
            grid.columns
                .iter()
                .zip(&content_mins)
                .enumerate()
                .map(|(i, (c, &min))| match c.width {
                    ColumnWidth::Fill(share) => taffy::GridTemplateComponent::Single(minmax(
                        length(least(i, min)),
                        fr(share.max(0.0)),
                    )),
                    ColumnWidth::Fit if floored => taffy::GridTemplateComponent::Single(minmax(
                        min_content(),
                        fit_content(length(cap(i))),
                    )),
                    _ => c.track(),
                })
                .collect()
        };
        let current = self.taffy.style(node.taffy).expect("taffy style");
        // While the plain tracks already give each fill column its
        // minimum, they stay: a minimum is set only where a column came
        // out narrower (a label wider than its share), so an ordinary
        // layout costs no second round.
        let plain: Vec<_> = grid.columns.iter().map(|c| c.track()).collect();
        // Judged by the column tracks taffy laid out, not by the cells: a
        // fixed-width cell can be wider than the track it overflows, so a
        // cell's width says nothing of its column's.
        let roomy = !collapse
            && current.grid_template_columns == plain
            && match self.taffy.detailed_layout_info(node.taffy) {
                taffy::DetailedLayoutInfo::Grid(info) => {
                    let tracks = &info.columns;
                    let first = usize::from(tracks.negative_implicit_tracks);
                    grid.columns.iter().enumerate().all(|(i, c)| {
                        let Some(&size) = tracks.sizes.get(first + i) else {
                            return false;
                        };
                        match c.width {
                            ColumnWidth::Fill(_) => size + MARGIN_EPSILON >= mins[i],
                            ColumnWidth::Fit if floored => size <= cap(i) + MARGIN_EPSILON,
                            _ => true,
                        }
                    })
                }
                _ => false,
            };
        if !roomy && current.grid_template_columns != template {
            let mut container = current.clone();
            apply_grid(&mut container, &node.style);
            container.grid_template_columns = template;
            self.taffy
                .set_style(node.taffy, container)
                .expect("taffy set_style");
            changed = true;
        }
        if !collapse && !was {
            if changed {
                self.changed = true;
            }
            return;
        }
        // Stacked rows: each visible cell its own, in row-major order (a
        // control spanning rows too). Only a cell marked behind the others
        // (a section's background, one row or several) covers the stacked
        // rows of the rows it covered instead of taking one; a hidden cell
        // takes none, so it leaves no gap. A stacked grid is placed again
        // whenever it is visited, since a cell may have been shown or
        // hidden.
        let through: Vec<LKey> = node.children.iter().map(|&c| self.through(c)).collect();
        let cell_of = |i: usize| nodes[through[i]].style.semantics().and_then(|s| s.cell);
        let hidden = |i: usize| nodes[node.children[i]].hidden || nodes[through[i]].hidden;
        let covers = |cell: &crate::style::GridCell| cell.behind;
        let mut order: Vec<(u16, u16, usize)> = Vec::new();
        for i in 0..node.children.len() {
            if let Some(cell) = cell_of(i) {
                if !covers(&cell) && !hidden(i) {
                    order.push((cell.row, cell.column, i));
                }
            }
        }
        order.sort_unstable();
        let mut stacked: HashMap<usize, u16> = HashMap::new();
        let mut first_of_row: HashMap<u16, (u16, u16)> = HashMap::new();
        for (n, &(row, _, i)) in order.iter().enumerate() {
            let n = u16::try_from(n).unwrap_or(u16::MAX);
            stacked.insert(i, n);
            let entry = first_of_row.entry(row).or_insert((n, 0));
            entry.1 += 1;
        }
        for (i, &c) in node.children.iter().enumerate() {
            let target = nodes[c].taffy;
            let current = self.taffy.style(target).expect("taffy style");
            let mut style = current.clone();
            let child = &nodes[self.through(c)];
            apply_grid(&mut style, &child.style);
            if let (true, Some(cell)) = (collapse, cell_of(i)) {
                let placed = match stacked.get(&i) {
                    Some(&n) => Some((n, 1)),
                    // Hidden: not laid out, so left where its cell is.
                    None if hidden(i) => None,
                    None => {
                        // Covering: from the first stacked row of its
                        // first row over every stacked row of the rows it
                        // covers.
                        let mut start = None;
                        let mut rows = 0u16;
                        for row in cell.row..cell.row.saturating_add(cell.row_span) {
                            if let Some(&(first, count)) = first_of_row.get(&row) {
                                start.get_or_insert(first);
                                rows += count;
                            }
                        }
                        Some((start.unwrap_or(0), rows.max(1)))
                    }
                };
                if let Some((start, rows)) = placed {
                    style.grid_row = taffy::Line {
                        start: line(grid_line(start)),
                        end: span(rows.clamp(1, GRID_MAX_TRACKS)),
                    };
                    style.grid_column = taffy::Line {
                        start: line(1),
                        end: span(1),
                    };
                    style.justify_self = None;
                }
            }
            if style != *current {
                self.taffy
                    .set_style(target, style)
                    .expect("taffy set_style");
                changed = true;
            }
        }
        if changed {
            self.changed = true;
        }
    }

    /// The narrowest a grid's columns go: per column the widest of its
    /// one-column cells at their minimum width (fixed columns their
    /// width), plus the gaps between columns and the grid's padding. A cell
    /// spanning rows counts in its column; a backdrop does not.
    fn grid_min_width(&self, key: LKey) -> f32 {
        // A nested grid's floors are its own to decide, at its own width.
        let outer = self.floor_width.replace(None);
        let (mins, extra) = self.grid_column_mins(key);
        self.floor_width.set(outer);
        let stacks = self.nodes[key]
            .style
            .semantics()
            .and_then(|s| s.grid.as_ref())
            .is_some_and(|g| g.collapse == GridCollapse::Stack);
        if self.stacked.get() && stacks {
            let padding = horizontal_padding(
                self.taffy
                    .style(self.nodes[key].taffy)
                    .expect("taffy style"),
            );
            return mins.iter().copied().fold(0.0, f32::max) + padding;
        }
        mins.iter().sum::<f32>() + extra
    }

    /// The narrowest the cells of the grid `key` go once they are stacked,
    /// grids in them too: what its one column is never less than, so that
    /// a container shares its width by what each child needs. Only the
    /// minimums the cells set themselves count (a date field's parts, a
    /// control's least width), and what cannot wrap: wrapping text can be
    /// cut, and a width that is only preferred gives way.
    fn stacked_min_width(&self, key: LKey) -> f32 {
        let outer = self.stacked.replace(true);
        let (mins, _) = self.grid_column_mins(key);
        self.stacked.set(outer);
        mins.into_iter().fold(0.0, f32::max)
    }

    /// Each column's minimum width (see [`Self::grid_min_width`]), and the
    /// gaps between the columns plus the grid's padding.
    fn grid_column_mins(&self, key: LKey) -> (Vec<f32>, f32) {
        let nodes = self.nodes;
        let node = &nodes[key];
        let Some(grid) = node.style.semantics().and_then(|s| s.grid.as_ref()) else {
            return (Vec::new(), 0.0);
        };
        let mut columns: Vec<f32> = grid
            .columns
            .iter()
            .map(|c| match c.width {
                ColumnWidth::Points(points) => points.max(0.0),
                _ => 0.0,
            })
            .collect();
        for &c in &node.children {
            let child = &nodes[self.through(c)];
            let Some(cell) = child.style.semantics().and_then(|s| s.cell) else {
                continue;
            };
            let column = usize::from(cell.column);
            if cell.span != 1 || cell.behind || column >= columns.len() || child.hidden {
                continue;
            }
            if matches!(grid.columns[column].width, ColumnWidth::Points(_)) {
                continue;
            }
            let outer = self.min_width(c) + self.horizontal_margins(nodes[c].taffy);
            columns[column] = columns[column].max(outer);
        }
        let style = self.taffy.style(node.taffy).expect("taffy style");
        let gap = points(style.gap.width).unwrap_or(0.0);
        let extra = gap * (columns.len().saturating_sub(1)) as f32 + horizontal_padding(style);
        (columns, extra)
    }

    /// A node's minimum content width, without laying it out: a leaf's
    /// min-content measurement (at least its minimum width), a row's
    /// children side by side, a column's widest child, a grid's
    /// [`Self::grid_min_width`].
    fn min_width(&self, key: LKey) -> f32 {
        let nodes = self.nodes;
        let node = &nodes[key];
        if node.hidden {
            return 0.0;
        }
        let style = self.taffy.style(node.taffy).expect("taffy style");
        if let Some(fixed) = points_dim(style.size.width) {
            // A stacked grid's cells shrink as far as they are let; one
            // that does not shrink keeps its width.
            return match self.stacked.get() && style.flex_shrink > 0.0 {
                true => points_dim(style.min_size.width).map_or(0.0, |least| least.min(fixed)),
                false => fixed,
            };
        }
        let mut floor = points_dim(style.min_size.width).unwrap_or(0.0);
        if let (Some(grid_floor), Some(width)) = (
            node.style.semantics().and_then(|s| s.grid_floor),
            self.floor_width.get(),
        ) {
            floor = floor.max(grid_floor.resolve(width));
        }
        if node.children.is_empty() && self.stacked.get() {
            // Text can be cut or wrapped there too: only a minimum of its
            // own holds, so the grid's one column stays in the window.
            return floor;
        }
        if node.children.is_empty() {
            // As the layout measures it: a truncating label can shrink.
            let measured = self.taffy.get_node_context(node.taffy).map_or(0.0, |ctx| {
                self.measure_node(
                    node.taffy,
                    taffy::Size::NONE,
                    taffy::Size {
                        width: AvailableSpace::MinContent,
                        height: AvailableSpace::MaxContent,
                    },
                    ctx,
                )
                .width
            });
            return (measured + horizontal_padding(style)).max(floor);
        }
        if node.kind == ElementKind::Scroll {
            return floor;
        }
        if node.style.semantics().is_some_and(|s| s.grid.is_some()) {
            return self.grid_min_width(key).max(floor);
        }
        let children = node.children.iter().filter(|&&c| !nodes[c].hidden);
        let outer = |c: LKey| self.min_width(c) + self.horizontal_margins(nodes[c].taffy);
        let content = if style.flex_direction == FlexDirection::Row {
            let gap = points(style.gap.width).unwrap_or(0.0);
            let mut n = 0usize;
            let sum: f32 = children.inspect(|_| n += 1).map(|&c| outer(c)).sum();
            sum + gap * n.saturating_sub(1) as f32
        } else {
            children.map(|&c| outer(c)).fold(0.0, f32::max)
        };
        (content + horizontal_padding(style)).max(floor)
    }

    fn horizontal_margins(&self, node: taffy::NodeId) -> f32 {
        let style = self.taffy.style(node).expect("taffy style");
        let m = |l: LengthPercentageAuto| l.resolve_to_option(0.0, |_, _| 0.0).unwrap_or(0.0);
        m(style.margin.left) + m(style.margin.right)
    }

    /// The scroll gutter (WS-9 Phase D): when a scroll view's content
    /// overflows its viewport vertically and the platform's scroll bars
    /// take room from it ([`ScrollMetrics::reserved`] is positive), the
    /// content is laid out in the viewport less the gutter, so nothing ends
    /// under the scroll bar. Content that fits, or overlay scroll bars,
    /// leave the layout as it was. A measurer's permanent
    /// [`scrollbar_inset`](crate::protocol::TextMeasurer::scrollbar_inset)
    /// is kept in every case.
    ///
    /// The gutter is decided at the gutter-less width, with the content
    /// settled there (`settled`: this pass changed nothing below the scroll
    /// view, so a grid inside has its shape for that width), so a window
    /// opened at a size and one resized to it lay out the same, and a
    /// scroll bar cannot keep itself on screen. A gutter, once on, is
    /// kept while the content still overflows the narrowed viewport,
    /// unless the viewport changed size or the content got shorter since:
    /// then it is dropped for a round to decide again at the full width.
    /// So an edit that keeps the content's height (a changed row) lays
    /// nothing out at another width. Content that fits the narrowed
    /// viewport fits the wider one too, so its gutter goes at once.
    ///
    /// Overlay scroll bars whose platform asks for room
    /// ([`ScrollMetrics::clearance`]) get a gutter the same way, as wide as
    /// what the content's own trailing space lacks of it: a page with
    /// enough padding does not move. If the content at that width lacks
    /// some still (a grid stacked, and its controls reach the edge now), it
    /// takes the whole clearance: a layout only ever narrows it from there.
    ///
    /// [`ScrollMetrics::reserved`]: crate::metrics::ScrollMetrics::reserved
    /// [`ScrollMetrics::clearance`]: crate::metrics::ScrollMetrics::clearance
    fn scroll_gutter(&mut self, key: LKey, settled: bool) {
        let (permanent, gutter) = self.gutters(key);
        let clearance = self.clearance(key, gutter);
        if (gutter <= permanent + MARGIN_EPSILON && clearance <= 0.0) || !settled {
            return;
        }
        let taffy_node = self.nodes[key].taffy;
        let current = self.scrollbar_width(taffy_node);
        let layout = self.layout(key);
        let (viewport, content_height) = (
            (layout.size.width, layout.size.height),
            layout.content_size.height,
        );
        let overflows = content_height > viewport.1 + MARGIN_EPSILON;
        let lacking = if overflows && clearance > 0.0 {
            let nodes = self.nodes;
            let mut edge = f32::NEG_INFINITY;
            for &child in &nodes[key].children {
                edge = edge.max(self.layout(child).location.x + self.content_edge(child));
            }
            (clearance - (viewport.0 - edge)).clamp(0.0, clearance)
        } else {
            0.0
        };
        let now = ScrollMemo {
            viewport,
            content_height,
            lacking,
        };
        let before = self.state.memo.get(key).and_then(|m| m.scroll);
        if let Some(memo) = self.state.memo.entry(key).map(|e| e.or_default()) {
            memo.scroll = Some(now);
        }
        let on = current > permanent + MARGIN_EPSILON;
        if self.state.gutters_decided.contains(&key) {
            if on && lacking > MARGIN_EPSILON && current < clearance - MARGIN_EPSILON {
                self.set_scrollbar_width(taffy_node, clearance);
                self.changed = true;
            }
            return;
        }
        let want = if !on {
            // At the full width: exact.
            if !overflows {
                return;
            }
            self.state.gutters_decided.insert(key);
            gutter.max(lacking)
        } else if !overflows {
            permanent
        } else {
            let resized = before.is_none_or(|b| b.viewport != now.viewport);
            let shorter =
                before.is_some_and(|b| now.content_height < b.content_height - MARGIN_EPSILON);
            let moved = before.is_some_and(|b| (now.lacking - b.lacking).abs() > MARGIN_EPSILON);
            if !(resized || shorter || moved) || !self.state.gutters_redecided.insert(key) {
                return;
            }
            permanent
        };
        if (want - current).abs() < MARGIN_EPSILON {
            return;
        }
        self.set_scrollbar_width(taffy_node, want);
        self.changed = true;
    }

    /// The measurer's permanent gutter and the gutter an overflowing scroll
    /// view reserves. The permanent one (`TextMeasurer::scrollbar_inset`,
    /// which Win32 reports and the tree reserves at creation) is the floor:
    /// it applies whether or not the content overflows.
    fn gutters(&self, key: LKey) -> (f32, f32) {
        let bars = crate::protocol::ScrollBars::of(&self.nodes[key].applied_props);
        let permanent = self.measurer.scrollbar_inset_for(bars);
        (
            permanent,
            self.metrics.scroll_metrics().reserved().max(permanent),
        )
    }

    /// The room an overlay scroll bar of scroll view `key` needs over its
    /// content: none for a bar with a gutter (`gutter` is positive), or
    /// where the app lets the bar cover it.
    fn clearance(&self, key: LKey, gutter: f32) -> f32 {
        use crate::view::ScrollClearance;
        let node = &self.nodes[key];
        let own = node.style.semantics().map(|s| s.scroll_clearance);
        let clearance = self.metrics.scroll_metrics().clearance;
        if gutter > 0.0 || own == Some(ScrollClearance::Overlay) || !clearance.is_finite() {
            return 0.0;
        }
        clearance.max(0.0)
    }

    /// How far right, in `key`'s own coordinates, what the user reads or
    /// operates in it reaches (`-∞` with nothing of the kind): texts,
    /// images, controls and surfaces that act as one. Fills, shapes,
    /// dividers, lists and their rows may lie under a scroll thumb; what is
    /// in them counts. A nested scroll view that overflows has a thumb of
    /// its own at its edge.
    fn content_edge(&mut self, key: LKey) -> f32 {
        let nodes = self.nodes;
        let node = &nodes[key];
        if self.is_hidden(node) {
            return f32::NEG_INFINITY;
        }
        let layout = self.layout(key);
        let (width, height, content) = (
            layout.size.width,
            layout.size.height,
            layout.content_size.height,
        );
        if let Some((edge, at)) = self.state.memo.get(key).and_then(|m| m.edge) {
            if at == width {
                return edge;
            }
        }
        let mut edge = if keeps_clear(node) {
            width
        } else {
            f32::NEG_INFINITY
        };
        if edge < width {
            for &child in &node.children {
                let x = self.layout(child).location.x;
                edge = edge.max(x + self.content_edge(child));
            }
        }
        if node.kind == ElementKind::Scroll && edge.is_finite() {
            let thumb = content > height + MARGIN_EPSILON;
            edge = if thumb { width } else { edge.min(width) };
        }
        if let Some(memo) = self.state.memo.entry(key).map(|e| e.or_default()) {
            memo.edge = Some((edge, width));
        }
        edge
    }

    fn scrollbar_width(&self, node: taffy::NodeId) -> f32 {
        self.taffy.style(node).expect("taffy style").scrollbar_width
    }

    fn set_scrollbar_width(&mut self, node: taffy::NodeId, width: f32) {
        let mut style = self.taffy.style(node).expect("taffy style").clone();
        style.scrollbar_width = width;
        self.taffy.set_style(node, style).expect("taffy set_style");
    }

    fn axis(&self, node: &Node) -> Axis {
        if node.style.semantics().is_some_and(|s| s.grid.is_some()) {
            // A collapsed grid is one column of cells, each on its own row.
            if self.is_collapsed(node) {
                return Axis::Column;
            }
            Axis::Grid
        } else if node.kind == ElementKind::Row {
            Axis::Row
        } else {
            Axis::Column
        }
    }

    /// Whether `node` aligns its children's visible edges to its frame: a
    /// primitive does, and so does a grid while it is stacked (its cells
    /// share both edges, whichever column each came from).
    fn aligns_edges(&self, node: &Node) -> bool {
        node.style.semantics().is_some_and(|s| s.alignment_rects) || self.is_collapsed(node)
    }

    /// Whether `child` takes part in its parent's baseline alignment.
    fn aligns_baseline(parent: &Node, axis: Axis, child: &Node) -> bool {
        if axis == Axis::Column || child.hidden {
            return false;
        }
        // A divider stretches across the row and a spacer has no content:
        // neither has a line to align unless the app says so.
        if matches!(child.kind, ElementKind::Divider | ElementKind::Spacer)
            && child.style.align_self.is_none()
        {
            return false;
        }
        // A cell spanning rows or lying behind others (a background)
        // belongs to no one row's line.
        if child
            .style
            .semantics()
            .and_then(|s| s.cell)
            .is_some_and(|cell| cell.row_span > 1 || cell.behind)
        {
            return false;
        }
        match child.style.align_self {
            Some(align) => align == Align::Baseline,
            None => parent.style.align_items == Some(Align::Baseline),
        }
    }

    /// The node that lays out in `key`'s place: `key` itself, or for a
    /// layout-transparent host (a `list_keyed_with` row boundary) the child
    /// it hosts, whose outer layout the host has taken.
    fn through(&self, key: LKey) -> LKey {
        through(self.nodes, key)
    }

    fn place_children(&mut self, key: LKey) {
        let nodes = self.nodes;
        let parent = &nodes[key];
        // A transparent host's child fills it (its margins went to the
        // host), so there is nothing to place inside it.
        if parent.layout_transparent && parent.children.len() == 1 {
            return;
        }
        if self.place_column(key, |pass, c| pass.state.dirty.contains(&c)) {
            return;
        }
        let mut margins = self.static_margins(key);
        self.baseline_tops(
            key,
            &mut margins,
            |pass, c| Some(pass.baseline(c)),
            |pass, c| Some(pass.layout(c).size.height),
        );
        for (&c, m) in parent.children.iter().zip(margins) {
            self.set_margin(nodes[c].taffy, m);
        }
    }

    /// First baselines: per row (one row unless this is a grid), the
    /// lowest margin-top + baseline, then each child's top margin in
    /// `margins` makes up its difference. A child with no text (a slider,
    /// a switch) is centred on the row's first line of text: its middle
    /// goes where the middle of that line's glyphs is. In a row with no
    /// text at all, children align their bottom edges.
    ///
    /// `baseline` and `height` give a child's first baseline and frame
    /// height: from the computed layout, or [predicted](Self::predict_tops)
    /// before it. `None` from either (a prediction that cannot be made)
    /// leaves `margins` alone and returns `None`.
    fn baseline_tops(
        &self,
        key: LKey,
        margins: &mut [Edges],
        baseline: impl Fn(&Self, LKey) -> Option<Option<f32>>,
        height: impl Fn(&Self, LKey) -> Option<f32>,
    ) -> Option<()> {
        let nodes = self.nodes;
        let parent = &nodes[key];
        let axis = self.axis(parent);
        if axis == Axis::Column {
            return Some(());
        }
        let row_of = |child: &Node| match axis {
            Axis::Grid => child
                .style
                .semantics()
                .and_then(|s| s.cell)
                .map_or(0, |cell| cell.row),
            _ => 0,
        };
        // Per row, how far the first text child's baseline is below the
        // middle of its glyphs.
        let mut middles: HashMap<u16, f32> = HashMap::new();
        let mut anchors: Vec<Option<f32>> = vec![None; parent.children.len()];
        for (i, &c) in parent.children.iter().enumerate() {
            let child = &nodes[self.through(c)];
            if !Self::aligns_baseline(parent, axis, child) {
                continue;
            }
            anchors[i] = baseline(self, c)?;
            if anchors[i].is_some() {
                if let Some(middle) = self.glyph_middle(c) {
                    middles.entry(row_of(child)).or_insert(middle);
                }
            }
        }
        let mut lowest: HashMap<u16, f32> = HashMap::new();
        let mut tops: Vec<Option<(u16, f32)>> = vec![None; parent.children.len()];
        for (i, &c) in parent.children.iter().enumerate() {
            let child = &nodes[self.through(c)];
            if !Self::aligns_baseline(parent, axis, child) {
                continue;
            }
            let row = row_of(child);
            let baseline = match anchors[i] {
                Some(anchor) => anchor,
                None => {
                    let height = height(self, c)?;
                    match middles.get(&row) {
                        Some(middle) => height / 2.0 + middle,
                        None => height,
                    }
                }
            };
            let at = margins[i].top + baseline;
            tops[i] = Some((row, at));
            let max = lowest.entry(row).or_insert(at);
            *max = max.max(at);
        }
        for (i, top) in tops.into_iter().enumerate() {
            if let Some((row, at)) = top {
                margins[i].top += lowest.get(&row).copied().unwrap_or(at) - at;
            }
        }
        Some(())
    }

    /// A column's margins (it aligns no baselines, so they are its
    /// [static margins](Self::static_margins)), given only to the children
    /// `changed` names while the column keeps the children and alignment
    /// it had when it last placed them all: a clean child of an unchanged
    /// column keeps its margins, so a changed row of a long list sets one.
    /// Returns `false`, changing nothing, when `key` is not laid out as a
    /// column (rows and grids align baselines, which involve every child).
    fn place_column(&mut self, key: LKey, changed: impl Fn(&Self, LKey) -> bool) -> bool {
        let nodes = self.nodes;
        let node = &nodes[key];
        if self.axis(node) != Axis::Column {
            if let Some(memo) = self.state.memo.get_mut(key) {
                memo.placed = None;
            }
            return false;
        }
        let placed = Placed {
            alignment_rects: self.aligns_edges(node),
            children: Vec::new(),
        };
        let same = self
            .state
            .memo
            .get(key)
            .and_then(|m| m.placed.as_ref())
            .is_some_and(|p| {
                p.alignment_rects == placed.alignment_rects && p.children == node.children
            });
        let margins = self.static_margins_where(key, |pass, c| !same || changed(pass, c));
        for (&c, m) in node.children.iter().zip(margins) {
            if let Some(m) = m {
                self.set_margin(nodes[c].taffy, m);
            }
        }
        if !same {
            let placed = Placed {
                children: node.children.clone(),
                ..placed
            };
            if let Some(memo) = self.state.memo.entry(key).map(|e| e.or_default()) {
                memo.placed = Some(placed);
            }
        }
        true
    }

    /// Each child's margins as its style sets them, pushed out to its
    /// alignment rect: everything the pass sets that needs no computed
    /// layout. Only a baseline participant's top margin is added to later.
    fn static_margins(&self, key: LKey) -> Vec<Edges> {
        self.static_margins_where(key, |_, _| true)
            .into_iter()
            .map(|m| m.unwrap_or_default())
            .collect()
    }

    /// [`Self::static_margins`] of the children `wanted` names, `None` for
    /// the others.
    fn static_margins_where(
        &self,
        key: LKey,
        wanted: impl Fn(&Self, LKey) -> bool,
    ) -> Vec<Option<Edges>> {
        let nodes = self.nodes;
        let parent = &nodes[key];
        let axis = self.axis(parent);
        let alignment_rects = self.aligns_edges(parent);
        // A row's first and last children in its flow: the row's own edges
        // are its parent's to align; every gap between them is measured
        // between visible edges.
        let in_flow = |c: LKey| !nodes[c].hidden && nodes[c].style.absolute.is_none();
        let first = parent.children.iter().copied().find(|&c| in_flow(c));
        let last = parent.children.iter().copied().rfind(|&c| in_flow(c));
        parent
            .children
            .iter()
            .map(|&c| {
                if !wanted(self, c) {
                    return None;
                }
                let child = &nodes[self.through(c)];
                let mut m = child.style.margin;
                if alignment_rects {
                    match axis {
                        Axis::Column | Axis::Grid => {
                            let (left, right) = self.side_insets(c, axis);
                            m.left -= left;
                            m.right -= right;
                        }
                        Axis::Row => {
                            let insets = self.alignment_insets(child);
                            m.top -= insets.top;
                            m.bottom -= insets.bottom;
                            // Between siblings, the gap runs from one's
                            // visible edge to the next's (Auto Layout's
                            // rule): each gives its text inset on that side.
                            if in_flow(c) {
                                let (left, right) = self.side_insets(c, Axis::Row);
                                if Some(c) != first {
                                    m.left -= left;
                                }
                                if Some(c) != last {
                                    m.right -= right;
                                }
                            }
                        }
                    }
                }
                Some(m)
            })
            .collect()
    }

    /// Before a layout: give every child its [static
    /// margins](Self::static_margins), keeping the top margin of a child
    /// that aligns its baseline (that one depends on the layout). A node
    /// the store created or restyled since the last layout has only its
    /// style's margins; placing the static part now means the layout after
    /// it is the last one unless a baseline moves.
    fn place_statically(&mut self, key: LKey) {
        let nodes = self.nodes;
        let node = &nodes[key];
        // Unchanged since the last layout: its margins stand. (Read before
        // anything below is restyled, which would mark it dirty.)
        if !self.taffy.dirty(node.taffy).unwrap_or(true) {
            return;
        }
        #[cfg(test)]
        SEMANTIC_VISITS.with(|n| n.set(n.get() + 1));
        self.mark_dirty(key);
        if node.children.is_empty() {
            return;
        }
        for &child in &node.children {
            let size = self.size(child);
            self.state.sizes.insert(child, size);
        }
        for &child in &node.children {
            self.place_statically(child);
        }
        if node.layout_transparent && node.children.len() == 1 {
            return;
        }
        let axis = self.axis(node);
        if self.place_column(key, |pass, c| {
            pass.taffy.dirty(nodes[c].taffy).unwrap_or(true)
        }) {
            return;
        }
        if let Some(margins) = self.predict_tops(key) {
            for (&c, m) in node.children.iter().zip(margins) {
                self.set_margin(nodes[c].taffy, m);
            }
            return;
        }
        let margins = self.static_margins(key);
        for (&c, mut m) in node.children.iter().zip(margins) {
            let taffy_node = nodes[c].taffy;
            if Self::aligns_baseline(node, axis, &nodes[self.through(c)]) {
                let current = self
                    .taffy
                    .style(taffy_node)
                    .expect("taffy style")
                    .margin
                    .top;
                if let Some(top) = current.resolve_to_option(0.0, |_, _| 0.0) {
                    m.top = top;
                }
            }
            self.set_margin(taffy_node, m);
        }
    }

    /// Before a layout, a row's margins with its baseline participants'
    /// top margins predicted, when none of them has a baseline margin yet
    /// (every top margin is still its static one: the store just created or
    /// restyled them, so they have only their style's margins). Predicted
    /// from natural sizes, as the pass after the layout would place them if
    /// every text control in the row keeps to one line. `None` (keep the
    /// current top margins) when the row is already placed or the
    /// prediction needs a frame only the layout knows (a container whose
    /// line is not at its top). The pass after the layout still checks it:
    /// a wrong prediction (a label that wraps) costs the round it would have
    /// cost anyway, and a row whose baselines already meet with no margin
    /// predicts what it has.
    fn predict_tops(&self, key: LKey) -> Option<Vec<Edges>> {
        let nodes = self.nodes;
        let node = &nodes[key];
        let axis = self.axis(node);
        if axis == Axis::Column {
            return None;
        }
        let static_margins = self.static_margins(key);
        let unplaced = node.children.iter().zip(&static_margins).all(|(&c, m)| {
            if !Self::aligns_baseline(node, axis, &nodes[self.through(c)]) {
                return true;
            }
            let top = self
                .taffy
                .style(nodes[c].taffy)
                .expect("taffy style")
                .margin
                .top;
            top.resolve_to_option(0.0, |_, _| 0.0)
                .is_some_and(|top| (top - m.top).abs() < MARGIN_EPSILON)
        });
        if !unplaced {
            return None;
        }
        let mut margins = static_margins;
        self.baseline_tops(
            key,
            &mut margins,
            |pass, c| pass.predicted_baseline(c),
            |pass, c| pass.predicted_size(c).map(|s| s.height),
        )?;
        Some(margins)
    }

    /// [`Self::baseline`] before a layout: `Some(None)` for no text, `None`
    /// when it cannot be predicted (a container whose first line is not at
    /// its top edge plus padding and margin, a leaf of unknown size).
    fn predicted_baseline(&self, key: LKey) -> Option<Option<f32>> {
        let nodes = self.nodes;
        let node = &nodes[key];
        if node.hidden {
            return Some(None);
        }
        // A leaf, or a transparent host around one (one box: its frame is
        // the host's, its text the leaf's).
        let leaf = self.through(key);
        if nodes[leaf].children.is_empty() {
            if nodes[leaf].hidden || self.leaf_baseline(leaf, 0.0, 0.0).is_none() {
                return Some(None);
            }
            let size = self.predicted_size(key)?;
            return Some(self.leaf_baseline(leaf, size.width, size.height));
        }
        if node.kind == ElementKind::Scroll {
            return Some(None);
        }
        let Some(first) = self.line_child(key) else {
            return Some(None);
        };
        let top = self.predicted_top(key, first)?;
        Some(self.predicted_baseline(first)?.map(|b| top + b))
    }

    /// Where `child` will sit below the top of `parent`'s frame, when that
    /// needs no layout: the first child of a column packed at its start, or
    /// any child of a row that does not centre or end-align it, at
    /// `parent`'s top padding and border plus its own top margin.
    fn predicted_top(&self, parent: LKey, child: LKey) -> Option<f32> {
        use taffy::{AlignItems, Display, FlexDirection, JustifyContent};
        let nodes = self.nodes;
        let style = self.taffy.style(nodes[parent].taffy).ok()?;
        let child_style = self.taffy.style(nodes[child].taffy).ok()?;
        if style.display != Display::Flex {
            return None;
        }
        let at_top = match style.flex_direction {
            FlexDirection::Column => {
                let first = nodes[parent].children.iter().find(|&&c| !nodes[c].hidden);
                first == Some(&child)
                    && [
                        None,
                        Some(JustifyContent::START),
                        Some(JustifyContent::FLEX_START),
                    ]
                    .contains(&style.justify_content)
            }
            FlexDirection::Row => [
                None,
                Some(AlignItems::START),
                Some(AlignItems::FLEX_START),
                Some(AlignItems::STRETCH),
            ]
            .contains(&child_style.align_self.or(style.align_items)),
            _ => false,
        };
        if !at_top {
            return None;
        }
        let margin = child_style.margin.top.resolve_to_option(0.0, |_, _| 0.0)?;
        Some(points(style.padding.top)? + points(style.border.top)? + margin)
    }

    /// A leaf's frame size before a layout: its natural (one-line) size
    /// within its style's fixed and minimum sizes. `None` for a container.
    ///
    /// A transparent host around a leaf (a control that rebuilds itself on
    /// a theme change, WS-2C) is that leaf's box: the store gave the host
    /// the leaf's outer sizes and left the leaf filling it (`fill_host`), so
    /// the fixed, minimum and maximum sizes are read from the host and the
    /// content, padding and border from the leaf.
    fn predicted_size(&self, key: LKey) -> Option<taffy::Size<f32>> {
        let leaf_key = self.through(key);
        let node = &self.nodes[leaf_key];
        if !node.children.is_empty() {
            return None;
        }
        // Unchanged since the last layout: that layout's size, measured
        // then (a row whose other label changed measures only that one).
        if !self.state.dirty.contains(&key) {
            let size = self.layout(key).size;
            return Some(size);
        }
        let outer = self.taffy.style(self.nodes[key].taffy).ok()?;
        let style = self.taffy.style(node.taffy).ok()?;
        let fixed = |d: taffy::Dimension| d.into_option();
        let known = taffy::Size {
            width: fixed(outer.size.width),
            height: fixed(outer.size.height),
        };
        let ctx = self.taffy.get_node_context(node.taffy);
        let known = without_padding(known, style);
        // Without a measure context the style sizes it; only the height
        // matters to a baseline (the width only to how text wraps, and a
        // node without a context has no text to wrap).
        if ctx.is_none() && known.height.is_none() {
            return None;
        }
        let available = taffy::Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        };
        let natural = match ctx {
            Some(ctx) => self.measure_node(node.taffy, known, available, ctx),
            None => measure(known, available, None, self.measurer, self.metrics),
        };
        let edges = |a: LengthPercentage, b: LengthPercentage| Some(points(a)? + points(b)?);
        let clamp = |v: f32, min: taffy::Dimension, max: taffy::Dimension| {
            let v = min.into_option().map_or(v, |m| v.max(m));
            max.into_option().map_or(v, |m| v.min(m))
        };
        let width = natural.width
            + edges(style.padding.left, style.padding.right)?
            + edges(style.border.left, style.border.right)?;
        let height = natural.height
            + edges(style.padding.top, style.padding.bottom)?
            + edges(style.border.top, style.border.bottom)?;
        Some(taffy::Size {
            width: clamp(width, outer.min_size.width, outer.max_size.width),
            height: clamp(height, outer.min_size.height, outer.max_size.height),
        })
    }

    /// Measure a leaf as the layout's measure function does, with its
    /// label's line limit and truncation.
    fn measure_node(
        &self,
        node: taffy::NodeId,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<AvailableSpace>,
        ctx: &MeasureCtx,
    ) -> taffy::Size<f32> {
        crate::runtime::tree::layout_pass::measure_with_policy(
            known,
            available,
            Some(ctx),
            self.state.policies.get(&node),
            self.measurer,
            self.metrics,
        )
    }

    /// How far the visible left and right edges of `key` are inside its
    /// frame: a control's [`Self::alignment_insets`], or for a layout-only
    /// container the insets of what is at its own edges, so a label
    /// leading a row (or inside a wrapper) lines up as it would alone.
    ///
    /// A row's are its first visible child's left and its last one's
    /// right; a raw column's are what all its visible children share. A
    /// primitive column or a grid has aligned its children to its frame
    /// already. A column that packs its children at one side meets only
    /// that edge. A container of a set width, or one that clamps it, keeps
    /// its frame, and so does a side with padding or a margin: that space
    /// is from the frame. In a grid's columns such a space on either side
    /// keeps the cell to its track (a form's labels, whose column is at
    /// most a share of the form).
    ///
    /// Each subtree is visited once: a row with one child asks it for both
    /// edges together.
    fn side_insets(&self, key: LKey, within: Axis) -> (f32, f32) {
        #[cfg(test)]
        EDGE_VISITS.with(|n| n.set(n.get() + 1));
        let nodes = self.nodes;
        let node = &nodes[self.through(key)];
        if widget_kind(node.kind).is_some() {
            let insets = self.alignment_insets(node);
            return (insets.left, insets.right);
        }
        let outer = &nodes[key].style;
        let sized = |s: &Style| s.width != Dim::Auto || s.max_width != Dim::Auto;
        if sized(&node.style) || sized(outer) {
            return (0.0, 0.0);
        }
        let mut shown = node
            .children
            .iter()
            .copied()
            .filter(|&c| !nodes[c].hidden && nodes[c].style.absolute.is_none());
        let (left, right) = match self.axis(node) {
            Axis::Row => {
                let Some(first) = shown.next() else {
                    return (0.0, 0.0);
                };
                let (left, right) = self.side_insets(first, Axis::Row);
                match shown.next_back() {
                    Some(last) => (left, self.side_insets(last, Axis::Row).1),
                    None => (left, right),
                }
            }
            Axis::Column if !self.aligns_edges(node) => {
                let (left, right) = shown
                    .map(|c| self.side_insets(c, Axis::Column))
                    .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
                    .unwrap_or_default();
                match node.style.align_items {
                    Some(Align::Start) => (left, 0.0),
                    Some(Align::End) => (0.0, right),
                    _ => (left, right),
                }
            }
            // Unlike a primitive's, a grid that leaves its edges to its
            // parent has a row's: its first column's left, its last one's
            // right (stacked, it aligns them itself: `aligns_edges`).
            Axis::Grid if !self.aligns_edges(node) => {
                let last = node
                    .style
                    .semantics()
                    .and_then(|s| s.grid.as_ref())
                    .map_or(0, |g| g.columns.len().saturating_sub(1));
                let cell = |c: LKey| nodes[self.through(c)].style.semantics()?.cell;
                shown
                    .filter_map(|c| Some((usize::from(cell(c)?.column), c)))
                    .map(|(column, c)| {
                        let (left, right) = self.side_insets(c, Axis::Row);
                        (
                            if column == 0 { left } else { f32::INFINITY },
                            if column == last { right } else { f32::INFINITY },
                        )
                    })
                    .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
                    .map_or((0.0, 0.0), |(l, r)| {
                        let set = |v: f32| if v.is_finite() { v } else { 0.0 };
                        (set(l), set(r))
                    })
            }
            _ => (0.0, 0.0),
        };
        let spaced = |pad: f32, margin: f32| pad != 0.0 || margin != 0.0;
        let (pad, margin) = (node.style.padding, outer.margin);
        match (
            spaced(pad.left, margin.left),
            spaced(pad.right, margin.right),
        ) {
            (false, false) => (left, right),
            _ if within == Axis::Grid => (0.0, 0.0),
            (true, false) => (0.0, right),
            (false, true) => (left, 0.0),
            (true, true) => (0.0, 0.0),
        }
    }

    fn alignment_insets(&self, node: &Node) -> Edges {
        match widget_kind(node.kind) {
            Some(kind) => {
                control_metrics(kind, node.style.control_size, self.metrics).alignment_insets
            }
            None => Edges::default(),
        }
    }

    fn layout(&self, key: LKey) -> taffy::Layout {
        *self
            .taffy
            .layout(self.nodes[key].taffy)
            .expect("taffy layout")
    }

    /// The child whose first line is a container's: in a row aligning
    /// baselines, the first taking part that has text (a leading slider
    /// is centred on that text, so the text is the row's line); otherwise
    /// the first visible child. `None` when that has no text: the
    /// container then counts as a view without text in its own parent.
    fn line_child(&self, key: LKey) -> Option<LKey> {
        let nodes = self.nodes;
        let node = &nodes[key];
        if node.kind == ElementKind::Scroll {
            return None;
        }
        let axis = self.axis(node);
        let mut visible = node.children.iter().copied().filter(|&c| !nodes[c].hidden);
        let mut taking_part = visible
            .clone()
            .filter(|&c| Self::aligns_baseline(node, axis, &nodes[self.through(c)]))
            .peekable();
        if taking_part.peek().is_some() {
            return taking_part.find(|&c| self.baseline(c).is_some());
        }
        visible.next().filter(|&c| self.baseline(c).is_some())
    }

    /// How far the node's first baseline is below the middle of its first
    /// line's glyphs (half of ascent minus descent), found the way
    /// [`Self::baseline`] finds the line; `None` without text.
    fn glyph_middle(&self, key: LKey) -> Option<f32> {
        let nodes = self.nodes;
        let node = &nodes[key];
        if node.hidden {
            return None;
        }
        if !node.children.is_empty() {
            if node.kind == ElementKind::Scroll {
                return None;
            }
            return self.glyph_middle(self.line_child(key)?);
        }
        let kind = widget_kind(node.kind)?;
        let m = control_metrics(kind, node.style.control_size, self.metrics);
        if m.text_inset.is_none() && !has_text(kind) {
            return None;
        }
        let text_style = self.taffy.get_node_context(node.taffy).map_or_else(
            || node.style.text_style(self.metrics),
            |ctx| ctx.text_style.clone(),
        );
        let font = self.measurer.font_metrics(&text_style);
        Some((font.ascent - font.descent) / 2.0)
    }

    /// The node's first baseline from the top of its frame in the current
    /// layout; `None` when it has none (no text, hidden, a scroll view).
    /// A container's is its first participating child's (else its first
    /// visible child's), or that child's bottom edge when it has none.
    fn baseline(&self, key: LKey) -> Option<f32> {
        let nodes = self.nodes;
        let node = &nodes[key];
        if node.hidden {
            return None;
        }
        if !node.children.is_empty() {
            if node.kind == ElementKind::Scroll {
                return None;
            }
            let first = self.line_child(key)?;
            return Some(self.layout(first).location.y + self.baseline(first)?);
        }
        let size = self.layout(key).size;
        self.leaf_baseline(key, size.width, size.height)
    }

    /// A leaf's first baseline from the top of a `width` × `frame_height`
    /// frame; `None` when it draws no text.
    fn leaf_baseline(&self, key: LKey, width: f32, frame_height: f32) -> Option<f32> {
        let node = &self.nodes[key];
        let kind = widget_kind(node.kind)?;
        if kind == WidgetKind::Label {
            // The widget is the box less its padding (`pads_content`).
            let style = self.taffy.style(node.taffy).ok()?;
            let [left, right, top, bottom] = [
                style.padding.left,
                style.padding.right,
                style.padding.top,
                style.padding.bottom,
            ]
            .map(|p| points(p).unwrap_or(0.0));
            let inner = self.text_baseline(
                key,
                (width - left - right).max(0.0),
                (frame_height - top - bottom).max(0.0),
            )?;
            return Some(top + inner);
        }
        self.text_baseline(key, width, frame_height)
    }

    /// [`Self::leaf_baseline`] from the top of the widget's own frame.
    fn text_baseline(&self, key: LKey, width: f32, frame_height: f32) -> Option<f32> {
        let node = &self.nodes[key];
        let kind = widget_kind(node.kind)?;
        let m = control_metrics(kind, node.style.control_size, self.metrics);
        if m.text_inset.is_none() && !has_text(kind) {
            return None;
        }
        let ctx = self.taffy.get_node_context(node.taffy);
        let text_style = ctx.map_or_else(
            || node.style.text_style(self.metrics),
            |ctx| ctx.text_style.clone(),
        );
        let font = self.measurer.font_metrics(&text_style);
        if m.text_inset.is_none() {
            // A text control whose backend reports no text inset (Win32 and
            // GTK until their Phase D): assume its first line is centred in
            // its frame, which is how push buttons, fields and one-line
            // labels draw on every platform, rather than aligning its
            // bottom edge as if it had no text.
            let line = self.measurer.measure("", &text_style, None).height;
            // A radio group's first line is its first row, which both
            // backends keep at the top of the group: a row is the text
            // line plus the per-row chrome, as the core measured it.
            let box_height = if kind == WidgetKind::RadioGroup {
                frame_height.min(line + m.chrome.height)
            } else {
                frame_height
            };
            return Some((box_height - line) / 2.0 + font.ascent);
        }
        let natural_height = match m.content_placement {
            ContentPlacement::Top => frame_height,
            _ => match ctx {
                Some(ctx) => {
                    self.measure_node(
                        node.taffy,
                        taffy::Size {
                            width: Some(width),
                            height: None,
                        },
                        taffy::Size {
                            width: AvailableSpace::Definite(width),
                            height: AvailableSpace::MaxContent,
                        },
                        ctx,
                    )
                    .height
                }
                None => m
                    .default_height_for(text_style.size, self.metrics.body_font().size)
                    .unwrap_or(frame_height),
            },
        };
        m.first_baseline_in(frame_height, natural_height, &font)
    }

    /// Give a taffy node these margins, if it does not have them already.
    fn set_margin(&mut self, node: taffy::NodeId, m: Edges) {
        #[cfg(test)]
        MARGINS_SET.with(|n| n.set(n.get() + 1));
        let style = self.taffy.style(node).expect("taffy style");
        let want = margin_rect(m);
        // Margins are always lengths here (never percentages or auto).
        let points = |l: LengthPercentageAuto| l.resolve_to_option(0.0, |_, _| 0.0);
        let same = |a: LengthPercentageAuto, b: LengthPercentageAuto| match (points(a), points(b)) {
            (Some(a), Some(b)) => (a - b).abs() < MARGIN_EPSILON,
            _ => a == b,
        };
        if same(style.margin.left, want.left)
            && same(style.margin.right, want.right)
            && same(style.margin.top, want.top)
            && same(style.margin.bottom, want.bottom)
        {
            return;
        }
        let mut style = style.clone();
        style.margin = want;
        self.taffy.set_style(node, style).expect("taffy set_style");
        self.changed = true;
    }
}

/// A length in points, if it is one.
fn points(l: LengthPercentage) -> Option<f32> {
    let raw = l.into_raw();
    (raw.tag() == taffy::CompactLength::LENGTH_TAG).then(|| raw.value())
}

/// A dimension in points, if it is one.
fn points_dim(d: Dimension) -> Option<f32> {
    d.into_option()
}

/// A style's left and right padding and border, in points.
fn horizontal_padding(style: &taffy::Style) -> f32 {
    [
        style.padding.left,
        style.padding.right,
        style.border.left,
        style.border.right,
    ]
    .into_iter()
    .filter_map(points)
    .sum()
}

/// A leaf's `known` size (its box, as taffy passes it to the measure
/// function) less its padding and border: the size its content has. The
/// available space taffy passes is already less them.
pub(crate) fn without_padding(
    known: taffy::Size<Option<f32>>,
    style: &taffy::Style,
) -> taffy::Size<Option<f32>> {
    let vertical: f32 = [
        style.padding.top,
        style.padding.bottom,
        style.border.top,
        style.border.bottom,
    ]
    .into_iter()
    .filter_map(points)
    .sum();
    taffy::Size {
        width: known
            .width
            .map(|w| (w - horizontal_padding(style)).max(0.0)),
        height: known.height.map(|h| (h - vertical).max(0.0)),
    }
}

/// Whether a native `kind` draws text, so has a first baseline even when
/// its backend reports no text inset.
fn has_text(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::RadioGroup
            | WidgetKind::Select
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::NumberInput
    )
}

/// Whether two styles differ in what the semantic pass reads but taffy's
/// style does not show: `Align::Start` and `Align::Baseline` both map to
/// taffy's flex-start, and alignment rects and grid cells live outside it.
/// The store relays out when this is true, so a switch from start to
/// baseline alignment (or back) is not skipped as "no change".
pub(crate) fn semantics_differ(old: &Style, new: &Style) -> bool {
    old.align_items != new.align_items
        || old.align_self != new.align_self
        || old.semantics != new.semantics
}

/// Margins closer than this are equal, so float noise between two layouts
/// does not count as a change and force another round.
const MARGIN_EPSILON: f32 = 1.0 / 1024.0;

#[cfg(test)]
#[path = "layout_cost_tests.rs"]
mod cost_tests;

#[cfg(test)]
mod tests {
    use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
    use crate::protocol::{
        Appearance, ControlSize, Mutation, Prop, Rect, Rgba, Size, SystemColor, TextMeasurer,
        TextStyle, WidgetKind,
    };
    use crate::view::{Button, Column, Row, Text, TextInput, View};
    use crate::{App, UiCore, Window};
    use std::collections::HashMap;

    /// `DefaultMetrics` with bigger buttons, bigger text fields and an
    /// optional different body font.
    struct BigMetrics {
        body: f32,
    }
    impl PlatformMetrics for BigMetrics {
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            let base = DefaultMetrics.control_metrics(kind, size);
            match kind {
                WidgetKind::Button => base.with_chrome(40.0, 16.0),
                WidgetKind::TextInput => base.with_default_size(Some(260.0), Some(34.0)),
                _ => base,
            }
        }
        fn body_font(&self) -> TextStyle {
            TextStyle {
                size: self.body,
                ..TextStyle::default()
            }
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
    }

    /// Run `init` and return each created widget's (kind, text, frame).
    fn layout(
        width: f32,
        view: fn() -> View,
        setup: impl FnOnce(&UiCore),
    ) -> Vec<(WidgetKind, String, Rect)> {
        let core = UiCore::new(App::new().window(Window::new("t", view).size(width, 300.0)));
        setup(&core);
        let batch = core.init();
        let mut frames = HashMap::new();
        let mut created = Vec::new();
        for m in &batch {
            match m {
                Mutation::Create {
                    id, kind, props, ..
                } => {
                    let text = props
                        .iter()
                        .find_map(|p| match p {
                            Prop::Text(t) => Some(t.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    created.push((*id, *kind, text));
                }
                Mutation::SetFrame { id, frame } => {
                    frames.insert(*id, *frame);
                }
                _ => {}
            }
        }
        created
            .into_iter()
            .map(|(id, kind, text)| (kind, text, frames[&id]))
            .collect()
    }

    fn frame_of(widgets: &[(WidgetKind, String, Rect)], kind: WidgetKind) -> Rect {
        widgets
            .iter()
            .find(|(k, _, _)| *k == kind)
            .map(|(_, _, f)| *f)
            .unwrap_or_else(|| panic!("no {kind:?}"))
    }

    fn controls() -> View {
        Row::new()
            .child(Button::new("Save"))
            .child(TextInput::new())
            .into()
    }

    #[test]
    fn larger_reported_button_insets_grow_button_frames() {
        let default = layout(600.0, controls, |_| {});
        let big = layout(600.0, controls, |core| {
            core.set_metrics(BigMetrics { body: 13.0 })
        });
        let (d, b) = (
            frame_of(&default, WidgetKind::Button),
            frame_of(&big, WidgetKind::Button),
        );
        assert_eq!(b.width - d.width, 16.0, "40pt chrome instead of 24pt");
        assert_eq!(b.height - d.height, 8.0, "16pt chrome instead of 8pt");
        let (d, b) = (
            frame_of(&default, WidgetKind::TextInput),
            frame_of(&big, WidgetKind::TextInput),
        );
        assert_eq!((d.width, d.height), (180.0, 24.0));
        assert_eq!((b.width, b.height), (260.0, 34.0));
    }

    /// `DefaultMetrics`, but buttons and text fields sized per `ControlSize`.
    struct SizedMetrics;
    impl PlatformMetrics for SizedMetrics {
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            let base = DefaultMetrics.control_metrics(kind, size);
            match (kind, size) {
                (WidgetKind::Button, ControlSize::Small) => base.with_chrome(12.0, 4.0),
                (WidgetKind::Button, ControlSize::Large) => base.with_chrome(40.0, 16.0),
                (WidgetKind::TextInput, ControlSize::Large) => {
                    base.with_default_size(Some(220.0), Some(32.0))
                }
                _ => base,
            }
        }
        fn body_font(&self) -> TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
    }

    #[test]
    fn control_size_picks_the_platform_metrics_for_that_size() {
        fn sized(size: ControlSize) -> (Rect, Rect) {
            let view = move || -> View {
                // One row each, so neither stretches the other.
                Column::new()
                    .child(Row::new().child(Button::new("Save").control_size(size)))
                    .child(Row::new().child(TextInput::new().control_size(size)))
                    .into()
            };
            let core = UiCore::new(App::new().window(Window::new("t", view).size(600.0, 300.0)));
            core.set_metrics(SizedMetrics);
            let batch = core.init();
            let frame = |kind| {
                let id = batch
                    .iter()
                    .find_map(|m| match m {
                        Mutation::Create { id, kind: k, .. } if *k == kind => Some(*id),
                        _ => None,
                    })
                    .unwrap();
                batch
                    .iter()
                    .find_map(|m| match m {
                        Mutation::SetFrame { id: i, frame } if *i == id => Some(*frame),
                        _ => None,
                    })
                    .unwrap()
            };
            (frame(WidgetKind::Button), frame(WidgetKind::TextInput))
        }
        let (regular_button, regular_field) = sized(ControlSize::Regular);
        let (small_button, _) = sized(ControlSize::Small);
        let (large_button, large_field) = sized(ControlSize::Large);
        assert_eq!(small_button.width - regular_button.width, -12.0);
        assert_eq!(small_button.height - regular_button.height, -4.0);
        assert_eq!(large_button.width - regular_button.width, 16.0);
        assert_eq!(large_button.height - regular_button.height, 8.0);
        assert_eq!((regular_field.width, regular_field.height), (180.0, 24.0));
        assert_eq!((large_field.width, large_field.height), (220.0, 32.0));
    }

    #[test]
    fn a_style_replacement_keeps_the_control_size() {
        fn frame(view: fn() -> View) -> Rect {
            let core = UiCore::new(App::new().window(Window::new("t", view).size(600.0, 300.0)));
            core.set_metrics(SizedMetrics);
            let batch = core.init();
            batch
                .iter()
                .find_map(|m| match m {
                    Mutation::SetFrame { frame, .. } if frame.width > 0.0 && frame.x == 0.0 => {
                        Some(*frame)
                    }
                    _ => None,
                })
                .unwrap()
        }
        let large = frame(|| {
            Row::new()
                .child(Button::new("Save").control_size(ControlSize::Large))
                .into()
        });
        let restyled = frame(|| {
            Row::new()
                .child(
                    Button::new("Save")
                        .control_size(ControlSize::Large)
                        .style(crate::Style::default()),
                )
                .into()
        });
        assert_eq!(restyled, large);
    }

    #[test]
    fn changing_control_size_on_a_rebuild_resizes_in_place() {
        use crate::reactive::signal;
        use crate::view::Dyn;
        let large = signal(false);
        let core = UiCore::new(App::new().window(Window::new("t", move || {
            Row::new()
                .child(Dyn::new(move || {
                    let size = if large.get() {
                        ControlSize::Large
                    } else {
                        ControlSize::Regular
                    };
                    Button::new("Save").control_size(size).into()
                }))
                .child(Button::new("go").on_click(move || large.set(true)))
                .into()
        })));
        core.set_metrics(SizedMetrics);
        let init = core.init();
        let save = init
            .iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. }
                    if props.contains(&Prop::Text("Save".into())) =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .unwrap();
        let go = init
            .iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. } if props.contains(&Prop::Text("go".into())) => {
                    Some(*id)
                }
                _ => None,
            })
            .unwrap();
        let frame = |batch: &[Mutation]| {
            batch.iter().rev().find_map(|m| match m {
                Mutation::SetFrame { id, frame } if *id == save => Some(*frame),
                _ => None,
            })
        };
        let before = frame(&init).unwrap();
        let batch = core.handle_event(crate::protocol::Event::Clicked { id: go });
        assert!(
            !batch.iter().any(|m| matches!(m, Mutation::Create { .. })),
            "patched, not recreated"
        );
        assert!(batch.contains(&Mutation::SetProp {
            id: save,
            prop: Prop::ControlSize(ControlSize::Large)
        }));
        let after = frame(&batch).expect("resized");
        assert_eq!(
            (after.width - before.width, after.height - before.height),
            (16.0, 8.0)
        );
    }

    #[test]
    fn unset_font_size_measures_at_the_platform_body_size() {
        fn label() -> View {
            Row::new().child(Text::new("abc")).into()
        }
        let default = frame_of(&layout(400.0, label, |_| {}), WidgetKind::Label);
        let big = frame_of(
            &layout(400.0, label, |core| {
                core.set_metrics(BigMetrics { body: 20.0 })
            }),
            WidgetKind::Label,
        );
        // Heuristic measurer: line height ceil(size × 1.4); char width
        // size × 0.58, plus the label's 4pt chrome.
        assert_eq!(default.height, 19.0);
        assert_eq!(big.height, 28.0);
        assert_eq!(big.width, (3.0_f32 * 20.0 * 0.58).ceil() + 4.0);
        // A text field's default height grows with the body font only
        // relative to the body: at the body size it is the default height.
        let field = frame_of(
            &layout(600.0, controls, |core| {
                core.set_metrics(BigMetrics { body: 20.0 })
            }),
            WidgetKind::TextInput,
        );
        assert_eq!(field.height, 34.0);
    }

    /// A measurer that ignores the contract's longest-word floor: any wrap
    /// width yields a 1pt-wide column of characters, as AppKit's measurer
    /// does when the core asks for min-content.
    struct NonConforming;
    impl TextMeasurer for NonConforming {
        fn measure(&self, text: &str, _: &TextStyle, max_width: Option<f32>) -> Size {
            let chars = text.chars().count() as f32;
            match max_width {
                Some(_) if !text.is_empty() => Size::new(1.0, 16.0 * chars),
                _ => Size::new(8.0 * chars, 16.0),
            }
        }
    }

    #[test]
    fn non_conforming_measurer_never_collapses_a_wrapping_label() {
        fn view() -> View {
            Row::new()
                .child(Text::new("tiny wrapping paragraph").wrap())
                .child(Button::new("side").width(380.0))
                .into()
        }
        for width in [120.0_f32, 400.0, 900.0] {
            let widgets = layout(width, view, |core| core.set_measurer(NonConforming));
            let label = frame_of(&widgets, WidgetKind::Label);
            // "paragraph" is the longest word: 9 chars × 8pt, plus the 4pt
            // label chrome.
            assert!(
                label.width >= 9.0 * 8.0 + 4.0,
                "label collapsed to {label:?} in a {width}pt window"
            );
        }
    }

    #[test]
    fn word_floor_is_cached_per_text_and_style() {
        use std::cell::Cell;
        struct Counting<'a>(&'a Cell<usize>);
        impl TextMeasurer for Counting<'_> {
            fn measure(&self, text: &str, style: &TextStyle, max: Option<f32>) -> Size {
                self.0.set(self.0.get() + 1);
                crate::protocol::HeuristicMeasurer.measure(text, style, max)
            }
        }
        let calls = Cell::new(0);
        let floor = super::WordFloor::default();
        let style = TextStyle::default();
        let first = floor.get("aa bbbb c", &style, &Counting(&calls));
        assert_eq!(calls.get(), 3, "one measure per word");
        assert_eq!(floor.get("aa bbbb c", &style, &Counting(&calls)), first);
        assert_eq!(calls.get(), 3, "cached");
        let bigger = TextStyle {
            size: 20.0,
            ..TextStyle::default()
        };
        assert!(floor.get("aa bbbb c", &bigger, &Counting(&calls)) > first);
        assert_eq!(calls.get(), 6, "a new style re-measures");
    }

    /// Wraps between any two characters, like AppKit for CJK text: 10pt per
    /// character, 16pt lines.
    struct CharWrap;
    impl TextMeasurer for CharWrap {
        fn measure(&self, text: &str, _: &TextStyle, max_width: Option<f32>) -> Size {
            let chars = text.chars().count().max(1) as f32;
            let per_line = max_width.map_or(chars, |w| (w / 10.0).floor().clamp(1.0, chars));
            Size::new(per_line * 10.0, (chars / per_line).ceil() * 16.0)
        }
    }

    #[test]
    fn a_fixed_width_wrapping_label_is_measured_at_its_width() {
        fn view() -> View {
            Column::new()
                .child(Text::new("这是一个没有空格的中文段落").wrap().width(44.0))
                .into()
        }
        let widgets = layout(400.0, view, |core| core.set_measurer(CharWrap));
        let label = frame_of(&widgets, WidgetKind::Label);
        // 13 characters at a 40pt text width (44 minus the 4pt chrome): four
        // per line, four lines. Measuring at the longest "word" (the whole
        // paragraph) would give one 16pt line.
        assert_eq!((label.width, label.height), (44.0, 64.0));
    }

    #[test]
    fn a_wrapping_label_in_a_narrow_row_wraps_at_its_allocated_width() {
        fn view() -> View {
            Row::new()
                .child(Text::new("aaaa bbbb cccc dddd").wrap())
                .child(Button::new("side").width(300.0).flex_shrink(0.0))
                .into()
        }
        // 340pt window: the button leaves 40pt, less than the label's
        // minimum (the 40pt longest word plus 4pt chrome), so the label is
        // 44pt wide, and its height is measured at that width: four
        // characters per line.
        let widgets = layout(340.0, view, |core| core.set_measurer(CharWrap));
        let label = frame_of(&widgets, WidgetKind::Label);
        assert_eq!(label.width, 44.0, "floored at the longest word");
        assert_eq!(label.height, 5.0 * 16.0, "19 chars, 4 per line");
    }

    // ---- the root view fills the window (DESIGN_SYSTEM.md §6.3) ----------

    /// The headless frame of the widget showing `text`, in a `w`×`h` window.
    fn frames_in(w: f32, h: f32, view: fn() -> View) -> crate::headless::HeadlessUi {
        crate::headless::HeadlessUi::new(App::new().window(Window::new("t", view).size(w, h)))
    }

    fn frame(ui: &crate::headless::HeadlessUi, text: &str) -> Rect {
        ui.widget(ui.find_by_text(text).expect("widget")).frame
    }

    #[test]
    fn a_column_root_fills_the_window_so_justify_acts_on_it() {
        fn view() -> View {
            Column::new()
                .justify(crate::Justify::Center)
                .child(Text::new("middle"))
                .into()
        }
        for (w, h) in [(200.0, 150.0), (320.0, 220.0), (1280.0, 900.0)] {
            let ui = frames_in(w, h, view);
            let f = frame(&ui, "middle");
            // Within the half point that snapping to pixels can move it.
            let off = (f.y + f.height / 2.0 - h / 2.0).abs();
            assert!(off <= 0.5, "centred in {w}x{h}: {f:?}");
        }
        // A Spacer pushes the last child to the window's bottom edge.
        fn footer() -> View {
            Column::new()
                .child(Text::new("top"))
                .child(crate::view::Spacer::new())
                .child(Text::new("bottom"))
                .into()
        }
        let ui = frames_in(300.0, 400.0, footer);
        let f = frame(&ui, "bottom");
        assert_eq!(f.y + f.height, 400.0);
    }

    #[test]
    fn content_taller_than_the_window_overflows_as_its_justify_says() {
        // Three 19pt labels with 60pt gaps: 177pt of content in 100pt.
        fn centred() -> View {
            Column::new()
                .gap(60.0)
                .justify(crate::Justify::Center)
                .child(Text::new("a"))
                .child(Text::new("b"))
                .child(Text::new("c"))
                .into()
        }
        let ui = frames_in(100.0, 100.0, centred);
        let (a, c) = (frame(&ui, "a"), frame(&ui, "c"));
        assert_eq!(a.y, -(c.y + c.height - 100.0), "even overflow");
        fn start() -> View {
            Column::new()
                .gap(60.0)
                .child(Text::new("a"))
                .child(Text::new("b"))
                .child(Text::new("c"))
                .into()
        }
        let ui = frames_in(100.0, 100.0, start);
        assert_eq!(frame(&ui, "a").y, 0.0, "start-aligned content stays put");
        assert_eq!(frame(&ui, "c").y, 2.0 * (19.0 + 60.0));
    }

    #[test]
    fn a_row_or_a_control_at_the_root_keeps_its_content_height() {
        // A filled row would stretch the button to the window's height.
        let ui = frames_in(300.0, 300.0, controls);
        assert_eq!(frame(&ui, "Save").height, 27.0);
        fn label() -> View {
            Text::new("alone").into()
        }
        let ui = frames_in(300.0, 300.0, label);
        assert_eq!(frame(&ui, "alone").height, 19.0);
    }

    #[test]
    fn a_root_with_its_own_height_or_grow_keeps_it() {
        fn fixed() -> View {
            Column::new()
                .height(100.0)
                .justify(crate::Justify::End)
                .child(Text::new("end"))
                .into()
        }
        let ui = frames_in(300.0, 300.0, fixed);
        let f = frame(&ui, "end");
        assert_eq!(f.y + f.height, 100.0);
    }

    /// Astra: `.grow()` on a root column skipped the zero minimum height,
    /// so overflowing content grew the column past the window instead of
    /// overflowing as its `justify` says.
    #[test]
    fn a_growing_root_column_overflows_as_its_justify_says() {
        // As `content_taller_than_the_window_overflows_as_its_justify_says`:
        // 177pt of content in 100pt, centred, overflows evenly.
        fn grown() -> View {
            Column::new()
                .grow()
                .gap(60.0)
                .justify(crate::Justify::Center)
                .child(Text::new("a"))
                .child(Text::new("b"))
                .child(Text::new("c"))
                .into()
        }
        let ui = frames_in(100.0, 100.0, grown);
        let (a, c) = (frame(&ui, "a"), frame(&ui, "c"));
        assert!(a.y < 0.0, "the content overflows the top: {a:?}");
        assert_eq!(a.y, -(c.y + c.height - 100.0), "even overflow");
    }

    #[test]
    fn the_fill_passes_through_dyn_and_theme_scope() {
        fn dynamic() -> View {
            crate::view::Dyn::new(|| {
                Column::new()
                    .justify(crate::Justify::End)
                    .child(Text::new("end"))
                    .into()
            })
            .into()
        }
        let ui = frames_in(300.0, 300.0, dynamic);
        let f = frame(&ui, "end");
        assert_eq!(f.y + f.height, 300.0, "through a Dyn");
        fn scoped() -> View {
            crate::ThemeScope::new(
                crate::Theme::aluminium(),
                Column::new()
                    .justify(crate::Justify::End)
                    .child(Text::new("end")),
            )
            .into()
        }
        let ui = frames_in(300.0, 300.0, scoped);
        let f = frame(&ui, "end");
        assert_eq!(f.y + f.height, 300.0, "through a ThemeScope");
    }

    // ---- ControlMetrics::min_size ----------------------------------------

    /// `DefaultMetrics` with a 150pt minimum on sliders, a switch whose
    /// footprint is its minimum, and a divider minimum on both axes.
    struct MinMetrics;
    impl PlatformMetrics for MinMetrics {
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            let base = DefaultMetrics.control_metrics(kind, size);
            match kind {
                WidgetKind::Slider => base.with_min_size(150.0, 24.0),
                WidgetKind::Switch => base.with_min_size(54.0, 24.0),
                WidgetKind::Divider => base.with_min_size(2.0, 2.0),
                _ => base,
            }
        }
        fn body_font(&self) -> TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
    }

    /// Run `view` at `width`×300 under `metrics` and return the frames of
    /// the widgets of `kind`, in creation order.
    fn frames_of_kind(
        width: f32,
        view: fn() -> View,
        metrics: impl PlatformMetrics + 'static,
        kind: WidgetKind,
    ) -> Vec<Rect> {
        layout(width, view, move |core| core.set_metrics(metrics))
            .into_iter()
            .filter(|(k, _, _)| *k == kind)
            .map(|(_, _, f)| f)
            .collect()
    }

    #[test]
    fn flex_shrink_never_takes_a_control_below_its_min_size() {
        fn crowded() -> View {
            Row::new()
                .child(crate::view::Slider::new(0.0, 1.0))
                .child(crate::view::Divider::new())
                .child(crate::view::Slider::new(0.0, 1.0))
                .child(crate::view::Switch::new())
                .into()
        }
        // 3 × 180 + 1 = 541pt of default widths in 200pt: without a floor,
        // flex shrink squeezes every one of them.
        let sliders = frames_of_kind(200.0, crowded, MinMetrics, WidgetKind::Slider);
        assert_eq!(sliders.len(), 2);
        for f in sliders {
            assert_eq!(f.width, 150.0, "slider held at its minimum");
        }
        let switch = frames_of_kind(200.0, crowded, MinMetrics, WidgetKind::Switch);
        assert_eq!(switch[0].width, 54.0, "the switch does not shrink");
        let divider = frames_of_kind(200.0, crowded, MinMetrics, WidgetKind::Divider);
        assert_eq!(divider[0].width, 2.0, "the divider never collapses to 0");
        // DefaultMetrics: the divider keeps its 1pt.
        let divider = frames_of_kind(200.0, crowded, DefaultMetrics, WidgetKind::Divider);
        assert_eq!(divider[0].width, 1.0);
        let sliders = frames_of_kind(200.0, crowded, DefaultMetrics, WidgetKind::Slider);
        assert!(sliders.iter().all(|f| f.width >= 24.0), "{sliders:?}");
    }

    #[test]
    fn an_explicit_minimum_beats_the_platform_minimum() {
        fn explicit() -> View {
            Row::new()
                .child(crate::view::Slider::new(0.0, 1.0).min_width(40.0))
                .child(crate::view::Slider::new(0.0, 1.0).min_width(40.0))
                .into()
        }
        let sliders = frames_of_kind(100.0, explicit, MinMetrics, WidgetKind::Slider);
        assert!(sliders.iter().all(|f| f.width == 50.0), "{sliders:?}");
    }

    #[test]
    fn the_floor_never_exceeds_the_default_size_a_backend_reports() {
        // A backend that starts from DefaultMetrics (24pt slider minimum)
        // and reports AppKit's 16pt natural slider height.
        struct Short;
        impl PlatformMetrics for Short {
            fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
                let base = DefaultMetrics.control_metrics(kind, size);
                match kind {
                    WidgetKind::Slider => base.with_default_size(Some(180.0), Some(16.0)),
                    _ => base,
                }
            }
            fn body_font(&self) -> TextStyle {
                DefaultMetrics.body_font()
            }
            fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
                DefaultMetrics.system_color(color, appearance)
            }
        }
        fn slider() -> View {
            Column::new()
                .child(crate::view::Slider::new(0.0, 1.0))
                .into()
        }
        let sliders = frames_of_kind(300.0, slider, Short, WidgetKind::Slider);
        assert_eq!(sliders[0].height, 16.0);
    }

    /// Astra: GTK's measured metrics have no divider minimum, and a crowded
    /// row shrank its divider to 0 × 233. The thickness is enforced by the
    /// core whatever the backend reports.
    #[test]
    fn a_divider_keeps_its_thickness_when_the_metrics_give_no_minimum() {
        struct Bare;
        impl PlatformMetrics for Bare {
            fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
                match kind {
                    WidgetKind::Divider => ControlMetrics::default(),
                    _ => DefaultMetrics.control_metrics(kind, size),
                }
            }
            fn body_font(&self) -> TextStyle {
                DefaultMetrics.body_font()
            }
            fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
                DefaultMetrics.system_color(color, appearance)
            }
        }
        fn crowded_row() -> View {
            Row::new()
                .child(crate::view::Slider::new(0.0, 1.0))
                .child(crate::view::Divider::new())
                .child(crate::view::Slider::new(0.0, 1.0))
                .into()
        }
        let divider = frames_of_kind(100.0, crowded_row, Bare, WidgetKind::Divider);
        assert_eq!(
            divider[0].width,
            crate::layout::DIVIDER_THICKNESS,
            "{divider:?}"
        );
        fn crowded_column() -> View {
            Column::new()
                .child(Text::new("a").height(200.0))
                .child(crate::view::Divider::new())
                .child(Text::new("b").height(200.0))
                .into()
        }
        let divider = frames_of_kind(100.0, crowded_column, Bare, WidgetKind::Divider);
        assert_eq!(
            divider[0].height,
            crate::layout::DIVIDER_THICKNESS,
            "{divider:?}"
        );
    }

    /// Astra: the min-size floor overrode explicit dimensions. An explicit
    /// size is the preferred size: under overflow the floor on that axis is
    /// the smaller of it and the effective minimum.
    #[test]
    fn an_explicit_size_beats_the_platform_minimum() {
        fn tiny() -> View {
            Column::new()
                .child(crate::view::Slider::new(0.0, 1.0).width(10.0).height(6.0))
                .into()
        }
        let sliders = frames_of_kind(300.0, tiny, DefaultMetrics, WidgetKind::Slider);
        assert_eq!((sliders[0].width, sliders[0].height), (10.0, 6.0));
        // One axis explicit: the other keeps its floor.
        fn narrow() -> View {
            Row::new()
                .child(crate::view::Slider::new(0.0, 1.0).width(10.0))
                .child(crate::view::Slider::new(0.0, 1.0))
                .child(crate::view::Slider::new(0.0, 1.0))
                .into()
        }
        let sliders = frames_of_kind(100.0, narrow, MinMetrics, WidgetKind::Slider);
        // Under overflow, the explicit 10pt keeps its 10pt (below the
        // 150pt minimum, so the floor is the 10pt itself), never 0.
        assert_eq!(sliders[0].width, 10.0, "{sliders:?}");
        assert_eq!(sliders[1].width, 150.0, "automatic widths keep the floor");
        // An explicit 200pt slider in an overflowing row shrinks to the
        // platform minimum (DefaultMetrics: 24pt), not to 0.
        fn wide() -> View {
            Row::new()
                .child(crate::view::Slider::new(0.0, 1.0).width(200.0))
                .child(crate::view::Slider::new(0.0, 1.0).width(200.0))
                .into()
        }
        let sliders = frames_of_kind(40.0, wide, DefaultMetrics, WidgetKind::Slider);
        assert!(sliders.iter().all(|f| f.width == 24.0), "{sliders:?}");
        // An explicit minimum wins outright, 0 included: an opt-out.
        fn opted_out() -> View {
            Row::new()
                .child(
                    crate::view::Slider::new(0.0, 1.0)
                        .width(200.0)
                        .min_width(0.0),
                )
                .child(
                    crate::view::Slider::new(0.0, 1.0)
                        .width(200.0)
                        .min_width(0.0),
                )
                .into()
        }
        let sliders = frames_of_kind(40.0, opted_out, DefaultMetrics, WidgetKind::Slider);
        assert!(sliders.iter().all(|f| f.width < 24.0), "{sliders:?}");
    }

    #[test]
    fn the_effective_minimum_is_capped_at_the_default_size() {
        let m = DefaultMetrics
            .control_metrics(WidgetKind::Slider, ControlSize::Regular)
            .with_default_size(Some(180.0), Some(16.0))
            .with_min_size(200.0, 24.0);
        let body = DefaultMetrics.body_font().size;
        assert_eq!(
            m.effective_min_size(body, body),
            Some(Size::new(180.0, 16.0))
        );
        let none = ControlMetrics::default();
        assert_eq!(none.effective_min_size(body, body), None);
    }
}

//! Taffy integration: converts [`Style`] to taffy styles and provides the
//! text-measurement bridge for leaf widgets.
//!
//! Layout runs centrally in the core so every platform produces identical
//! geometry; backends only ever receive final frames.

use crate::protocol::{Size, TextMeasurer, TextStyle, WidgetKind};
use crate::style::{Align, Dim, Edges, Justify, Style, DEFAULT_FONT_SIZE};
use crate::view::ElementKind;
use taffy::prelude::*;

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
}

/// Per-kind chrome the native control adds around its text (borders, bezels,
/// checkbox glyph). Logical points, uniform across platforms by contract —
/// backends render whatever chrome they have inside the frame the core gives
/// them; these insets just make the default frames comfortable everywhere.
pub(crate) fn chrome_insets(kind: WidgetKind) -> Size {
    match kind {
        // Native label cells pad the text horizontally (AppKit's
        // NSTextFieldCell insets 2pt per side); without this, labels clip
        // their last glyph.
        WidgetKind::Label => Size::new(4.0, 0.0),
        // AppKit's push-button fitting size is text + 24pt wide, text + 8pt
        // tall (24pt bezel at the 13pt default font); the bezel does not
        // stretch, so wider insets only add dead space around it.
        WidgetKind::Button => Size::new(24.0, 8.0),
        // A RadioGroup row carries the same glyph + spacing chrome as a
        // Checkbox; its height inset applies per row. The native glyph rides
        // within the text's line box, so the vertical inset is zero — a row
        // is exactly one line tall (AppKit fitting: text + 22pt × 16pt).
        WidgetKind::Checkbox | WidgetKind::RadioGroup => Size::new(22.0, 0.0),
        WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::NumberInput => {
            Size::new(12.0, 10.0)
        }
        // Bezel, chevron control, and cell margins around the widest item
        // title (measured on AppKit; the other platforms' chrome fits within
        // the same allowance).
        WidgetKind::Select => Size::new(32.0, 8.0),
        WidgetKind::Slider
        | WidgetKind::Scroll
        | WidgetKind::TextArea
        | WidgetKind::Image
        | WidgetKind::ProgressBar
        | WidgetKind::Switch
        | WidgetKind::Divider => Size::new(0.0, 0.0),
        WidgetKind::Surface => Size::new(0.0, 0.0),
    }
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
pub(crate) fn divider_axis(taffy_style: &mut taffy::Style, s: &Style, parent_is_row: bool) {
    if parent_is_row {
        if s.width == Dim::Auto {
            taffy_style.size.width = length(DIVIDER_THICKNESS);
        }
    } else if s.height == Dim::Auto {
        taffy_style.size.height = length(DIVIDER_THICKNESS);
    }
    if s.align_self.is_none() {
        taffy_style.align_self = Some(AlignItems::STRETCH);
    }
}

/// Default minimum sizes for interactive controls when the style doesn't
/// constrain them.
///
/// Text-field heights track the font: at the default 13pt they equal the
/// natural AppKit control height (24pt bezel), and each point of font size
/// above that adds 1.2pt, rounded. That factor is an *approximation* of how
/// the platform bezel grows around taller text — exact heights would need a
/// text measurer, which `to_taffy` doesn't have. Shrinking below the default
/// font never shrinks the control.
fn default_size(kind: ElementKind, text: &TextStyle) -> (Dimension, Dimension) {
    let field_h = || length(24.0 + ((text.size - DEFAULT_FONT_SIZE).max(0.0) * 1.2).round());
    match kind {
        ElementKind::TextInput | ElementKind::SecureInput => (length(180.0_f32), field_h()),
        ElementKind::Slider => (length(180.0_f32), length(24.0_f32)),
        ElementKind::TextArea => (length(240.0_f32), length(96.0_f32)),
        ElementKind::Image => (length(100.0_f32), length(100.0_f32)),
        ElementKind::ProgressBar => (length(180.0_f32), length(12.0_f32)),
        // `Select` has no fixed default: it is text-measured (widest item
        // title plus chrome — see `measure`), so a long option list never
        // truncates to an arbitrary width.
        // A switch has a fixed native footprint (NSSwitch's natural 54×24)
        // and no text to measure; backends may center the native control
        // inside this frame.
        ElementKind::Switch => (length(54.0_f32), length(24.0_f32)),
        // TextInput's footprint plus 20pt for the arrow controls.
        ElementKind::NumberInput => (length(200.0_f32), field_h()),
        _ => (auto(), auto()),
    }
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
pub(crate) fn to_taffy(kind: ElementKind, s: &Style) -> taffy::Style {
    let (default_w, default_h) = default_size(kind, &s.text_style());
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
            ElementKind::Row => FlexDirection::Row,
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

    // Containers default to stretching children on the cross axis, matching
    // what stack layouts do on every native platform.
    if matches!(
        kind,
        ElementKind::Column | ElementKind::Row | ElementKind::Surface
    ) && style.align_items.is_none()
    {
        style.align_items = Some(AlignItems::STRETCH);
    }

    style
}

/// The taffy measure function for leaf nodes with a [`MeasureCtx`].
pub(crate) fn measure(
    known: taffy::Size<Option<f32>>,
    available: taffy::Size<AvailableSpace>,
    ctx: Option<&MeasureCtx>,
    measurer: &dyn TextMeasurer,
) -> taffy::Size<f32> {
    let Some(ctx) = ctx else {
        return taffy::Size {
            width: known.width.unwrap_or(0.0),
            height: known.height.unwrap_or(0.0),
        };
    };
    let insets = chrome_insets(ctx.kind);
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
    let max_width = if ctx.wrap {
        known
            .width
            .or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                // Min-content of wrapped text is its narrowest wrap (widest
                // word), NOT the full single-line width — otherwise a
                // wrapping label inside a Row can never actually wrap.
                AvailableSpace::MinContent => Some(insets.width + 1.0),
                AvailableSpace::MaxContent => None,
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

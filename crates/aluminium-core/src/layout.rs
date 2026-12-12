//! Taffy integration: converts [`Style`] to taffy styles and provides the
//! text-measurement bridge for leaf widgets.
//!
//! Layout runs centrally in the core so every platform produces identical
//! geometry; backends only ever receive final frames. Control chrome and
//! default sizes come from the backend's
//! [`PlatformMetrics`].

use crate::metrics::{ControlMetrics, PlatformMetrics};
use crate::protocol::{ControlSize, Size, TextMeasurer, TextStyle, WidgetKind};
use crate::style::{Align, Dim, Edges, Justify, Style};
use crate::view::ElementKind;
use std::cell::RefCell;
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
    /// Cached longest-word width, the floor for wrapped measurement.
    pub word_floor: WordFloor,
    /// The control's size class; picks its [`ControlMetrics`].
    pub control_size: ControlSize,
    /// `Shape` only: its path's view box, the shape's natural size.
    pub view_box: Option<crate::protocol::Size>,
}

/// The native widget an element kind becomes, if any (`Column`, `Row` and
/// `Spacer` are virtual).
fn widget_kind(kind: ElementKind) -> Option<WidgetKind> {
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

/// Default frame size for controls whose style leaves an axis `Auto`, from
/// the platform's [`ControlMetrics`]. Text fields grow with their font (see
/// [`ControlMetrics::height_per_font_point`]); kinds without a default size
/// stay `auto` and are measured or flexed.
fn default_size(
    kind: ElementKind,
    style: &Style,
    metrics: &dyn PlatformMetrics,
) -> (Dimension, Dimension) {
    let Some(kind) = widget_kind(kind) else {
        return (auto(), auto());
    };
    let m = control_metrics(kind, style.control_size, metrics);
    let font_size = style.text_style(metrics).size;
    let body_size = metrics.body_font().size;
    (
        m.default_width.map_or_else(auto, length),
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
}

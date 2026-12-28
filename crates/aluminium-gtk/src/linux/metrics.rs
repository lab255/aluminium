//! `PlatformMetrics` for GTK, measured from prototype widgets.
//!
//! The core's default metrics are AppKit's sizes, below GTK's minimums: a
//! 24pt text field or a 25pt button is clipped by the canvas, and GTK warns
//! about measuring it below its minimum. At startup the backend builds one
//! prototype of each control the way [`native`](super::native) builds it
//! (same CSS classes, same font), at each `ControlSize`, inside an unmapped
//! window so the theme applies, and asks GTK for its minimum and natural
//! sizes. From those:
//!
//! * **Text-measured controls** (button, checkbox, select) get a chrome
//!   inset equal to the prototype's natural width minus its text width, and
//!   a fixed default height: the prototype's minimum height at the body
//!   font, growing with the font size at least as fast as GTK's minimum
//!   does. A smaller font never shrinks it, because GTK's minimum height is
//!   a theme constant there.
//! * **Radio rows** get a per-row height chrome: the most GTK's minimum row
//!   height exceeds the text line height, over a range of font sizes, so
//!   no font size measures a row below its minimum.
//! * **Fixed-size controls** (text fields, number input, slider, switch,
//!   progress bar, text area) get a default frame no smaller than GTK's
//!   minimum (the switch its natural size, which it is drawn at).
//! * **Every control** reports how far inside its frame the theme draws it
//!   (`alignment_insets`, read by [`edges`](super::edges)), so a checkbox's
//!   box and a slider's trough line up with the text above them.
//!
//! The body font stays the core's default size, which every text-bearing
//! widget renders with unless the app sets a size.
//!
//! System colours come from the theme's named colours (see
//! [`palette`](super::palette)).
//!
//! A colour well and a calendar are measured as the first is laid out: few
//! apps have one.
//!
//! The numbers depend on the theme: the backend measures once per run. A
//! theme change while running keeps the startup metrics (the core has no way
//! to take new metrics after `init` yet).

use super::canvas::Canvas;
use super::css::AppCss;
use super::edges;
use super::font::FontState;
use super::measure::GtkMeasurer;
use super::palette::Palette;
use super::props::{LARGE_CLASS, SMALL_CLASS};
use aluminium_core::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
use aluminium_core::protocol::{
    Appearance, ControlSize, DateParts, DateStyle, Rect, Rgba, Size, SystemColor, TableLook,
    TableStyle, TextMeasurer, TextStyle, WidgetKind,
};
use aluminium_core::style::DEFAULT_FONT_SIZE;
use aluminium_core::theme::{LayoutMetrics, Platform};
use aluminium_core::Edges;
use gtk4::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

/// The sizes every control is measured at.
const SIZES: [ControlSize; 3] = [ControlSize::Small, ControlSize::Regular, ControlSize::Large];

/// Font sizes sampled for the radio-row chrome and the height growth.
const SAMPLE_FONTS: [f32; 6] = [
    8.0,
    10.0,
    11.0,
    12.0,
    DEFAULT_FONT_SIZE,
    DEFAULT_FONT_SIZE + 12.0,
];

/// The core's default frames for fixed-size controls: a GTK control is
/// never given less than these, so apps keep the widths they were designed
/// with where GTK's minimum is smaller.
const MIN_TEXT_FIELD_WIDTH: f32 = 180.0;
const MIN_NUMBER_WIDTH: f32 = 200.0;
const MIN_SLIDER_WIDTH: f32 = 180.0;
const MIN_PROGRESS_WIDTH: f32 = 180.0;
const MIN_TEXT_AREA: (f32, f32) = (240.0, 96.0);
const IMAGE_SIZE: f32 = 100.0;

/// The metrics the backend gives the core. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Metrics(Rc<Table>);

enum Table {
    /// The core's own defaults (the test driver's heuristic mode, which
    /// keeps the headless reference's frames and colours).
    CoreDefault,
    Measured {
        controls: Vec<(WidgetKind, ControlSize, ControlMetrics)>,
        layout: LayoutMetrics,
        // Boxed: the palette is most of the variant (clippy's
        // large_enum_variant against `CoreDefault`).
        palette: Box<Palette>,
        /// A calendar's size, and the language it was measured in.
        calendar: RefCell<Option<(String, Size)>>,
        /// A colour well's, at each of [`SIZES`].
        well: OnceCell<Box<[ControlMetrics; SIZES.len()]>>,
        /// The width a scroll bar beside the rows takes, until the setting or
        /// the theme changes.
        scroll_bar: Cell<Option<f32>>,
    },
}

impl Metrics {
    /// The core's [`DefaultMetrics`], unchanged.
    pub(crate) fn core_default() -> Self {
        Metrics(Rc::new(Table::CoreDefault))
    }

    /// Measure every control from GTK prototypes. GTK must be initialized
    /// and `css` registered.
    pub(crate) fn measured(measurer: &GtkMeasurer, css: &AppCss, palette: Palette) -> Self {
        let lab = Lab::new(measurer, css);
        let mut table = Vec::new();
        for size in SIZES {
            for kind in KINDS {
                table.push((kind, size, lab.control(kind, size)));
            }
        }
        lab.close();
        Metrics(Rc::new(Table::Measured {
            controls: table,
            layout: super::layout::measured(),
            palette: Box::new(palette),
            calendar: RefCell::default(),
            well: OnceCell::new(),
            scroll_bar: Cell::new(None),
        }))
    }

    /// The scroll bar setting or the theme changed: measure a table's inset
    /// again when it is asked for.
    pub(crate) fn forget_scroll_bar(&self) {
        if let Table::Measured { scroll_bar, .. } = &*self.0 {
            scroll_bar.set(None);
        }
    }

    /// Whether these are GTK's own sizes, so the core lays controls out by
    /// the insets measured here.
    pub(crate) fn are_measured(&self) -> bool {
        !matches!(*self.0, Table::CoreDefault)
    }

    /// Every measured entry, for tests and diagnostics.
    pub(crate) fn table(&self) -> Vec<(WidgetKind, ControlSize, ControlMetrics)> {
        match &*self.0 {
            Table::CoreDefault => SIZES
                .iter()
                .flat_map(|size| {
                    KINDS.iter().map(move |kind| {
                        (*kind, *size, DefaultMetrics.control_metrics(*kind, *size))
                    })
                })
                .collect(),
            Table::Measured { controls, well, .. } => {
                let wells = SIZES.into_iter().zip(**well.get_or_init(color_well));
                let wells = wells.map(|(size, m)| (WidgetKind::ColorWell, size, m));
                controls.iter().copied().chain(wells).collect()
            }
        }
    }

    /// Whether a colour well was measured, for the test driver.
    pub(crate) fn has_measured_a_well(&self) -> bool {
        matches!(&*self.0, Table::Measured { well, .. } if well.get().is_some())
    }
}

/// Measured as the backend starts.
const KINDS: [WidgetKind; 16] = [
    WidgetKind::Label,
    WidgetKind::Button,
    WidgetKind::TextInput,
    WidgetKind::Checkbox,
    WidgetKind::Slider,
    WidgetKind::Scroll,
    WidgetKind::TextArea,
    WidgetKind::Image,
    WidgetKind::ProgressBar,
    WidgetKind::Select,
    WidgetKind::Switch,
    WidgetKind::RadioGroup,
    WidgetKind::NumberInput,
    WidgetKind::Divider,
    WidgetKind::Surface,
    WidgetKind::SecureInput,
];

impl PlatformMetrics for Metrics {
    // The test driver's heuristic mode is the core's defaults throughout,
    // platform included: the headless reference reports macOS, and
    // `Theme::system()` picks its preset (and spacing) from these two.
    fn platform(&self) -> Platform {
        if matches!(&*self.0, Table::CoreDefault) {
            DefaultMetrics.platform()
        } else {
            Platform::Linux
        }
    }

    /// A look's border is a CSS border round the rows, and with overlay
    /// scrolling off (the `gtk-overlay-scrolling` setting) a scroll bar
    /// stands beside them. Its room is kept also while the rows fit, so the
    /// columns do not move as rows come and go.
    fn table_inset(&self, _: TableStyle, look: Option<&TableLook>) -> f32 {
        let border = look.map_or(0.0, |l| 2.0 * l.border_width.max(0.0));
        let Table::Measured { scroll_bar, .. } = &*self.0 else {
            return border;
        };
        if let Some(width) = scroll_bar.get() {
            return border + width;
        }
        let overlay = gtk4::Settings::default().is_none_or(|s| s.is_gtk_overlay_scrolling());
        if overlay {
            scroll_bar.set(Some(0.0));
            return border;
        }
        // A scrolled window's own: GTK's theme draws a line beside it that
        // a scroll bar alone does not have.
        let scrolled = gtk4::ScrolledWindow::new();
        scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Always);
        let bar = scrolled.vscrollbar();
        let width = bar.measure(gtk4::Orientation::Horizontal, -1).1 as f32;
        scroll_bar.set(Some(width));
        border + width
    }

    fn calendar_locale(&self) -> aluminium_core::metrics::CalendarLocale {
        match &*self.0 {
            Table::CoreDefault => DefaultMetrics.calendar_locale(),
            Table::Measured { .. } => super::locale::current(),
        }
    }

    // The core asks for a calendar's: GTK has no date field.
    fn date_picker_size(&self, parts: DateParts, style: DateStyle, size: ControlSize) -> Size {
        let Table::Measured { calendar, .. } = &*self.0 else {
            return DefaultMetrics.date_picker_size(parts, style, size);
        };
        let language = super::locale::current().language;
        let mut calendar = calendar.borrow_mut();
        if calendar.as_ref().is_none_or(|(of, _)| *of != language) {
            let (width, height) = super::pickers::calendar_size();
            *calendar = Some((language, Size::new(width, height)));
        }
        calendar.as_ref().map(|(_, size)| *size).unwrap_or_default()
    }

    fn local_now(&self) -> aluminium_core::protocol::DateTime {
        match &*self.0 {
            Table::CoreDefault => None,
            Table::Measured { .. } => super::locale::now(),
        }
        .unwrap_or_else(|| DefaultMetrics.local_now())
    }

    fn layout_metrics(&self) -> LayoutMetrics {
        match &*self.0 {
            Table::CoreDefault => DefaultMetrics.layout_metrics(),
            Table::Measured { layout, .. } => *layout,
        }
    }

    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        match &*self.0 {
            Table::CoreDefault => DefaultMetrics.control_metrics(kind, size),
            Table::Measured { well, .. } if kind == WidgetKind::ColorWell => {
                // An unknown size class gets the regular metrics.
                let at = SIZES.iter().position(|of| *of == size).unwrap_or(1);
                well.get_or_init(color_well)[at]
            }
            Table::Measured { controls, .. } => controls
                .iter()
                .find(|(k, s, _)| *k == kind && *s == size)
                .or_else(|| {
                    // An unknown size class gets the regular metrics.
                    controls
                        .iter()
                        .find(|(k, s, _)| *k == kind && *s == ControlSize::Regular)
                })
                .map(|(_, _, m)| *m)
                .unwrap_or_else(|| DefaultMetrics.control_metrics(kind, size)),
        }
    }

    fn body_font(&self) -> TextStyle {
        TextStyle::new(DEFAULT_FONT_SIZE)
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        match &*self.0 {
            Table::CoreDefault => DefaultMetrics.system_color(color, appearance),
            Table::Measured { palette, .. } => palette.get(color, appearance),
        }
    }
}

/// Minimum and natural size of a widget, in logical pixels.
#[derive(Clone, Copy, Debug)]
struct Measured {
    min_w: f32,
    nat_w: f32,
    min_h: f32,
    nat_h: f32,
    /// How far the visible edges are inside the frame.
    insets: Edges,
}

/// An unmapped window holding prototypes, so the theme's CSS applies to
/// them exactly as to real widgets.
struct Lab<'a> {
    window: gtk4::Window,
    canvas: Canvas,
    measurer: &'a GtkMeasurer,
    css: &'a AppCss,
}

impl<'a> Lab<'a> {
    fn new(measurer: &'a GtkMeasurer, css: &'a AppCss) -> Self {
        let window = gtk4::Window::new();
        let canvas = Canvas::new();
        window.set_child(Some(&canvas));
        Lab {
            window,
            canvas,
            measurer,
            css,
        }
    }

    fn close(self) {
        self.window.destroy();
    }

    fn line(&self, size: f32) -> f32 {
        self.measurer.measure("", &style(size), None).height
    }

    fn text_width(&self, text: &str, size: f32) -> f32 {
        self.measurer.measure(text, &style(size), None).width
    }

    /// Place `widget` (with the size class) and measure it.
    fn measure(&self, widget: &gtk4::Widget, size: ControlSize) -> Measured {
        self.measure_in(widget, size, widget)
    }

    /// Place `root` (with the size class) and measure `target`, `root`
    /// itself or a control inside it.
    fn measure_in(
        &self,
        root: &gtk4::Widget,
        size: ControlSize,
        target: &gtk4::Widget,
    ) -> Measured {
        self.css.flush();
        measure_on(&self.canvas, root, size, target)
    }

    /// A fixed default height for a single-line text control built by
    /// `build(font_size)`: its minimum height at the body font, growing per
    /// font point at least as fast as GTK's minimum (and the text line) do.
    fn height_rule(&self, size: ControlSize, build: impl Fn(f32) -> gtk4::Widget) -> (f32, f32) {
        let body = self.measure(&build(DEFAULT_FONT_SIZE), size).min_h;
        let big_font = DEFAULT_FONT_SIZE + 12.0;
        let big = self.measure(&build(big_font), size).min_h;
        let chord = (big - body) / 12.0;
        let line = (self.line(big_font) - self.line(DEFAULT_FONT_SIZE)) / 12.0;
        // The core rounds the growth to whole pixels; the margin keeps
        // rounding from landing below GTK's minimum.
        (body, chord.max(line).max(0.0) + 0.05)
    }

    fn control(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let body_line = self.line(DEFAULT_FONT_SIZE);
        match kind {
            WidgetKind::Label => {
                let padding = f32::from(super::css::LABEL_PADDING_X);
                ControlMetrics::chrome(2.0 * padding, 0.0).with_alignment_insets(Edges {
                    left: padding,
                    right: padding,
                    ..Default::default()
                })
            }
            WidgetKind::Button | WidgetKind::Checkbox | WidgetKind::Select => {
                let sample = "Mg";
                let build = |font: f32| -> gtk4::Widget {
                    match kind {
                        WidgetKind::Button => button(sample, font).upcast(),
                        WidgetKind::Checkbox => check(sample, font, false).upcast(),
                        _ => drop_down(self.css, sample, font).upcast(),
                    }
                };
                let m = self.measure(&build(DEFAULT_FONT_SIZE), size);
                let (height, per_point) = self.height_rule(size, build);
                ControlMetrics::chrome(
                    (m.nat_w - self.text_width(sample, DEFAULT_FONT_SIZE)).max(0.0),
                    (height - body_line).max(0.0),
                )
                .with_default_size(None, Some(height))
                .with_height_per_font_point(per_point)
                .with_alignment_insets(m.insets)
            }
            WidgetKind::RadioGroup => {
                let sample = "Mg";
                // A row as mounted: the size class on the group around it,
                // which the rules for the radio's size expect (on the row
                // itself they would not apply).
                let row = |font: f32| {
                    let row = check(sample, font, true);
                    self.measure_in(&wrap(&row), size, row.upcast_ref())
                };
                let m = row(DEFAULT_FONT_SIZE);
                let chrome_h = SAMPLE_FONTS
                    .iter()
                    .map(|&font| {
                        let row = row(font);
                        row.min_h - self.line(font)
                    })
                    .fold(0.0f32, f32::max);
                ControlMetrics::chrome(
                    (m.nat_w - self.text_width(sample, DEFAULT_FONT_SIZE)).max(0.0),
                    chrome_h,
                )
                .with_alignment_insets(m.insets)
            }
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::NumberInput => {
                let build = |font: f32| -> gtk4::Widget {
                    match kind {
                        WidgetKind::TextInput => text_field(font, false),
                        WidgetKind::SecureInput => text_field(font, true),
                        _ => spin(font),
                    }
                };
                let m = self.measure(&build(DEFAULT_FONT_SIZE), size);
                let (height, per_point) = self.height_rule(size, build);
                let floor = if kind == WidgetKind::NumberInput {
                    MIN_NUMBER_WIDTH
                } else {
                    MIN_TEXT_FIELD_WIDTH
                };
                let metrics = ControlMetrics::fixed(m.min_w.max(floor), height)
                    .with_chrome(m.min_w, (height - body_line).max(0.0))
                    .with_height_per_font_point(per_point)
                    .with_alignment_insets(m.insets);
                match kind {
                    // Narrower, it would lose one of its buttons.
                    WidgetKind::NumberInput => metrics.with_min_size(m.min_w, height),
                    _ => metrics,
                }
            }
            WidgetKind::Slider => {
                let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 1.0, 0.01);
                scale.set_draw_value(false);
                // The size class sits on the wrapper; descendant rules
                // reach the scale.
                let inner = self.measure_in(&wrap(&scale), size, scale.upcast_ref());
                ControlMetrics::fixed(inner.min_w.max(MIN_SLIDER_WIDTH), inner.nat_h)
                    .with_alignment_insets(inner.insets)
            }
            WidgetKind::Switch => {
                let switch = gtk4::Switch::new();
                let inner = self.measure_in(&wrap(&switch), size, switch.upcast_ref());
                ControlMetrics::fixed(inner.nat_w, inner.nat_h).with_alignment_insets(inner.insets)
            }
            WidgetKind::ProgressBar => {
                let m = self.measure(gtk4::ProgressBar::new().upcast_ref(), size);
                ControlMetrics::fixed(m.min_w.max(MIN_PROGRESS_WIDTH), m.nat_h.max(m.min_h))
                    .with_alignment_insets(m.insets)
            }
            WidgetKind::TextArea => {
                let view = gtk4::TextView::new();
                let scrolled = gtk4::ScrolledWindow::new();
                scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
                scrolled.set_has_frame(true);
                scrolled.set_child(Some(&view));
                let m = self.measure(scrolled.upcast_ref(), size);
                ControlMetrics::fixed(m.min_w.max(MIN_TEXT_AREA.0), m.min_h.max(MIN_TEXT_AREA.1))
                    .with_alignment_insets(m.insets)
            }
            WidgetKind::Image => ControlMetrics::fixed(IMAGE_SIZE, IMAGE_SIZE),
            _ => ControlMetrics::default(),
        }
    }
}

/// Place `root` (with the size class) on `canvas`, in a window, and measure
/// `target`, `root` itself or a control inside it.
fn measure_on(
    canvas: &Canvas,
    root: &gtk4::Widget,
    size: ControlSize,
    target: &gtk4::Widget,
) -> Measured {
    match size {
        ControlSize::Small => root.add_css_class(SMALL_CLASS),
        ControlSize::Large => root.add_css_class(LARGE_CLASS),
        _ => {}
    }
    canvas.put(root, Rect::default());
    let (min_w, nat_w, _, _) = target.measure(gtk4::Orientation::Horizontal, -1);
    let (min_h, nat_h, _, _) = target.measure(gtk4::Orientation::Vertical, -1);
    target.allocate(nat_w, nat_h, -1, None);
    let insets = match (
        target.downcast_ref::<gtk4::CheckButton>(),
        target.downcast_ref::<gtk4::Scale>(),
    ) {
        (Some(check), _) => edges::check(check),
        (_, Some(scale)) => edges::scale(scale),
        _ => edges::border_box(target),
    };
    canvas.remove(root);
    Measured {
        insets: insets.unwrap_or_default(),
        min_w: min_w as f32,
        nat_w: nat_w as f32,
        min_h: min_h as f32,
        nat_h: nat_h as f32,
    }
}

/// A colour well's metrics at each of [`SIZES`].
fn color_well() -> Box<[ControlMetrics; SIZES.len()]> {
    let window = gtk4::Window::new();
    let canvas = Canvas::new();
    window.set_child(Some(&canvas));
    let metrics = SIZES.map(|size| {
        let well = gtk4::ColorDialogButton::new(Some(gtk4::ColorDialog::new()));
        let m = measure_on(&canvas, well.upcast_ref(), size, well.upcast_ref());
        ControlMetrics::fixed(m.nat_w, m.nat_h)
            .with_min_size(m.min_w, m.min_h)
            .with_alignment_insets(m.insets)
    });
    window.destroy();
    Box::new(metrics)
}

/// The measurement style at `size`.
fn style(size: f32) -> TextStyle {
    TextStyle::new(size)
}

fn font(size: f32) -> FontState {
    FontState {
        size,
        ..FontState::default()
    }
}

fn button(text: &str, size: f32) -> gtk4::Button {
    let label = gtk4::Label::new(Some(text));
    label.set_attributes(Some(&font(size).attrs()));
    let button = gtk4::Button::new();
    button.add_css_class("alu-button");
    button.set_child(Some(&label));
    button
}

fn check(text: &str, size: f32, radio: bool) -> gtk4::CheckButton {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_attributes(Some(&font(size).attrs()));
    let check = gtk4::CheckButton::new();
    check.set_child(Some(&label));
    if radio {
        // Grouped: drawn as a radio button, as radio group rows are.
        check.set_group(Some(&gtk4::CheckButton::new()));
    }
    check
}

fn drop_down(css: &AppCss, text: &str, size: f32) -> gtk4::DropDown {
    let model = gtk4::StringList::new(&[text]);
    let drop_down = gtk4::DropDown::new(Some(model), gtk4::Expression::NONE);
    drop_down.add_css_class("alu-select");
    let font = font(size);
    let class = font.css_class();
    css.ensure_class(&class, || font.css_declarations());
    drop_down.add_css_class(&class);
    drop_down
}

fn text_field(size: f32, password: bool) -> gtk4::Widget {
    let attrs = font(size).attrs();
    let widget: gtk4::Widget = if password {
        gtk4::PasswordEntry::new().upcast()
    } else {
        gtk4::Entry::new().upcast()
    };
    set_text_attrs(&widget, &attrs);
    widget
}

fn spin(size: f32) -> gtk4::Widget {
    let spin = gtk4::SpinButton::with_range(0.0, 100.0, 1.0);
    spin.set_width_chars(super::number::LEAST_CHARS);
    set_text_attrs(spin.upcast_ref(), &font(size).attrs());
    spin.upcast()
}

fn set_text_attrs(widget: &gtk4::Widget, attrs: &gtk4::pango::AttrList) {
    if let Some(text) = widget
        .dynamic_cast_ref::<gtk4::Editable>()
        .and_then(|e| e.delegate())
        .and_then(|d| d.downcast::<gtk4::Text>().ok())
    {
        text.set_attributes(Some(attrs));
    }
}

/// A centring wrapper as the backend places switches and scales in.
fn wrap(child: &impl IsA<gtk4::Widget>) -> gtk4::Widget {
    let wrapper = Canvas::new();
    wrapper.put(child, Rect::default());
    wrapper.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heuristic mode must agree with the headless reference on the
    /// platform too, or `Theme::system()` picks Adwaita natively and the
    /// macOS preset headlessly, and every frame and colour differs.
    #[test]
    fn core_default_reports_the_default_platform_and_spacing() {
        let metrics = Metrics::core_default();
        assert_eq!(metrics.platform(), DefaultMetrics.platform());
        assert_eq!(metrics.layout_metrics(), DefaultMetrics.layout_metrics());
    }
}

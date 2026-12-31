//! `PlatformMetrics` measured from real AppKit controls.
//!
//! Each control's chrome and default height come from the `fittingSize` of
//! a real control of that kind and control size, set up the way this
//! backend creates it (system font at the body size): the chrome is the
//! fitting size minus the measured size of the sample text, the default
//! height the fitting height. So a `Select` is exactly as wide as AppKit
//! needs for its widest item, and a small button as tall as AppKit draws
//! one.
//!
//! Probing builds controls, so results are cached per kind and control
//! size. The cache is cleared when the system's fonts change
//! (`NSFontSetChangedNotification`), together with the text measurer's.
//!
//! Default *widths* (text fields, sliders, progress bars) are this toolkit's
//! choice, not the platform's: a text field has no natural width. They stay
//! [`DefaultMetrics`]'s, as do text areas and images.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics, ScrollMetrics};
use aluminium_core::protocol::{
    Appearance, ControlSize, DateParts, DateStyle, Rgba, Size, SystemColor, TableLook, TableStyle,
    TextMeasurer, TextStyle, WidgetKind,
};

use aluminium_core::theme::LayoutMetrics;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSButton, NSColorSpace,
    NSColorWell, NSControl, NSControlSize, NSFont, NSPopUpButton, NSProgressIndicator,
    NSProgressIndicatorStyle, NSSlider, NSStepper, NSSwitch, NSTableViewStyle, NSTextField, NSView,
};
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize, NSString};

use crate::measure::MacTextMeasurer;

/// Date pickers' sizes, as measured.
type DateSizes = Vec<((DateParts, DateStyle, ControlSize), Size)>;

/// The text the text-measured controls are probed with.
const SAMPLE: &str = "Sample";

/// The probed metrics, shared by the core's [`MacMetrics`] and the backend,
/// which clears them when the system fonts change.
#[derive(Clone, Default)]
pub(super) struct MetricsCache(
    Rc<RefCell<Vec<(WidgetKind, ControlSize, ControlMetrics)>>>,
    Rc<RefCell<DateSizes>>,
    Rc<RefCell<Vec<(NSTableViewStyle, f32)>>>,
);

impl MetricsCache {
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
        self.clear_dates();
    }

    /// The date pickers' sizes, which depend on the system's language too.
    pub(super) fn clear_dates(&self) {
        self.1.borrow_mut().clear();
    }

    /// How many (kind, control size) pairs are measured and cached.
    pub(super) fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

/// AppKit's [`PlatformMetrics`] (see the module docs).
#[derive(Clone)]
pub(super) struct MacMetrics {
    mtm: MainThreadMarker,
    pub(super) cache: MetricsCache,
    pub(super) scroll: ScrollMetrics,
    measurer: MacTextMeasurer,
}

impl MacMetrics {
    /// `measurer` measures the probes' titles; the backend keeps a clone
    /// to clear with `cache` when the system fonts change.
    pub(super) fn new(
        mtm: MainThreadMarker,
        cache: MetricsCache,
        measurer: MacTextMeasurer,
    ) -> Self {
        Self {
            mtm,
            cache,
            measurer,
            scroll: scroll_metrics(mtm, objc2_app_kit::NSScroller::preferredScrollerStyle(mtm)),
        }
    }

    fn body_size() -> f32 {
        NSFont::systemFontSize() as f32
    }

    fn probe(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let default = DefaultMetrics.control_metrics(kind, size);
        let mtm = self.mtm;
        let font = NSFont::systemFontOfSize(NSFont::systemFontSize());
        let control_size = ns_control_size(size);
        let text = self.measurer.measure(SAMPLE, &self.body_font(), None);
        let title = NSString::from_str(SAMPLE);
        // Chrome around the sample text: what the control adds to it,
        // rounded up so the text never clips.
        let chrome = |control: &NSControl| -> (f32, f32) {
            control.setFont(Some(&font));
            control.setControlSize(control_size);
            let fit = control.fittingSize();
            (
                (fit.width as f32 - text.width).max(0.0).ceil(),
                (fit.height as f32 - text.height).max(0.0).ceil(),
            )
        };
        // AppKit's own alignment-rect insets and text inset for a control
        // at its fitting size: the insets from `alignmentRectInsets`, and
        // the inset from `firstBaselineOffsetFromTop` less the font's
        // ascent (kept only for kinds that report a text inset).
        let measured = |view: &NSView, metrics: ControlMetrics| -> ControlMetrics {
            view.setFrameSize(view.fittingSize());
            let i = view.alignmentRectInsets();
            let mut metrics = metrics.with_alignment_insets(aluminium_core::Edges {
                left: i.left as f32,
                top: i.top as f32,
                right: i.right as f32,
                bottom: i.bottom as f32,
            });
            if metrics.text_inset.is_some() {
                let inset = view.firstBaselineOffsetFromTop() - font.ascender();
                metrics = metrics.with_text_inset((inset as f32).max(0.0));
            }
            metrics
        };
        // The fitting height of a fixed-size control.
        let height = |view: &NSView| -> Option<f32> {
            let h = view.fittingSize().height as f32;
            (h > 0.0).then(|| h.ceil())
        };
        match kind {
            WidgetKind::Label => {
                let label = NSTextField::labelWithString(&title, mtm);
                let (w, _) = chrome(&label);
                // A label is one line box tall: no vertical chrome.
                measured(&label, default.with_chrome(w, 0.0))
            }
            WidgetKind::Button => {
                // SAFETY: a nil target and action are valid.
                let button =
                    unsafe { NSButton::buttonWithTitle_target_action(&title, None, None, mtm) };
                let (w, h) = chrome(&button);
                measured(&button, default.with_chrome(w, h))
            }
            WidgetKind::Checkbox | WidgetKind::RadioGroup => {
                // SAFETY: a nil target and action are valid.
                let button = unsafe {
                    if kind == WidgetKind::Checkbox {
                        NSButton::checkboxWithTitle_target_action(&title, None, None, mtm)
                    } else {
                        NSButton::radioButtonWithTitle_target_action(&title, None, None, mtm)
                    }
                };
                let (w, h) = chrome(&button);
                measured(&button, default.with_chrome(w, h))
            }
            WidgetKind::Select => {
                let popup = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
                    false,
                );
                popup.addItemWithTitle(&title);
                let (w, h) = chrome(&popup);
                measured(&popup, default.with_chrome(w, h))
            }
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::NumberInput => {
                let field = NSTextField::textFieldWithString(ns_string!("0"), mtm);
                field.setFont(Some(&font));
                field.setControlSize(control_size);
                let mut h = height(&field);
                if kind == WidgetKind::NumberInput {
                    let stepper = NSStepper::new(mtm);
                    stepper.setControlSize(control_size);
                    h = match (h, height(&stepper)) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                }
                measured(
                    &field,
                    default.with_default_size(default.default_width, h.or(default.default_height)),
                )
            }
            WidgetKind::Slider => {
                let slider = NSSlider::new(mtm);
                slider.setControlSize(control_size);
                default.with_default_size(
                    default.default_width,
                    height(&slider).or(default.default_height),
                )
            }
            WidgetKind::ProgressBar => {
                let bar = NSProgressIndicator::new(mtm);
                bar.setStyle(NSProgressIndicatorStyle::Bar);
                bar.setControlSize(control_size);
                default.with_default_size(
                    default.default_width,
                    height(&bar).or(default.default_height),
                )
            }
            WidgetKind::Switch => switch_metrics(mtm, size),
            WidgetKind::ColorWell => {
                let well = NSColorWell::new(mtm);
                well.setControlSize(control_size);
                let fit = well.fittingSize();
                match fit.width > 0.0 && fit.height > 0.0 {
                    true => default.with_default_size(
                        Some((fit.width as f32).ceil()),
                        Some((fit.height as f32).ceil()),
                    ),
                    false => default,
                }
            }
            _ => default,
        }
    }
}

fn ns_control_size(size: ControlSize) -> NSControlSize {
    match size {
        ControlSize::Small => NSControlSize::Small,
        ControlSize::Large => NSControlSize::Large,
        _ => NSControlSize::Regular,
    }
}

/// A switch's size on the running system: 54×24 on macOS 26, 42×25 on
/// macOS 15. AppKit draws an `NSSwitch` at this size whatever its frame is.
fn switch_metrics(mtm: MainThreadMarker, size: ControlSize) -> ControlMetrics {
    let default = DefaultMetrics.control_metrics(WidgetKind::Switch, size);
    let switch = NSSwitch::new(mtm);
    super::button::set_switch_size(&switch, ns_control_size(size));
    let fit = switch.fittingSize();
    match fit.width > 0.0 && fit.height > 0.0 {
        true => default.with_default_size(
            Some((fit.width as f32).ceil()),
            Some((fit.height as f32).ceil()),
        ),
        false => default,
    }
}

/// Conformance uses the reference's control sizes and clock, but AppKit
/// still takes a real gutter out of a scroll view and draws a switch at the
/// one size the running system has. The reference shares these metrics with
/// the native core.
#[derive(Clone)]
pub(super) struct ConformanceMetrics {
    pub(super) scroll: ScrollMetrics,
    /// Small, Regular and Large.
    switches: [ControlMetrics; 3],
}

impl ConformanceMetrics {
    pub(super) fn new(mtm: MainThreadMarker, scroll: ScrollMetrics) -> Self {
        Self {
            scroll,
            switches: [ControlSize::Small, ControlSize::Regular, ControlSize::Large]
                .map(|size| switch_metrics(mtm, size)),
        }
    }
}

impl PlatformMetrics for ConformanceMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        match (kind, size) {
            (WidgetKind::Switch, ControlSize::Small) => self.switches[0],
            (WidgetKind::Switch, ControlSize::Regular) => self.switches[1],
            (WidgetKind::Switch, ControlSize::Large) => self.switches[2],
            _ => DefaultMetrics.control_metrics(kind, size),
        }
    }

    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }

    fn local_now(&self) -> aluminium_core::protocol::DateTime {
        DefaultMetrics.local_now()
    }

    fn scroll_metrics(&self) -> ScrollMetrics {
        self.scroll
    }

    /// A table's scroll bars are overlays whatever the user's are.
    fn table_inset(&self, _: TableStyle, _: Option<&TableLook>) -> f32 {
        0.0
    }
}

impl PlatformMetrics for MacMetrics {
    fn scroll_metrics(&self) -> ScrollMetrics {
        self.scroll
    }

    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let cached = self
            .cache
            .0
            .borrow()
            .iter()
            .find(|(k, s, _)| *k == kind && *s == size)
            .map(|(_, _, metrics)| *metrics);
        if let Some(metrics) = cached {
            return metrics;
        }
        let metrics = self.probe(kind, size);
        self.cache.0.borrow_mut().push((kind, size, metrics));
        metrics
    }

    fn body_font(&self) -> TextStyle {
        TextStyle::new(Self::body_size())
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        // SAFETY: AppKit's appearance name constants, read on the main
        // thread.
        let name = unsafe {
            match appearance {
                Appearance::Dark => NSAppearanceNameDarkAqua,
                _ => NSAppearanceNameAqua,
            }
        };
        let Some(appearance) = NSAppearance::appearanceNamed(name) else {
            return DefaultMetrics.system_color(color, appearance);
        };
        let ns = super::color::ns_color(aluminium_core::protocol::ColorValue::System(color));
        let resolved = super::color::with_appearance(&appearance, || {
            ns.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        });
        let Some(c) = resolved else {
            return DefaultMetrics.system_color(color, Appearance::Light);
        };
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Rgba::new(
            byte(c.redComponent()),
            byte(c.greenComponent()),
            byte(c.blueComponent()),
            byte(c.alphaComponent()),
        )
    }

    fn table_inset(&self, style: TableStyle, look: Option<&TableLook>) -> f32 {
        // A table's scroll bars are overlays whatever the user's are, and
        // a look's border is drawn over the rows.
        let style = super::table::native_style(style, look.is_some());
        let paddings = &self.cache.2;
        let cached = paddings.borrow().iter().find(|(s, _)| *s == style).copied();
        cached.map_or_else(
            || {
                let padding = table_padding(self.mtm, style);
                paddings.borrow_mut().push((style, padding));
                padding
            },
            |(_, padding)| padding,
        )
    }

    fn calendar_locale(&self) -> aluminium_core::metrics::CalendarLocale {
        super::locale::current()
    }

    fn date_picker_size(&self, parts: DateParts, style: DateStyle, size: ControlSize) -> Size {
        let key = (parts, style, size);
        let sizes = &self.cache.1;
        let cached = sizes.borrow().iter().find(|(k, _)| *k == key).map(|e| e.1);
        cached.unwrap_or_else(|| {
            let (width, height) =
                super::pickers::date_picker_size(self.mtm, parts, style, ns_control_size(size));
            sizes.borrow_mut().push((key, Size::new(width, height)));
            Size::new(width, height)
        })
    }

    fn local_now(&self) -> aluminium_core::protocol::DateTime {
        super::locale::now().unwrap_or_else(|| DefaultMetrics.local_now())
    }

    fn layout_metrics(&self) -> LayoutMetrics {
        let measured = measured_spacing(self.mtm);
        let mut metrics = LayoutMetrics::for_platform(self.platform());
        metrics.window_margin = measured.window_margin;
        metrics.control = measured.stack_spacing;
        metrics.related = measured.grid_spacing;
        metrics
    }
}

/// The spacings AppKit's own containers use, read back from them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct MeasuredSpacing {
    /// The standard distance from a view to its window's edge: the space
    /// Auto Layout's standard superview constraint (`|-[view]-|`) leaves.
    pub window_margin: f32,
    /// A new `NSStackView`'s spacing between its views.
    pub stack_spacing: f32,
    /// A new `NSGridView`'s row spacing (`Space::Related`: the rows of a
    /// form).
    pub grid_spacing: f32,
}

/// Measure [`MeasuredSpacing`] from real AppKit containers.
pub(crate) fn measured_spacing(mtm: MainThreadMarker) -> MeasuredSpacing {
    use objc2_app_kit::{NSGridView, NSLayoutConstraint, NSStackView};
    use objc2_foundation::{NSArray, NSDictionary};
    // The standard superview spacing: lay a view out with `|-[v]-|` and
    // read where Auto Layout put it.
    let container = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 400.0)),
    );
    let child = NSView::new(mtm);
    child.setTranslatesAutoresizingMaskIntoConstraints(false);
    container.addSubview(&child);
    let any: &objc2::runtime::AnyObject = &child;
    let views = NSDictionary::from_slices(&[ns_string!("v")], &[any]);
    for format in [ns_string!("H:|-[v]-|"), ns_string!("V:|-[v]-|")] {
        // SAFETY: the views dictionary maps the format's names to views.
        let constraints = unsafe {
            NSLayoutConstraint::constraintsWithVisualFormat_options_metrics_views(
                format,
                objc2_app_kit::NSLayoutFormatOptions::empty(),
                None,
                &views,
            )
        };
        NSLayoutConstraint::activateConstraints(&constraints);
    }
    container.layoutSubtreeIfNeeded();
    let window_margin = child.frame().origin.x as f32;
    let stack_spacing = NSStackView::stackViewWithViews(&NSArray::new(), mtm).spacing() as f32;
    let grid_spacing = NSGridView::new(mtm).rowSpacing() as f32;
    MeasuredSpacing {
        window_margin,
        stack_spacing,
        grid_spacing,
    }
}

/// How much wider than its columns AppKit makes a table of `style`: the
/// padding at both sides of its rows (32 points for `.inset`, 12 for
/// `.fullWidth` on macOS 27), measured from a table with one column.
fn table_padding(mtm: MainThreadMarker, style: NSTableViewStyle) -> f32 {
    use objc2_app_kit::{NSTableColumn, NSTableView, NSTableViewColumnAutoresizingStyle};
    let table = NSTableView::new(mtm);
    table.setIntercellSpacing(NSSize::new(0.0, 0.0));
    table.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::NoColumnAutoresizing);
    table.setStyle(style);
    let column = NSTableColumn::new(mtm);
    column.setWidth(100.0);
    table.addTableColumn(&column);
    table.tile();
    (table.frame().size.width - column.width()).max(0.0) as f32
}

/// The height of a sidebar (source list) row at the user's "Sidebar icon
/// size" (System Settings → Appearance): measured from a source-list
/// `NSOutlineView` at the default row size style, which AppKit resolves
/// to that setting (24, 32 or 40 points on macOS 27). Reported as
/// `LayoutMetrics::sidebar_row_height` once the core has it (WS-9D).
pub(crate) fn sidebar_row_height(mtm: MainThreadMarker) -> f32 {
    use objc2_app_kit::{NSOutlineView, NSTableViewRowSizeStyle, NSTableViewStyle};
    let outline = NSOutlineView::new(mtm);
    outline.setStyle(NSTableViewStyle::SourceList);
    outline.setRowSizeStyle(NSTableViewRowSizeStyle::Default);
    (outline.rowHeight() + outline.intercellSpacing().height) as f32
}

/// The scroll bar's claim on a viewport. Overlay
/// scrollers (the default with a trackpad) take nothing; legacy ones
/// ("Show scroll bars: Always", or a mouse) take their width. Without
/// that reservation, revealing a child near the right edge also scrolls
/// the document sideways.
pub(super) fn scroll_metrics(
    mtm: MainThreadMarker,
    style: objc2_app_kit::NSScrollerStyle,
) -> ScrollMetrics {
    use objc2_app_kit::{NSScroller, NSScrollerStyle};
    if style == NSScrollerStyle::Overlay {
        return ScrollMetrics::OVERLAY;
    }
    let width = NSScroller::scrollerWidthForControlSize_scrollerStyle(
        NSControlSize::Regular,
        NSScrollerStyle::Legacy,
        mtm,
    );
    ScrollMetrics::new(width as f32, false)
}

/// The text kinds whose first baseline the driver reads back.
fn has_baseline(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::NumberInput
            | WidgetKind::Select
    )
}

/// A control's alignment rect in its parent's (flipped) coordinates: its
/// frame less AppKit's `alignmentRectInsets`, whose top is the visual top.
pub(crate) fn alignment_rect_of(view: &NSView) -> aluminium_core::Rect {
    let frame = view.frame();
    let insets = view.alignmentRectInsets();
    aluminium_core::Rect::new(
        (frame.origin.x + insets.left) as f32,
        (frame.origin.y + insets.top) as f32,
        (frame.size.width - insets.left - insets.right) as f32,
        (frame.size.height - insets.top - insets.bottom) as f32,
    )
}

/// The driver's `first_baseline` and `alignment_rect` readbacks for a
/// widget, in its frame's coordinate space (y down): AppKit's
/// `firstBaselineOffsetFromTop` and `alignmentRectInsets`.
pub(super) fn readbacks(
    entry: &super::widget::WidgetEntry,
) -> (Option<f32>, Option<aluminium_core::Rect>) {
    use super::widget::NativeWidget;
    let view = entry.view();
    // A composite's baseline is its text-bearing child's: the number
    // field's (beside its stepper), the first radio row's.
    let text: Option<&NSView> = match &entry.widget {
        NativeWidget::NumberInput { field, .. } => Some(field),
        NativeWidget::RadioGroup { buttons, .. } => buttons.first().map(|b| -> &NSView { b }),
        _ if has_baseline(entry.kind) => Some(view),
        _ => None,
    };
    let baseline = text.map(|text| {
        // The child's top in the widget's frame (the container is flipped,
        // the child need not be), then AppKit's offset from it.
        let top = if std::ptr::eq(text, view) {
            0.0
        } else {
            text.convertRect_toView(text.bounds(), Some(view)).origin.y
        };
        (view.frame().origin.y + top + text.firstBaselineOffsetFromTop()) as f32
    });
    (baseline, Some(alignment_rect_of(view)))
}

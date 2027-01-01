//! Platform metrics: how big native controls are, which font is the body
//! font, and what system colours look like.
//!
//! Layout used to bake AppKit's control sizes into the core for every
//! platform. A backend now reports its own numbers through
//! [`PlatformMetrics`], installed with
//! [`UiCore::set_metrics`](crate::UiCore::set_metrics) before `init`.
//! Backends that report nothing get [`DefaultMetrics`], which holds the
//! original constants, so their geometry does not move.

use crate::controls::Patterns;
pub use crate::controls::{CalendarNames, CalendarWords};
use crate::protocol::{
    Appearance, ControlSize, Date, DateTime, FontMetrics, Rgba, Size, SystemColor, TableLook,
    TableStyle, TextStyle, Time, WidgetKind,
};
use crate::protocol::{DateParts, DateStyle};
use crate::style::{Edges, DEFAULT_FONT_SIZE};
use crate::theme::{LayoutMetrics, Platform};

/// Where a control draws its content (its text, glyph or bezel) when its
/// frame is taller than the content's natural height, or shorter.
///
/// Layout reads it to find a control's first baseline in a frame of any
/// height ([`ControlMetrics::first_baseline_in`]): an AppKit push button
/// stretched from 24pt to 64pt draws its title 20pt lower (centred), while
/// a text field keeps its text at the top.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub enum ContentPlacement {
    /// The content stays at the top of the frame (labels, text fields, the
    /// first row of a radio group).
    #[default]
    Top,
    /// The content is centred vertically in the frame (push buttons,
    /// pop-up buttons, checkboxes).
    Center,
    /// The content stays at the top until the frame is this many points
    /// taller than its natural height, then is centred in the rest:
    /// Aluminium's AppKit text field cell, whose drawing rect is inset 4pt
    /// top and bottom and centres the text only once it has room past
    /// that (24 → 64pt moves the text 16pt, not 20).
    CenterPast(f32),
    /// The content sits at the bottom of the frame.
    Bottom,
}

/// How a native control of one kind sizes itself, in logical points.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ControlMetrics {
    /// Chrome the control adds around its measured text: bezel, border,
    /// checkbox glyph or chevron. Applies to text-measured kinds (`Label`,
    /// `Button`, `Checkbox`, `RadioGroup` per row, `Select`); zero for the
    /// rest.
    pub chrome: Size,
    /// Frame width used when the style leaves width `Auto`. `None` means the
    /// width is intrinsic (measured text plus chrome, or flex sizing).
    pub default_width: Option<f32>,
    /// Frame height used when the style leaves height `Auto`, at the body
    /// font size. `None` means intrinsic.
    pub default_height: Option<f32>,
    /// How much `default_height` grows per point of font size above the
    /// body size, rounded to whole points. Text fields use it so a larger
    /// font gets a taller bezel; a font smaller than the body never shrinks
    /// the control.
    pub height_per_font_point: f32,
    /// The smallest frame layout may give the control, on each axis: flex
    /// shrink never takes it below this. An explicit width or height is the
    /// preferred size, so the floor is the smaller of the two; an explicit
    /// minimum in the app's style (0 included) wins outright. `None` means
    /// no platform minimum (the layout engine's own content-based minimum
    /// still applies).
    pub min_size: Option<Size>,
    /// The control's text inset: the distance from the top of its frame to
    /// the top of its first line's text box. `None` when the kind has no
    /// text or the backend does not report it. The first baseline is this
    /// plus the font's ascent ([`ControlMetrics::first_baseline`]), so the
    /// inset holds at any font size, which a baseline offset would not.
    pub text_inset: Option<f32>,
    /// Where the control draws its content in a frame taller (or shorter)
    /// than the content's natural height. [`ControlMetrics::text_inset`] is
    /// measured at the natural height; this says how it moves from there.
    pub content_placement: ContentPlacement,
    /// How far the visible edge of the control (its bezel or glyph) is
    /// inside its frame, per edge: AppKit's alignment-rect insets. Zero
    /// means the visible edge is the frame.
    pub alignment_insets: Edges,
}

impl ControlMetrics {
    /// Metrics with only a chrome inset.
    pub const fn chrome(width: f32, height: f32) -> Self {
        Self {
            chrome: Size::new(width, height),
            default_width: None,
            default_height: None,
            height_per_font_point: 0.0,
            min_size: None,
            text_inset: None,
            content_placement: ContentPlacement::Top,
            alignment_insets: Edges::all(0.0),
        }
    }

    /// Metrics with only a fixed default frame size.
    pub const fn fixed(width: f32, height: f32) -> Self {
        Self {
            chrome: Size::new(0.0, 0.0),
            default_width: Some(width),
            default_height: Some(height),
            height_per_font_point: 0.0,
            min_size: None,
            text_inset: None,
            content_placement: ContentPlacement::Top,
            alignment_insets: Edges::all(0.0),
        }
    }

    /// Replace the chrome inset.
    pub const fn with_chrome(mut self, width: f32, height: f32) -> Self {
        self.chrome = Size::new(width, height);
        self
    }

    /// Replace the default frame size.
    pub const fn with_default_size(mut self, width: Option<f32>, height: Option<f32>) -> Self {
        self.default_width = width;
        self.default_height = height;
        self
    }

    /// Replace the per-font-point height growth.
    pub const fn with_height_per_font_point(mut self, value: f32) -> Self {
        self.height_per_font_point = value;
        self
    }

    /// Replace the minimum frame size.
    pub const fn with_min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some(Size::new(width, height));
        self
    }

    /// Replace the text inset (see [`ControlMetrics::text_inset`]).
    pub const fn with_text_inset(mut self, text_inset: f32) -> Self {
        self.text_inset = Some(text_inset);
        self
    }

    /// Replace the content placement (see [`ContentPlacement`]).
    pub const fn with_content_placement(mut self, placement: ContentPlacement) -> Self {
        self.content_placement = placement;
        self
    }

    /// The distance from the top of the frame to the first baseline, for
    /// text with `font`'s metrics, when the frame is the control's natural
    /// height: the text inset plus the ascent. `None` when the control
    /// reports no text inset. For a frame of any other height use
    /// [`ControlMetrics::first_baseline_in`].
    pub fn first_baseline(&self, font: &FontMetrics) -> Option<f32> {
        self.text_inset.map(|inset| inset + font.ascent)
    }

    /// Where the top of the first line's text box is in a frame
    /// `frame_height` tall, for a control whose content is naturally
    /// `natural_height` tall (the height layout gives it when nothing
    /// constrains it): the text inset, moved as the
    /// [`ContentPlacement`] says by the difference between the two heights.
    /// `None` when the control reports no text inset.
    pub fn text_top_in(&self, frame_height: f32, natural_height: f32) -> Option<f32> {
        let extra = frame_height - natural_height;
        let shift = match self.content_placement {
            ContentPlacement::Top => 0.0,
            ContentPlacement::Center => extra / 2.0,
            ContentPlacement::CenterPast(past) => (extra - past).max(0.0) / 2.0,
            ContentPlacement::Bottom => extra,
        };
        self.text_inset.map(|inset| inset + shift)
    }

    /// The first baseline in a frame `frame_height` tall (see
    /// [`ControlMetrics::text_top_in`]) for text with `font`'s metrics.
    /// Equal to [`ControlMetrics::first_baseline`] at the natural height.
    pub fn first_baseline_in(
        &self,
        frame_height: f32,
        natural_height: f32,
        font: &FontMetrics,
    ) -> Option<f32> {
        self.text_top_in(frame_height, natural_height)
            .map(|top| top + font.ascent)
    }

    /// Replace the alignment-rect insets.
    pub const fn with_alignment_insets(mut self, insets: Edges) -> Self {
        self.alignment_insets = insets;
        self
    }

    /// [`ControlMetrics::min_size`] for text at `font_size` (the platform
    /// body size being `body_size`), capped on each axis at the control's
    /// default size. A backend that builds its metrics from
    /// [`DefaultMetrics`] and reports a smaller natural size (AppKit's 16pt
    /// slider) is therefore not stretched by a minimum it inherited.
    ///
    /// This is the backend's side of the floor only. The floor layout
    /// applies also follows the app's style, which takes precedence per
    /// axis: an explicit `min_width`/`min_height` replaces it (0 included),
    /// an explicit size in points lowers it to that size, and a percentage
    /// size removes it. A number input is the exception: its parts need the
    /// width its backend reports, so `width` and `width_percent` leave that
    /// minimum standing, and only an explicit `min_width` on the input
    /// itself replaces it. A polish check comparing frames with this value
    /// must skip or adjust the axes the app styled.
    pub fn effective_min_size(&self, font_size: f32, body_size: f32) -> Option<Size> {
        let min = self.min_size?;
        let cap = |min: f32, default: Option<f32>| default.map_or(min, |d| min.min(d));
        Some(Size::new(
            cap(min.width, self.default_width),
            cap(min.height, self.default_height_for(font_size, body_size)),
        ))
    }

    /// The default height for text at `font_size`, given the platform body
    /// size `body_size`. `None` when the height is intrinsic.
    pub fn default_height_for(&self, font_size: f32, body_size: f32) -> Option<f32> {
        self.default_height
            .map(|h| h + ((font_size - body_size).max(0.0) * self.height_per_font_point).round())
    }
}

/// Sizes, fonts and colours as the platform defines them. Provided by the
/// backend; the core's layout and theme engine read it instead of
/// hard-coding one platform's numbers.
///
/// Implementations must be pure: the core may call any method any number of
/// times during layout and expects the same answer for the same arguments.
/// How a platform's scroll bars take space (`WAVE4B.md` §2.2).
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct ScrollMetrics {
    /// The width, in logical points, a vertical scroll bar takes from the
    /// viewport when it is not an overlay (and the height a horizontal one
    /// takes). Zero for overlay scroll bars.
    pub gutter: f32,
    /// Whether scroll bars float over the content (macOS's default, GTK's
    /// overlay scrolling) and so take no room from it.
    pub overlay: bool,
    /// How far in from the viewport's trailing edge an overlay scroll bar
    /// reaches at its widest, with the space it needs beside it: overflowing
    /// content keeps its texts and controls that far in (see
    /// [`ScrollClearance`](crate::view::ScrollClearance)). Zero, the
    /// default, where the platform's own controls lie under the bar
    /// (macOS, GTK) or the bar has a gutter.
    pub clearance: f32,
}

impl ScrollMetrics {
    /// Overlay scroll bars: no gutter.
    pub const OVERLAY: ScrollMetrics = ScrollMetrics {
        gutter: 0.0,
        overlay: true,
        clearance: 0.0,
    };

    /// Scroll bars that take `gutter` points from the viewport.
    pub const fn new(gutter: f32, overlay: bool) -> Self {
        Self {
            gutter,
            overlay,
            clearance: 0.0,
        }
    }

    /// These scroll bars, with `clearance` points at the viewport's
    /// trailing edge kept free of what the user reads or operates.
    pub const fn with_clearance(mut self, clearance: f32) -> Self {
        self.clearance = clearance;
        self
    }

    /// The room a scroll bar takes from the viewport on an axis whose
    /// content overflows: the gutter, unless the scroll bars are overlays.
    pub fn reserved(&self) -> f32 {
        if self.overlay || self.gutter.is_nan() || self.gutter <= 0.0 {
            0.0
        } else {
            self.gutter
        }
    }
}

impl Default for ScrollMetrics {
    fn default() -> Self {
        Self::OVERLAY
    }
}

pub trait PlatformMetrics {
    /// The chrome and default frame of a native `kind` control at `size`.
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics;

    /// The platform's body font. Text whose style sets no size is measured
    /// at this size (and native backends render their default font, which
    /// must be this one).
    fn body_font(&self) -> TextStyle;

    /// A concrete value for a system colour in the given appearance, for the
    /// places where the core needs a number rather than a colour the
    /// backend resolves (blending, contrast checks, themed-tier fills).
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba;

    /// The platform whose design system applies. Defaults to the platform
    /// the binary was compiled for ([`Platform::current`]).
    fn platform(&self) -> Platform {
        Platform::current()
    }

    /// The platform's spacing conventions, for `Theme::system()`. Defaults
    /// to the starting table for [`PlatformMetrics::platform`]
    /// ([`LayoutMetrics::for_platform`]); a backend that measures its own
    /// containers overrides it.
    fn layout_metrics(&self) -> LayoutMetrics {
        LayoutMetrics::for_platform(self.platform())
    }

    /// Whether the backend's tables have a look of the platform's own, for a
    /// table that is sent no `TableLook`. Only asked on Windows, where the
    /// core sends one to a backend that has not (Win32's, which draws its
    /// rows): one that has is sent none while the app keeps the Windows
    /// theme, its control style and its table colours as they come. The
    /// answer stays the same while the backend runs. Defaults to `false`.
    fn own_table_look(&self) -> bool {
        false
    }

    /// How the platform's scroll bars take space. Defaults to overlay
    /// scroll bars with no gutter; a backend whose scroll bars take room
    /// from the viewport (Win32's classic scroll bar, AppKit's legacy
    /// scroller) reports it, and layout lays overflowing content out in
    /// the narrower viewport.
    fn scroll_metrics(&self) -> ScrollMetrics {
        ScrollMetrics::OVERLAY
    }

    /// The points of a table's width its columns cannot have, both sides
    /// together: the padding the platform's own `style` puts round the rows
    /// (AppKit's inset style), or what a table drawn with a `look` keeps
    /// for its border, and a scroll bar that takes room beside them. A
    /// table's flexible columns share the rest. Defaults to the scroll
    /// bar's.
    ///
    /// Tables ask again when their look changes, and when the backend sets
    /// its metrics again ([`UiCore::set_metrics`](crate::UiCore::set_metrics)):
    /// so it does that when the answer is another one for any other reason
    /// (the user's scroll bar setting, the platform's theme). They ask at
    /// each step of a window's resize, so keep what is slow to measure.
    fn table_inset(&self, style: TableStyle, look: Option<&TableLook>) -> f32 {
        let _ = (style, look);
        self.scroll_metrics().reserved()
    }

    /// How the user's locale writes dates and times and starts its week,
    /// for the drawn date picker and calendar (wave 6). Defaults to
    /// [`CalendarLocale::default`]: English, Monday first, `YYYY-MM-DD`,
    /// 24-hour. Read when a picker mounts, and again whenever the backend
    /// reports `Event::EnvironmentChanged` or
    /// [`UiCore::set_metrics`](crate::UiCore::set_metrics) is called, so a
    /// backend that hears the locale change sends the first.
    fn calendar_locale(&self) -> CalendarLocale {
        CalendarLocale::default()
    }

    /// The natural size of a native date picker (wave 6): what it takes to
    /// show any date, as the user's language writes it, at `size`. Asked for
    /// only where `Capabilities::date_picker` or `calendar` is on, and again
    /// when [`calendar_locale`](Self::calendar_locale) changes.
    fn date_picker_size(&self, parts: DateParts, style: DateStyle, size: ControlSize) -> Size {
        let _ = size;
        // AppKit's, at its regular size.
        match (style, parts) {
            (DateStyle::Calendar, _) => Size::new(139.0, 148.0),
            (_, DateParts::Time) => Size::new(72.0, 24.0),
            (_, DateParts::TimeWithSeconds) => Size::new(87.0, 24.0),
            (_, DateParts::DateAndTime) => Size::new(167.0, 24.0),
            _ => Size::new(102.0, 24.0),
        }
    }

    /// The wall-clock time now, for "today" in a calendar (wave 6).
    /// Defaults to the host's clock in UTC; a backend that knows the
    /// user's time zone reports local time. [`DefaultMetrics`] (headless)
    /// returns 2026-01-15 09:30:00, so tests do not depend on the date.
    fn local_now(&self) -> DateTime {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        DateTime::from_unix_seconds(since).unwrap_or(DateTime::UNIX_EPOCH)
    }
}

/// A day of the week.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Weekday {
    #[default]
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    /// The days of a week, from Monday.
    pub const ALL: [Weekday; 7] = [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ];
}

/// The order a locale writes a date's parts in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum DateOrder {
    /// `2026-01-15`.
    #[default]
    YearMonthDay,
    /// `15/01/2026`.
    DayMonthYear,
    /// `01/15/2026`.
    MonthDayYear,
    /// `2026/15/01`.
    YearDayMonth,
    /// `15/2026/01`.
    DayYearMonth,
    /// `01/2026/15`.
    MonthYearDay,
}

/// Whether a locale's clock runs to 24 or to 12 with AM and PM.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum HourCycle {
    #[default]
    H24,
    H12,
}

/// How the user's locale writes dates and times
/// ([`PlatformMetrics::calendar_locale`]).
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct CalendarLocale {
    /// A BCP 47 language tag for month and day names: `"en"`.
    pub language: String,
    pub first_weekday: Weekday,
    pub date_order: DateOrder,
    /// Between a date's parts: `-`, `/`, `.`.
    pub date_separator: char,
    pub hour_cycle: HourCycle,
    /// The whole patterns the system gave
    /// ([`with_short_date`](Self::with_short_date),
    /// [`with_time`](Self::with_time)), used while the fields above are as
    /// those patterns have them: an app that sets one of them gets what it
    /// set.
    pub(crate) patterns: Patterns,
    /// Month and day names, and how a date is written in full.
    pub names: CalendarNames,
    /// The date picker's own words.
    pub words: CalendarWords,
}

impl Default for CalendarLocale {
    /// English, Monday first, `YYYY-MM-DD`, 24-hour.
    fn default() -> Self {
        Self {
            language: "en".into(),
            first_weekday: Weekday::Monday,
            date_order: DateOrder::YearMonthDay,
            date_separator: '-',
            hour_cycle: HourCycle::H24,
            patterns: Patterns::default(),
            names: CalendarNames::default(),
            words: CalendarWords::default(),
        }
    }
}

/// The metrics the core used before backends could report their own: AppKit
/// regular-size controls at a 13pt body font. The headless backend uses
/// them, and so does any backend that never calls
/// [`UiCore::set_metrics`](crate::UiCore::set_metrics).
///
/// Controls use regular metrics except for switches, which AppKit cannot
/// stretch to a different size. These metrics report [`Platform::MacOS`]
/// on every host, so headless layout is the same everywhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DefaultMetrics;

impl PlatformMetrics for DefaultMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        match kind {
            // Native label cells pad the text horizontally (AppKit's
            // NSTextFieldCell insets 2pt per side); without this, labels
            // clip their last glyph.
            // Text insets: the text box is centred in the
            // vertical chrome, so each inset is half of it.
            // The visible text is that 2pt inside the frame on each side,
            // so stacks align the text, not the frame (AppKit reports the
            // label's alignment rect inset by 2pt left and right).
            WidgetKind::Label => ControlMetrics::chrome(4.0, 0.0)
                .with_text_inset(0.0)
                .with_alignment_insets(Edges {
                    left: 2.0,
                    top: 0.0,
                    right: 2.0,
                    bottom: 0.0,
                }),
            // AppKit's push-button fitting size is text + 24pt wide, text +
            // 8pt tall (24pt bezel at the 13pt default font); the bezel does
            // not stretch, so wider insets only add dead space around it.
            // A taller frame centres the title (24 → 64pt moves it 20pt).
            WidgetKind::Button => ControlMetrics::chrome(24.0, 8.0)
                .with_text_inset(4.0)
                .with_content_placement(ContentPlacement::Center),
            // A RadioGroup row carries the same glyph + spacing chrome as a
            // Checkbox; its height inset applies per row. The native glyph
            // rides within the text's line box, so the vertical inset is
            // zero: a row is exactly one line tall (AppKit fitting: text +
            // 22pt × 16pt).
            // A checkbox centres its glyph and title in a taller frame; a
            // radio group's rows stay at the top.
            WidgetKind::Checkbox => ControlMetrics::chrome(22.0, 0.0)
                .with_text_inset(0.0)
                .with_content_placement(ContentPlacement::Center),
            WidgetKind::RadioGroup => ControlMetrics::chrome(22.0, 0.0).with_text_inset(0.0),
            // Text fields: 180pt wide by default (NumberInput adds 20pt for
            // the arrows). At the 13pt body font they are the natural AppKit
            // control height (24pt bezel), and each point of font size above
            // that adds 1.2pt, rounded: an approximation of how the bezel
            // grows around taller text.
            // The bezel never draws shorter than its natural 24pt.
            // The text sits 4pt below the top of the bezel (AppKit's
            // first baseline is 17 = 4 + 12.6 ascent at 13pt), and the
            // backend's field cell centres it once the frame is 8pt
            // taller than its natural height (pixels read back from a
            // rendered field: 24 → 64pt moves the text 16pt).
            WidgetKind::TextInput | WidgetKind::SecureInput => ControlMetrics::fixed(180.0, 24.0)
                .with_chrome(12.0, 10.0)
                .with_height_per_font_point(1.2)
                .with_min_size(0.0, 24.0)
                .with_text_inset(4.0)
                .with_content_placement(ContentPlacement::CenterPast(8.0)),
            WidgetKind::NumberInput => ControlMetrics::fixed(200.0, 24.0)
                .with_chrome(12.0, 10.0)
                .with_height_per_font_point(1.2)
                .with_min_size(0.0, 24.0)
                .with_text_inset(4.0)
                .with_content_placement(ContentPlacement::CenterPast(8.0)),
            // Bezel, chevron control, and cell margins around the widest
            // item title (measured on AppKit). No fixed default: a Select is
            // text-measured, so a long option list never truncates to an
            // arbitrary width.
            WidgetKind::Select => ControlMetrics::chrome(32.0, 8.0)
                .with_text_inset(4.0)
                .with_content_placement(ContentPlacement::Center),
            // At least one knob wide (AppKit's regular knob is about 21pt),
            // and the knob's height.
            WidgetKind::Slider => ControlMetrics::fixed(180.0, 24.0).with_min_size(24.0, 24.0),
            WidgetKind::TextArea => ControlMetrics::fixed(240.0, 96.0),
            WidgetKind::Image => ControlMetrics::fixed(100.0, 100.0),
            WidgetKind::ProgressBar => ControlMetrics::fixed(180.0, 12.0).with_min_size(0.0, 12.0),
            // NSSwitch cannot stretch. Its settled fitting size is also
            // its minimum at the requested control size.
            WidgetKind::Switch => {
                let (width, height) = match size {
                    ControlSize::Small => (44.0, 20.0),
                    ControlSize::Regular => (54.0, 24.0),
                    ControlSize::Large => (64.0, 28.0),
                };
                ControlMetrics::fixed(width, height).with_min_size(width, height)
            }
            // A divider is drawn 1pt thick and must stay visible however
            // crowded its stack is.
            WidgetKind::Divider => ControlMetrics::default().with_min_size(1.0, 1.0),
            WidgetKind::Scroll
            | WidgetKind::Surface
            | WidgetKind::Shape
            | WidgetKind::SplitView => ControlMetrics::default(),
            WidgetKind::Table | WidgetKind::CellGrid => ControlMetrics::default(),
            // As wide as its parts: `date_picker_size`.
            WidgetKind::DatePicker => ControlMetrics::default()
                .with_text_inset(4.0)
                .with_content_placement(ContentPlacement::Center),
            WidgetKind::ColorWell => ControlMetrics::fixed(48.0, 24.0).with_min_size(24.0, 24.0),
            // Content-sized by the app, like a text area: a reasonable
            // default footprint when it sets none (WS-1 Phase D).
            WidgetKind::WebView => ControlMetrics::fixed(320.0, 240.0),
            WidgetKind::LogView => ControlMetrics::fixed(320.0, 160.0),
        }
    }

    fn body_font(&self) -> TextStyle {
        TextStyle {
            size: DEFAULT_FONT_SIZE,
            ..TextStyle::default()
        }
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        match appearance {
            Appearance::Dark => dark_system_color(color),
            _ => color.placeholder_rgba(),
        }
    }

    fn platform(&self) -> Platform {
        Platform::MacOS
    }

    fn layout_metrics(&self) -> LayoutMetrics {
        LayoutMetrics::macos()
    }

    /// A fixed time, 2026-01-15 09:30:00, so headless runs do not depend
    /// on the date.
    fn local_now(&self) -> DateTime {
        DateTime::new(
            Date::new(2026, 1, 15).expect("a real date"),
            Time::new(9, 30, 0).expect("a real time"),
        )
    }
}

/// Static dark-appearance approximations (macOS dark aqua values), the
/// counterpart of [`SystemColor::placeholder_rgba`].
const fn dark_system_color(color: SystemColor) -> Rgba {
    match color {
        SystemColor::Label => Rgba::new(255, 255, 255, 217),
        SystemColor::SecondaryLabel => Rgba::new(255, 255, 255, 140),
        SystemColor::TertiaryLabel => Rgba::new(255, 255, 255, 64),
        SystemColor::PlaceholderText => Rgba::new(255, 255, 255, 63),
        SystemColor::Link => Rgba::rgb(65, 156, 255),
        SystemColor::Accent => Rgba::rgb(10, 132, 255),
        SystemColor::WindowBackground => Rgba::rgb(50, 50, 50),
        SystemColor::ControlBackground => Rgba::rgb(30, 30, 30),
        SystemColor::Separator => Rgba::new(255, 255, 255, 26),
        SystemColor::SelectedContentBackground => Rgba::rgb(0, 88, 208),
        // WS-1D2: white on the accent and on a selection in both
        // appearances, as on macOS.
        SystemColor::TextOnAccent => Rgba::rgb(255, 255, 255),
        SystemColor::SelectedContentText => Rgba::rgb(255, 255, 255),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_dates_and_locale_are_fixed() {
        use crate::protocol::{Date, DateTime, Time};
        assert_eq!(
            DefaultMetrics.local_now(),
            DateTime::new(
                Date::new(2026, 1, 15).unwrap(),
                Time::new(9, 30, 0).unwrap()
            )
        );
        let locale = DefaultMetrics.calendar_locale();
        assert_eq!(locale.language, "en");
        assert_eq!(locale.first_weekday, Weekday::Monday);
        assert_eq!(locale.date_order, DateOrder::YearMonthDay);
        assert_eq!(locale.date_separator, '-');
        assert_eq!(locale.hour_cycle, HourCycle::H24);
    }

    #[test]
    fn default_text_field_height_tracks_the_font_like_the_old_formula() {
        let m = DefaultMetrics.control_metrics(WidgetKind::TextInput, ControlSize::Regular);
        for size in [8.0_f32, 13.0, 14.0, 17.0, 20.5, 32.0] {
            let old = 24.0 + ((size - DEFAULT_FONT_SIZE).max(0.0) * 1.2).round();
            assert_eq!(m.default_height_for(size, DEFAULT_FONT_SIZE), Some(old));
        }
        let label = DefaultMetrics.control_metrics(WidgetKind::Label, ControlSize::Regular);
        assert_eq!(label.default_height_for(30.0, DEFAULT_FONT_SIZE), None);
    }

    /// A measurer whose lines are `ratio` em tall.
    struct Lines(f32);
    impl crate::protocol::TextMeasurer for Lines {
        fn measure(&self, _: &str, style: &TextStyle, _: Option<f32>) -> Size {
            Size::new(0.0, style.size * self.0)
        }
    }

    /// Review item 1 (WS-9A): with a line shorter than 1.2 em the default
    /// ascent and descent overflowed it (48pt on a 56pt line: 57.6). They
    /// are now scaled down in proportion to fill it, with no gap.
    #[test]
    fn default_font_metrics_fit_a_short_line() {
        use crate::protocol::TextMeasurer;
        let style = |size| TextStyle {
            size,
            ..TextStyle::default()
        };
        // 48pt on a 56pt line (7/6 em).
        let f = Lines(56.0 / 48.0).font_metrics(&style(48.0));
        assert!((f.ascent + f.descent - 56.0).abs() < 1e-4, "{f:?}");
        assert_eq!(f.line_gap, 0.0);
        assert!(
            (f.ascent / f.descent - 0.95 / 0.25).abs() < 1e-4,
            "proportions kept"
        );
        // A line of exactly 1 em, and a degenerate empty one.
        let f = Lines(1.0).font_metrics(&style(20.0));
        assert!((f.ascent + f.descent - 20.0).abs() < 1e-4, "{f:?}");
        let f = Lines(0.0).font_metrics(&style(20.0));
        assert_eq!((f.ascent, f.descent, f.line_gap), (0.0, 0.0, 0.0));
        // A roomy line keeps the estimates and gives the rest to the gap.
        let f = Lines(1.5).font_metrics(&style(20.0));
        assert_eq!((f.ascent, f.descent), (19.0, 5.0));
        assert!((f.line_gap - 6.0).abs() < 1e-4);
        // The baseline stays inside its line in every case.
        for ratio in [0.5, 1.0, 1.1, 7.0 / 6.0, 1.2, 1.4, 2.0] {
            let f = Lines(ratio).font_metrics(&style(48.0));
            assert!(
                f.ascent + f.descent <= 48.0 * ratio + 1e-3,
                "{ratio}: {f:?}"
            );
        }
    }

    /// Review item 2 (WS-9A): a control's first baseline in a frame taller
    /// than its content follows how it places the content. Read back from
    /// AppKit controls rendered at 24 and 64pt (rows of glyph ink): a push
    /// button, checkbox and pop-up centre the title (it moves 20pt); a
    /// label keeps it at the top; Aluminium's text field cell moves it
    /// 16pt (centred past an 8pt allowance).
    #[test]
    fn the_first_baseline_follows_how_a_control_places_its_content() {
        let font = FontMetrics {
            ascent: 12.0,
            descent: 3.0,
            line_gap: 1.0,
        };
        let m = |kind| DefaultMetrics.control_metrics(kind, ControlSize::Regular);
        let button = m(WidgetKind::Button);
        assert_eq!(button.content_placement, ContentPlacement::Center);
        assert_eq!(button.first_baseline_in(24.0, 24.0, &font), Some(16.0));
        assert_eq!(button.first_baseline_in(64.0, 24.0, &font), Some(36.0));
        assert_eq!(
            button.first_baseline_in(24.0, 24.0, &font),
            button.first_baseline(&font),
            "the natural height is the Phase A baseline"
        );
        // Squeezed below its content, a centred title moves up.
        assert_eq!(button.first_baseline_in(20.0, 24.0, &font), Some(14.0));
        for kind in [
            WidgetKind::TextInput,
            WidgetKind::SecureInput,
            WidgetKind::NumberInput,
        ] {
            let field = m(kind);
            assert_eq!(field.content_placement, ContentPlacement::CenterPast(8.0));
            assert_eq!(field.text_top_in(24.0, 24.0), Some(4.0), "{kind:?}");
            assert_eq!(field.text_top_in(32.0, 24.0), Some(4.0), "{kind:?}");
            assert_eq!(field.text_top_in(44.0, 24.0), Some(10.0), "{kind:?}");
            assert_eq!(field.text_top_in(64.0, 24.0), Some(20.0), "{kind:?}");
        }
        for kind in [WidgetKind::Label, WidgetKind::RadioGroup] {
            let top = m(kind);
            assert_eq!(top.content_placement, ContentPlacement::Top, "{kind:?}");
            assert_eq!(
                top.first_baseline_in(64.0, 24.0, &font),
                top.first_baseline(&font),
                "{kind:?}"
            );
        }
        for kind in [WidgetKind::Select, WidgetKind::Checkbox] {
            assert_eq!(
                m(kind).content_placement,
                ContentPlacement::Center,
                "{kind:?}"
            );
        }
        let bottom = button.with_content_placement(ContentPlacement::Bottom);
        assert_eq!(bottom.first_baseline_in(64.0, 24.0, &font), Some(56.0));
        // No text inset, no baseline, whatever the placement.
        let slider = m(WidgetKind::Slider);
        assert_eq!(slider.first_baseline_in(64.0, 24.0, &font), None);
    }

    /// `DefaultMetrics` reports AppKit's alignment rects, as probed with
    /// `alignmentRectInsets` on the WS-9B author's Mac (Darwin 27.2): a
    /// label `NSTextField` is inset 2pt left and right; push buttons,
    /// checkboxes, radio buttons, pop-ups and text fields report none.
    #[test]
    fn default_alignment_insets_are_appkits() {
        let m = |kind| DefaultMetrics.control_metrics(kind, ControlSize::Regular);
        let label = m(WidgetKind::Label).alignment_insets;
        assert_eq!(
            (label.left, label.top, label.right, label.bottom),
            (2.0, 0.0, 2.0, 0.0)
        );
        for kind in [
            WidgetKind::Button,
            WidgetKind::TextInput,
            WidgetKind::Checkbox,
            WidgetKind::Select,
        ] {
            assert_eq!(m(kind).alignment_insets, Edges::default(), "{kind:?}");
        }
    }

    #[test]
    fn default_system_colours_follow_appearance() {
        let light = DefaultMetrics.system_color(SystemColor::Label, Appearance::Light);
        let dark = DefaultMetrics.system_color(SystemColor::Label, Appearance::Dark);
        assert_eq!(light, SystemColor::Label.placeholder_rgba());
        assert_eq!(dark, Rgba::new(255, 255, 255, 217));
    }
}

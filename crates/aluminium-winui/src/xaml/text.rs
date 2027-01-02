//! Text measured by the control that shows it, and the controls' metrics.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use aluminium_core::fonts::generation;
use aluminium_core::metrics::{CalendarLocale, ContentPlacement, ScrollMetrics};
use aluminium_core::protocol::{
    Appearance, CellMetrics, ControlSize, DateParts, DateStyle, DateTime, FontFamily, FontMetrics,
    HeuristicMeasurer, Rgba, Size, SystemColor, TableLook, TableStyle, TextMeasurer, TextStyle,
    WidgetKind,
};
use aluminium_core::{ControlMetrics, DefaultMetrics, Edges, PlatformMetrics};
use aluminium_windows::line;
use windows_core::Interface;

use super::fonts::{Font, Installed};
use super::Result;
use crate::bindings::{IUIElement, Size as XamlSize, TextBlock, TextWrapping};
use crate::kinds::calendar;
use crate::kinds::table::plan::BAR;

/// WinUI's body text.
pub(crate) const BODY: f32 = 14.0;
/// WinUI's `ControlHeight`-tall controls.
const CONTROL_HEIGHT: f32 = 32.0;

/// A text, its size, its font, and the width it wraps at.
type Key = (String, u32, Font, Option<u32>);

thread_local! {
    static BLOCKS: Cell<u32> = const { Cell::new(0) };
    static LAST: RefCell<Weak<Measuring>> = const { RefCell::new(Weak::new()) };
}

pub(super) fn is_in_use() -> bool {
    BLOCKS.get() > 0
}

/// The one made last, if it is there still.
pub(super) fn last() -> Option<Measurer> {
    LAST.with_borrow(Weak::upgrade).map(Measurer)
}

/// The block, counted while it is held.
struct Block(TextBlock);

impl Block {
    fn new() -> Result<Self> {
        let block = TextBlock::new()?;
        BLOCKS.set(BLOCKS.get() + 1);
        Ok(Self(block))
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        BLOCKS.set(BLOCKS.get() - 1);
    }
}

/// Measures with a `TextBlock` that is in no window. All clones are one: the
/// core has one, and so may every view of its.
#[derive(Clone)]
pub(crate) struct Measurer(Rc<Measuring>);

struct Measuring {
    /// `None` after [`Measurer::end`].
    block: RefCell<Option<Block>>,
    known: RefCell<HashMap<Key, (Size, f32)>>,
    /// The fonts of the app's own that it measured with, and the count of the core's
    /// fonts at that time.
    faces: RefCell<Vec<Arc<Installed>>>,
    fonts: Cell<u64>,
    /// What the block has on.
    worn: Cell<Option<Font>>,
}

impl Measurer {
    pub(crate) fn new() -> Result<Self> {
        let measuring = Rc::new(Measuring {
            block: RefCell::new(Some(Block::new()?)),
            known: RefCell::default(),
            faces: RefCell::default(),
            fonts: Cell::new(generation()),
            worn: Cell::default(),
        });
        LAST.set(Rc::downgrade(&measuring));
        Ok(Self(measuring))
    }

    /// Let go of what is XAML's, while XAML is still there: whoever has the
    /// measurer may keep it for longer. It estimates from then on.
    pub(crate) fn end(&self) {
        let block = self.0.block.take();
        drop(block); // with nothing borrowed
        self.0.faces.take();
    }

    /// `None`: there is no XAML any more.
    fn block(&self) -> Option<TextBlock> {
        self.0.block.borrow().as_ref().map(|block| block.0.clone())
    }

    /// The text's size and its first baseline.
    fn read(&self, text: &str, style: &TextStyle, width: Option<f32>) -> (Size, f32) {
        let block = self.block();
        let read = block.map(|block| self.ask(&block, text, style, width));
        read.map(Result::unwrap_or_default).unwrap_or_else(|| {
            let size = HeuristicMeasurer.measure(text, style, width);
            (size, HeuristicMeasurer.font_metrics(style).ascent)
        })
    }

    fn ask(
        &self,
        block: &TextBlock,
        text: &str,
        style: &TextStyle,
        width: Option<f32>,
    ) -> Result<(Size, f32)> {
        let fonts = generation();
        if self.0.fonts.replace(fonts) != fonts {
            self.0.known.take();
            self.0.faces.take();
            self.0.worn.take();
        }
        let font = Font {
            family: style.family,
            weight: style.weight.0,
            figures: style.figures,
        };
        // A scale change is a new session in this proof: sizes are kept.
        let key = (
            text.to_string(),
            style.size.to_bits(),
            font,
            width.map(f32::to_bits),
        );
        if let Some(known) = self.0.known.borrow().get(&key) {
            return Ok(*known);
        }
        block.SetText(text)?;
        block.SetFontSize(f64::from(style.size))?;
        if self.0.worn.take() != Some(font) {
            if let Some(face) = font.put(block)? {
                let mut faces = self.0.faces.borrow_mut();
                if !faces.iter().any(|one| Arc::ptr_eq(one, &face)) {
                    faces.push(face);
                }
            }
        }
        self.0.worn.set(Some(font));
        block.SetTextWrapping(match width {
            Some(_) => TextWrapping::Wrap,
            None => TextWrapping::NoWrap,
        })?;
        let element = block.cast::<IUIElement>()?;
        element.Measure(XamlSize {
            width: width.unwrap_or(f32::INFINITY),
            height: f32::INFINITY,
        })?;
        let size = element.DesiredSize()?;
        let read = (
            Size::new(size.width, size.height),
            block.BaselineOffset()? as f32,
        );
        self.0.known.borrow_mut().insert(key, read);
        Ok(read)
    }
}

impl TextMeasurer for Measurer {
    /// Of the font that a cell grid is drawn in.
    fn cell_metrics(&self, style: &TextStyle, scale: f32) -> CellMetrics {
        let drawn = aluminium_windows::cell_rows::measure(style, scale);
        drawn.unwrap_or_else(|| HeuristicMeasurer.cell_metrics(style, scale))
    }

    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.read(text, style, max_width).0
    }

    fn supports_family(&self, _: FontFamily) -> bool {
        true
    }

    fn font_metrics(&self, style: &TextStyle) -> FontMetrics {
        let (size, ascent) = self.read("Ag", style, None);
        FontMetrics {
            ascent,
            descent: size.height - ascent,
            line_gap: 0.0,
        }
    }
}

/// WinUI's sizes, from its own styles.
pub(crate) struct Metrics;

impl PlatformMetrics for Metrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let base = DefaultMetrics.control_metrics(kind, size);
        let fluent = |m: ControlMetrics| {
            // Without one a layout that is short of room makes it as low as its text.
            let least = m.min_size.map_or(0.0, |least| least.width);
            m.with_default_size(m.default_width, Some(CONTROL_HEIGHT))
                .with_min_size(least, CONTROL_HEIGHT)
                .with_content_placement(ContentPlacement::Center)
        };
        match kind {
            WidgetKind::Label => ControlMetrics::chrome(0.0, 0.0),
            // `ButtonPadding` 11 and a border of 1, each side.
            WidgetKind::Button => fluent(ControlMetrics::chrome(24.0, 0.0)),
            // The box, 20, and the padding of 8 before the text.
            WidgetKind::Checkbox => fluent(ControlMetrics::chrome(29.0, 0.0)),
            // The row is 32 high, 6 above the line and 7 under it.
            WidgetKind::RadioGroup => ControlMetrics::chrome(29.0, 13.0),
            // The text, 12 before it and 38 with the arrow after it.
            WidgetKind::Select => fluent(ControlMetrics::chrome(50.0, 0.0)),
            // The track is 40 x 20; WinUI leaves 12 empty after it.
            WidgetKind::Switch => {
                let mut m = ControlMetrics::fixed(52.0, 40.0).with_min_size(52.0, 40.0);
                m.alignment_insets = Edges {
                    left: 0.0,
                    top: 10.0,
                    right: 12.0,
                    bottom: 10.0,
                };
                m
            }
            WidgetKind::Slider => base
                .with_default_size(base.default_width, Some(CONTROL_HEIGHT))
                .with_min_size(18.0, CONTROL_HEIGHT),
            WidgetKind::TextInput | WidgetKind::SecureInput => fluent(base),
            // Its box is never lower than that of a field with one line.
            WidgetKind::TextArea => base.with_min_size(0.0, CONTROL_HEIGHT),
            // The two arrows take 76, and there is a short number before them.
            WidgetKind::NumberInput => fluent(base).with_min_size(112.0, CONTROL_HEIGHT),
            WidgetKind::ProgressBar => ControlMetrics::fixed(180.0, 3.0).with_min_size(0.0, 3.0),
            // A calendar that is smaller is cut: no layout makes it so by itself.
            WidgetKind::DatePicker => base.with_min_size(calendar::SIZE.0, calendar::SIZE.1),
            _ => base,
        }
    }

    fn date_picker_size(&self, parts: DateParts, style: DateStyle, size: ControlSize) -> Size {
        match style {
            DateStyle::Calendar => Size::new(calendar::SIZE.0, calendar::SIZE.1),
            _ => DefaultMetrics.date_picker_size(parts, style, size),
        }
    }

    fn calendar_locale(&self) -> CalendarLocale {
        line::calendar_locale()
    }

    fn local_now(&self) -> DateTime {
        line::local_now()
    }

    /// WinUI's bar lies over the content.
    fn scroll_metrics(&self) -> ScrollMetrics {
        ScrollMetrics::OVERLAY.with_clearance(BAR)
    }

    /// The columns end where the bar begins at its widest, as in the tables of the
    /// other backend for Windows, also while there is none.
    fn table_inset(&self, _: TableStyle, _: Option<&TableLook>) -> f32 {
        BAR
    }

    fn own_table_look(&self) -> bool {
        true
    }

    fn body_font(&self) -> TextStyle {
        TextStyle::new(BODY)
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_control_is_made_lower_than_winui_draws_it() {
        for kind in [
            WidgetKind::Button,
            WidgetKind::Checkbox,
            WidgetKind::Select,
            WidgetKind::Slider,
            WidgetKind::TextInput,
            WidgetKind::TextArea,
            WidgetKind::SecureInput,
            WidgetKind::NumberInput,
        ] {
            let least = Metrics
                .control_metrics(kind, ControlSize::default())
                .min_size;
            assert_eq!(least.map(|least| least.height), Some(32.0), "{kind:?}");
        }
    }
}

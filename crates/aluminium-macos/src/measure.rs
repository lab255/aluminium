//! Text measurement backed by AppKit's `NSString` drawing APIs, so that the
//! core's layout matches what AppKit will actually render.

use std::cell::RefCell;
use std::collections::HashMap;

use aluminium_core::protocol::{FontFamily, Size, TextMeasurer, TextStyle};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSFont, NSFontAttributeName, NSFontWeightBold, NSFontWeightRegular, NSStringDrawingOptions,
    NSStringNSExtendedStringDrawing,
};
use objc2_foundation::{NSDictionary, NSSize, NSString};

/// Width constraint used when the text may not wrap. Large enough for any
/// real label, small enough to stay numerically safe as a `CGFloat`.
const UNBOUNDED: f64 = 1.0e6;

/// Families this backend renders. The widget controller skips the setter
/// for any other family, and the measurer reports it unsupported so the core
/// keeps measuring with the family still on screen.
pub(crate) fn supports_family(family: FontFamily) -> bool {
    matches!(
        family,
        FontFamily::System | FontFamily::Mono | FontFamily::MonoDigits
    )
}

/// The system UI font at `size`, bold or regular. Shared by the measurer and
/// the widget controller so measured and rendered text use identical fonts.
pub(crate) fn system_font(size: f32, bold: bool, family: FontFamily) -> Retained<NSFont> {
    // SAFETY: The `NSFontWeight*` statics are plain CGFloat constants
    // exported by AppKit; reading them has no side effects.
    let weight = if bold {
        unsafe { NSFontWeightBold }
    } else {
        unsafe { NSFontWeightRegular }
    };
    match family {
        FontFamily::System => NSFont::systemFontOfSize_weight(f64::from(size), weight),
        FontFamily::Mono => NSFont::monospacedSystemFontOfSize_weight(f64::from(size), weight),
        FontFamily::MonoDigits => {
            NSFont::monospacedDigitSystemFontOfSize_weight(f64::from(size), weight)
        }
        other => {
            aluminium_core::unhandled!("appkit", "FontFamily", &other);
            NSFont::systemFontOfSize_weight(f64::from(size), weight)
        }
    }
}

/// Font-identity key: (size bits, bold, family).
type FontKey = (u32, bool, FontFamily);

/// Measurement-result key: (text, font, width constraint). The width is
/// `None` for unconstrained measures and the *rounded* width for constrained
/// ones, so non-wrapping text (whose size is width-independent) hits the same
/// entry on every live-resize tick.
type MeasureKey = (String, FontKey, Option<u32>);

/// `boundingRectWithSize` dominates layout cost (~9µs a call); taffy's own
/// cache is keyed on available space and misses during live resize even when
/// the result cannot change. Cap after which the memo resets wholesale — a
/// full window of text re-measures in single-digit milliseconds, so a rare
/// clear beats tracking recency.
const RESULT_CACHE_CAP: usize = 4096;

/// [`TextMeasurer`] implementation using `boundingRectWithSize:options:
/// attributes:context:`. Fonts and measurement results are cached so
/// measurement during layout stays allocation-light and repeat measures are
/// hash lookups.
pub struct MacTextMeasurer {
    fonts: RefCell<HashMap<FontKey, Retained<NSFont>>>,
    results: RefCell<HashMap<MeasureKey, Size>>,
    /// Empty text measures as (0, line-height); memoized per font so the
    /// "Ag" probe runs once, not on every empty label.
    line_heights: RefCell<HashMap<FontKey, f32>>,
}

impl MacTextMeasurer {
    /// A measurer with empty caches.
    pub fn new() -> Self {
        Self {
            fonts: RefCell::new(HashMap::new()),
            results: RefCell::new(HashMap::new()),
            line_heights: RefCell::new(HashMap::new()),
        }
    }

    fn font(&self, size: f32, bold: bool, family: FontFamily) -> Retained<NSFont> {
        self.fonts
            .borrow_mut()
            .entry((size.to_bits(), bold, family))
            .or_insert_with(|| system_font(size, bold, family))
            .clone()
    }

    fn attrs(&self, style: &TextStyle) -> Retained<NSDictionary<NSString, AnyObject>> {
        let font = self.font(style.size, style.bold, style.family);
        // SAFETY: `NSFontAttributeName` is a constant NSString exported by
        // AppKit; reading the static has no side effects.
        let key: &NSString = unsafe { NSFontAttributeName };
        let font_obj: &AnyObject = &font;
        NSDictionary::from_slices(&[key], &[font_obj])
    }
}

impl Default for MacTextMeasurer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextMeasurer for MacTextMeasurer {
    fn supports_family(&self, family: FontFamily) -> bool {
        supports_family(family)
    }

    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let font_key = (style.size.to_bits(), style.bold, style.family);
        if text.is_empty() {
            // Contract: empty text measures as (0, line-height).
            if let Some(&height) = self.line_heights.borrow().get(&font_key) {
                return Size::new(0.0, height);
            }
            let line = bounding_size("Ag", &self.attrs(style), None);
            self.line_heights.borrow_mut().insert(font_key, line.height);
            return Size::new(0.0, line.height);
        }
        let width_key = max_width.map(|w| w.max(0.0).round() as u32);
        let key = (text.to_string(), font_key, width_key);
        if let Some(&size) = self.results.borrow().get(&key) {
            return size;
        }
        let size = bounding_size(text, &self.attrs(style), max_width);
        let mut results = self.results.borrow_mut();
        if results.len() >= RESULT_CACHE_CAP {
            results.clear();
        }
        results.insert(key, size);
        size
    }
}

/// Measure `text` with the given attributes, wrapping to `max_width` when
/// given. Returns logical points, rounded up so text is never clipped.
fn bounding_size(
    text: &str,
    attrs: &NSDictionary<NSString, AnyObject>,
    max_width: Option<f32>,
) -> Size {
    let ns = NSString::from_str(text);
    let constraint = NSSize::new(max_width.map_or(UNBOUNDED, f64::from), UNBOUNDED);
    // SAFETY: `attrs` maps NSAttributedStringKey to valid attribute values
    // (NSFontAttributeName -> NSFont), which is what the method requires.
    let rect = unsafe {
        ns.boundingRectWithSize_options_attributes_context(
            constraint,
            NSStringDrawingOptions::UsesLineFragmentOrigin,
            Some(attrs),
            None,
        )
    };
    Size::new(
        rect.size.width.ceil() as f32,
        rect.size.height.ceil() as f32,
    )
}

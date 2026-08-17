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
    }
}

/// [`TextMeasurer`] implementation using `boundingRectWithSize:options:
/// attributes:context:`. Fonts are cached per (size, weight) so measurement
/// during layout stays allocation-light.
pub(crate) struct MacTextMeasurer {
    fonts: RefCell<HashMap<(u32, bool, FontFamily), Retained<NSFont>>>,
}

impl MacTextMeasurer {
    pub(crate) fn new() -> Self {
        Self {
            fonts: RefCell::new(HashMap::new()),
        }
    }

    fn font(&self, size: f32, bold: bool, family: FontFamily) -> Retained<NSFont> {
        self.fonts
            .borrow_mut()
            .entry((size.to_bits(), bold, family))
            .or_insert_with(|| system_font(size, bold, family))
            .clone()
    }
}

impl TextMeasurer for MacTextMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let font = self.font(style.size, style.bold, style.family);
        // SAFETY: `NSFontAttributeName` is a constant NSString exported by
        // AppKit; reading the static has no side effects.
        let key: &NSString = unsafe { NSFontAttributeName };
        let font_obj: &AnyObject = &font;
        let attrs: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[key], &[font_obj]);
        if text.is_empty() {
            // Contract: empty text measures as (0, line-height).
            let line = bounding_size("Ag", &attrs, None);
            return Size::new(0.0, line.height);
        }
        bounding_size(text, &attrs, max_width)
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

//! The Pango text measurer.
//!
//! It lays text out exactly as the widgets do: the theme's base font
//! description, overridden by the same attributes the widgets carry
//! ([`font::style_attrs`]), and word wrapping that never breaks inside a
//! word (finding H5). A wrap width narrower than the longest word, which
//! the core passes on purpose for min-content, therefore measures as the
//! longest word.
//!
//! Results are cached. The cache and the base font are dropped whenever the
//! GTK font settings change ([`GtkMeasurer::refresh`]), and a family's
//! results when a font is registered under it.

use super::font;
use super::fonts::{self, SizeCache};
use aluminium_core::protocol::{FontFamily, Size, TextMeasurer, TextStyle};
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Entries kept before the cache is cleared wholesale. Live resizing of a
/// window with wrapping labels adds one entry per label per width; the
/// bound keeps that from growing without limit.
const CACHE_LIMIT: usize = 4096;

/// A cheap handle: clones share the layout and the cache, so the backend
/// keeps one to refresh while the core owns another.
#[derive(Clone)]
pub(crate) struct GtkMeasurer {
    inner: Rc<RefCell<Inner>>,
}

struct Inner {
    /// Keeps the Pango context's owner widget alive.
    _probe: gtk4::Label,
    layout: pango::Layout,
    /// Keyed by a hash of (text, style, wrap width); the text is kept to
    /// rule out collisions.
    cache: SizeCache<Size>,
    /// The font registry's generation the cache was filled at: a
    /// registration can change what a registered family draws with.
    fonts_generation: u64,
}

impl GtkMeasurer {
    /// Must run after GTK is initialized.
    pub(crate) fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner::new())),
        }
    }

    /// Re-read the theme's base font and drop every cached result. Called
    /// when the GTK font settings change.
    pub(crate) fn refresh(&self) {
        *self.inner.borrow_mut() = Inner::new();
    }
}

impl Inner {
    fn new() -> Self {
        // A free-standing label: its Pango context carries the theme's
        // default font, exactly what an unstyled GtkLabel starts from.
        let probe = gtk4::Label::new(None);
        let context = probe.pango_context();
        let layout = pango::Layout::new(&context);
        // Never break inside a word: an over-long word overflows the wrap
        // width, which is the contract's longest-word floor. Widgets use
        // the same mode.
        layout.set_wrap(pango::WrapMode::Word);
        Inner {
            _probe: probe,
            layout,
            cache: SizeCache::default(),
            fonts_generation: aluminium_core::fonts::generation(),
        }
    }

    fn measure(&mut self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        if self.fonts_generation != aluminium_core::fonts::generation() {
            let (now, changed) = aluminium_core::fonts::changed_since(self.fonts_generation);
            self.fonts_generation = now;
            self.cache.forget(&changed);
        }
        let key = cache_key(text, style, max_width);
        if let Some(size) = self.cache.get(key, text) {
            return size;
        }
        self.layout.set_attributes(Some(&font::style_attrs(style)));
        self.layout.set_width(match max_width {
            Some(width) => (width.max(1.0) * pango::SCALE as f32).floor() as i32,
            None => -1,
        });
        self.layout.set_text(text);
        let (_, logical) = self.layout.pixel_extents();
        let size = if text.is_empty() {
            // Contract: empty text measures (0, line-height).
            Size::new(0.0, logical.height() as f32)
        } else {
            Size::new(logical.width() as f32, logical.height() as f32)
        };
        // A font that could not be loaded yet measured as the system font.
        let provisional = matches!(style.family, FontFamily::Named(id)
            if fonts::failed(id, style.weight, style.figures));
        if !provisional {
            self.cache
                .insert(key, style.family, text, size, CACHE_LIMIT);
        }
        size
    }
}

fn cache_key(text: &str, style: &TextStyle, max_width: Option<f32>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    style.size.to_bits().hash(&mut hasher);
    style.weight.0.hash(&mut hasher);
    style.line_height.map(f32::to_bits).hash(&mut hasher);
    style.family.hash(&mut hasher);
    style.figures.hash(&mut hasher);
    max_width.map(f32::to_bits).hash(&mut hasher);
    hasher.finish()
}

impl TextMeasurer for GtkMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.inner.borrow_mut().measure(text, style, max_width)
    }

    fn supports_family(&self, family: FontFamily) -> bool {
        font::supports_family(family)
    }
}

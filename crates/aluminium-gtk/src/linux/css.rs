//! The one application-level CSS provider.
//!
//! Earlier versions registered a display-wide provider per widget and
//! reloaded it on every prop change (finding M4). Now there is one provider
//! per backend instance. Rules are keyed by what they style (a font, not a
//! widget), so a thousand labels at the default font share one rule. The
//! stylesheet is rebuilt at most once per mutation batch, and only when a
//! rule was added.

use gtk4::gdk;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

/// Rules that apply to every Aluminium widget of a kind, whatever its props.
const BASE_RULES: &str = "\
/* A label's text area is its frame minus 2px each side: the core measures
   labels with a 4px chrome inset (AppKit's label cell padding). Padding is
   inside the allocation, so the frame still equals the allocation. */
label.alu-label { padding: 0 2px; }
";

pub(crate) struct AppCss {
    provider: gtk4::CssProvider,
    display: Option<gdk::Display>,
    /// Selector → declarations.
    rules: RefCell<BTreeMap<String, String>>,
    dirty: Cell<bool>,
}

impl AppCss {
    /// Register a provider on the default display at application priority.
    pub(crate) fn new() -> Self {
        let provider = gtk4::CssProvider::new();
        let display = gdk::Display::default();
        if let Some(display) = &display {
            gtk4::style_context_add_provider_for_display(
                display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        let css = AppCss {
            provider,
            display,
            rules: RefCell::new(BTreeMap::new()),
            dirty: Cell::new(true),
        };
        css.flush();
        css
    }

    /// Make sure a rule for `class` exists. `declarations` must depend only
    /// on `class`: an existing rule is never rewritten.
    pub(crate) fn ensure_class(&self, class: &str, declarations: impl FnOnce() -> String) {
        let mut rules = self.rules.borrow_mut();
        if !rules.contains_key(class) {
            rules.insert(class.to_owned(), declarations());
            self.dirty.set(true);
        }
    }

    /// Reload the stylesheet if a rule was added since the last flush.
    /// Called once at the end of every batch.
    pub(crate) fn flush(&self) {
        if !self.dirty.replace(false) {
            return;
        }
        let mut sheet = String::from(BASE_RULES);
        for (class, declarations) in self.rules.borrow().iter() {
            // Font properties inherit, but themes set fonts on some inner
            // nodes; the rule covers the widget and all of its descendants
            // (a drop-down's popover list included).
            sheet.push_str(&format!(".{class}, .{class} * {{ {declarations} }}\n"));
        }
        self.provider.load_from_data(&sheet);
    }
}

impl Drop for AppCss {
    fn drop(&mut self) {
        if let Some(display) = &self.display {
            gtk4::style_context_remove_provider_for_display(display, &self.provider);
        }
    }
}

//! The one application-level CSS provider.
//!
//! Earlier versions registered a display-wide provider per widget and
//! reloaded it on every prop change (finding M4). Now there is one provider
//! per backend instance. Rules are keyed by what they style (a font, not a
//! widget), so a thousand labels at the default font share one rule. The
//! stylesheet is rebuilt at most once per mutation batch, and only when a
//! rule was added.

use super::props::SMALL_CLASS;
use aluminium_core::protocol::ControlSize;
use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

/// A label's horizontal padding per side, in pixels: its text area is its
/// frame less this (as AppKit's label cell pads its text). It is inside the
/// allocation, so the frame still equals the allocation. [`super::metrics`]
/// reports it to the core as the label's chrome and alignment insets, so
/// what lines up is the text.
pub(super) const LABEL_PADDING_X: u8 = 2;

/// Rules that apply to every Aluminium widget of a kind, whatever its props.
const BASE_RULES: &str = "\
/* The core sizes a button or drop-down at its text plus the measured
   chrome. Themes also give the content a minimum width (Adwaita 16px), so
   for text narrower than that (empty, x or +) GTK's minimum was above the
   frame. Without that floor GTK's minimum is exactly text plus chrome.
   (Keeping the floor needs a minimum width in `ControlMetrics`; see the
   WS-2 request.) */
button.alu-button, dropdown.alu-select > button { min-width: 0; }

/* ControlSize. GTK has no control sizes of its own; these shrink or grow
   the theme's controls around their text. The core sizes each control from
   these very rules (`metrics` measures prototypes carrying the classes). */
button.alu-size-large, dropdown.alu-size-large > button {
  min-height: 32px; padding-top: 7px; padding-bottom: 7px; }
entry.alu-size-large, spinbutton.alu-size-large { min-height: 44px; }
spinbutton.alu-size-small > button { min-height: 16px; padding-top: 0; padding-bottom: 0; }
/* Its text has room of its own above and below, 28px in all. */
spinbutton.alu-size-small > text { min-height: 16px; padding-top: 0; padding-bottom: 0; }
checkbutton.alu-size-small check, .alu-size-small checkbutton radio {
  min-width: 12px; min-height: 12px; }
checkbutton.alu-size-large check, .alu-size-large checkbutton radio {
  min-width: 20px; min-height: 20px; }
.alu-size-small switch slider { min-width: 16px; min-height: 16px; }
.alu-size-large switch slider { min-width: 28px; min-height: 28px; }
.alu-size-small scale slider { min-width: 16px; min-height: 16px; }
/* The trough is as tall as the knob less its margins (Adwaita's -8px), so
   the small knob would leave it no height, and nothing to slide along. */
.alu-size-small scale trough { min-height: 4px; }
.alu-size-large scale slider { min-width: 24px; min-height: 24px; }

/* A borderless text area (`Prop::Borderless`): its text sits on the
   content behind it, so the view paints no background of its own. (A
   borderless entry takes the theme's own `.flat` class.) */
textview.alu-plain, textview.alu-plain > text { background: none; }

/* A colour well (`pickers`). GTK lays a calendar's day out as chosen in
   every month the user looks at: only the day that is chosen is shown so. */
colorbutton.alu-size-large > button { min-height: 32px; padding: 7px; }
calendar.alu-browsed > grid > label.day-number:selected {
  background: none; color: inherit; outline-color: transparent; box-shadow: none; }

/* A themed field (`Prop::FieldChrome`): the surface draws the frame, the
   fill and the focus, so the editor in it draws none of them. Its borders
   keep their room, which the core measured. */
alu-canvas.alu-field-chrome > entry, alu-canvas.alu-field-chrome > spinbutton {
  background: none; border-color: transparent; box-shadow: none; outline-style: none; }

/* A disabled surface is a themed control, and the core paints its text and
   icons in the theme's disabled colours. GTK would fade them again. */
alu-canvas:disabled > label, alu-canvas:disabled > picture { opacity: 1; filter: none; }

/* A focusable surface draws the platform focus ring while it has keyboard
   focus: round itself, or round one row of it. `ring` gives it the theme's
   width and the surface's corners. */
alu-canvas.alu-focusable:focus-visible,
alu-canvas.alu-ring-on-row:focus-visible alu-canvas.alu-ring-row {
  outline: 2px solid alpha(@theme_selected_bg_color, 0.6);
  outline-offset: -2px; }
alu-canvas.alu-focusable.alu-ring-on-row:focus-visible { outline-style: none; }
";

/// Horizontal chrome per side the core budgets for a button's text
/// (`chrome_insets(Button)` is 24pt wide).
const BUTTON_CHROME_X: i32 = 12;

/// The button padding that makes the theme's chrome match the core's
/// budget: a button's text area is its frame minus margin, border and
/// padding, and themes differ (Adwaita pads 10px a side, Yaru 16px plus a
/// 1px border), so padding is fitted to the theme's border and margin
/// rather than fixed. Read from a probe button; call again when the theme
/// changes.
pub(crate) fn button_chrome_rule() -> String {
    let probe = gtk4::Button::new();
    probe.add_css_class("alu-button");
    // `GtkStyleContext` is deprecated, but it is the only way to read a
    // theme's computed border and margin.
    #[allow(deprecated)]
    let (border, margin) = {
        let style = probe.style_context();
        (style.border(), style.margin())
    };
    let side =
        |border: i16, margin: i16| (BUTTON_CHROME_X - i32::from(border) - i32::from(margin)).max(0);
    format!(
        "button.alu-button {{ padding-left: {}px; padding-right: {}px; }}\n",
        side(border.left(), margin.left()),
        side(border.right(), margin.right()),
    )
}

/// Small buttons, drop-downs, colour wells and fields, as tall as the platform's
/// small controls are, whatever the theme's border takes of it.
fn small_control_rule() -> String {
    const PADDING: i32 = 1;
    const WELL_PADDING: i32 = 2;
    let height = aluminium_core::theme::Theme::adwaita()
        .metrics
        .control_height(ControlSize::Small)
        .round() as i32;
    let button = gtk4::Button::new();
    let well = gtk4::ColorDialogButton::new(None::<gtk4::ColorDialog>);
    let borders = |widget: Option<gtk4::Widget>| {
        // The only way to read a theme's computed border.
        #[allow(deprecated)]
        let border = widget.map(|w| w.style_context().border());
        border.map_or(0, |b| i32::from(b.top()) + i32::from(b.bottom()))
    };
    let (entry, spin) = (
        gtk4::Entry::new(),
        gtk4::SpinButton::with_range(0.0, 1.0, 1.0),
    );
    let content = |widget, padding: i32| (height - 2 * padding - borders(widget)).max(0);
    format!(
        "button.{SMALL_CLASS}, dropdown.{SMALL_CLASS} > button {{ min-height: {}px; \
         padding-top: {PADDING}px; padding-bottom: {PADDING}px; }}\n\
         colorbutton.{SMALL_CLASS} > button {{ min-height: {}px; padding: {WELL_PADDING}px; }}\n\
         entry.{SMALL_CLASS} {{ min-height: {}px; }}\n\
         spinbutton.{SMALL_CLASS} {{ min-height: {}px; }}\n",
        content(Some(button.upcast()), PADDING),
        content(well.first_child(), WELL_PADDING),
        content(Some(entry.upcast()), 0),
        content(Some(spin.upcast()), 0),
    )
}

pub(crate) struct AppCss {
    provider: gtk4::CssProvider,
    display: Option<gdk::Display>,
    /// Selector → declarations.
    rules: RefCell<BTreeMap<String, String>>,
    /// Class → whole rules ([`ensure_rule`](Self::ensure_rule)).
    whole: RefCell<BTreeMap<String, String>>,
    /// Rules computed from the current theme ([`button_chrome_rule`]).
    theme_rules: RefCell<String>,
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
            whole: RefCell::new(BTreeMap::new()),
            theme_rules: RefCell::new(String::new()),
            dirty: Cell::new(true),
        };
        css.refresh_theme_rules();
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

    /// As [`ensure_class`](Self::ensure_class), for a rule with selectors of
    /// its own: `rule` is the whole of it.
    pub(crate) fn ensure_rule(&self, class: &str, rule: impl FnOnce() -> String) {
        let mut rules = self.whole.borrow_mut();
        if !rules.contains_key(class) {
            rules.insert(class.to_owned(), rule());
            self.dirty.set(true);
        }
    }

    /// Recompute the theme-dependent rules (after a theme change). The
    /// sheet is reloaded at the next [`flush`](Self::flush) if they changed.
    pub(crate) fn refresh_theme_rules(&self) {
        let rules = button_chrome_rule() + &small_control_rule();
        if *self.theme_rules.borrow() != rules {
            self.theme_rules.replace(rules);
            self.dirty.set(true);
        }
    }

    /// Reload the stylesheet if a rule changed since the last flush.
    /// Called once at the end of every batch.
    pub(crate) fn flush(&self) {
        if !self.dirty.replace(false) {
            return;
        }
        let mut sheet = format!("label.alu-label {{ padding: 0 {LABEL_PADDING_X}px; }}\n");
        sheet.push_str(BASE_RULES);
        sheet.push_str(&self.theme_rules.borrow());
        for (class, declarations) in self.rules.borrow().iter() {
            // Font properties inherit, but themes set fonts on some inner
            // nodes; the rule covers the widget and all of its descendants
            // (a drop-down's popover list included).
            sheet.push_str(&format!(".{class}, .{class} * {{ {declarations} }}\n"));
        }
        for rule in self.whole.borrow().values() {
            sheet.push_str(rule);
        }
        self.provider.load_from_string(&sheet);
    }
}

impl Drop for AppCss {
    fn drop(&mut self) {
        if let Some(display) = &self.display {
            gtk4::style_context_remove_provider_for_display(display, &self.provider);
        }
    }
}

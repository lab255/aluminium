//! Buttons, text entry, sliders and number inputs.

use super::{Element, ElementBuilder, ElementKind, IntoReactive, View, ViewNode};
use crate::protocol::{FontFamily, Prop};
use crate::reactive::Signal;
use crate::style::{Align, Dim, Style};
use crate::theme::ControlStyle;
use std::rc::Rc;

/// Push button.
pub struct Button {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Button));
        el.push_static_prop(Prop::Text(label.into()));
        Self { el, tier: None }
    }

    /// A button whose label re-renders reactively.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Button));
        el.push_dynamic(Prop::Text, f);
        Self { el, tier: None }
    }

    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_click = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.push_static_prop(Prop::FontSize(size));
        self
    }
}
element_builder!(Button);
style_methods!(Button);
control_view!(Button, Button);

/// Single-line text input.
pub struct TextInput {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl TextInput {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::TextInput)),
            tier: None,
        }
    }

    /// Two-way bind to a string signal: the input shows the signal's value
    /// and edits write back to it. Composes with `on_input` in either call
    /// order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.push_dynamic(Prop::Text, move || s.get());
        // Normal set: other subscribers (labels, memos) must update. The
        // echo back into this widget is suppressed by the core's
        // controlled-input rule, so the caret is safe.
        self.el.handlers.input_writeback = Some(Rc::new(move |text: String| s.set(text)));
        self
    }

    /// Reactive value (one-way; pair with `on_input` for custom handling).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.push_dynamic(Prop::Text, f);
        self
    }
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.el.push_static_prop(Prop::Placeholder(text.into()));
        self
    }
    /// A plain field with no field box (no bezel, border or background):
    /// the text sits on the content behind it, as a note's title does.
    /// Focus shows as the platform shows it on such a field (the caret on
    /// macOS and Windows, the focus ring on GNOME). Natively, needs
    /// `Capabilities::borderless_text` (else the field keeps its frame);
    /// themed, it is drawn with `components.plain_text_field`.
    pub fn borderless(mut self) -> Self {
        self.el.push_static_prop(Prop::Borderless(true));
        self
    }
    /// Called after every user edit with the full new value.
    pub fn on_input(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_input = Some(Rc::new(f));
        self
    }
    /// Called when Enter is pressed.
    pub fn on_submit(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_submit = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.push_static_prop(Prop::FontSize(size));
        self
    }
}
element_builder!(TextInput);
style_methods!(TextInput);
control_view!(TextInput, TextInput);

/// Password entry with the same controlled-input API as [`TextInput`].
pub struct SecureInput {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}
impl SecureInput {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::SecureInput)),
            tier: None,
        }
    }
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.push_dynamic(Prop::Text, move || s.get());
        self.el.handlers.input_writeback = Some(Rc::new(move |v| s.set(v)));
        self
    }
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.push_dynamic(Prop::Text, f);
        self
    }
    pub fn placeholder(mut self, v: impl Into<String>) -> Self {
        self.el.push_static_prop(Prop::Placeholder(v.into()));
        self
    }
    /// A plain field with no field box, as [`TextInput::borderless`].
    pub fn borderless(mut self) -> Self {
        self.el.push_static_prop(Prop::Borderless(true));
        self
    }
    pub fn on_input(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_input = Some(Rc::new(f));
        self
    }
    pub fn on_submit(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_submit = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
    pub fn font_size(mut self, v: f32) -> Self {
        self.el.style.font_size = Some(v);
        self.el.push_static_prop(Prop::FontSize(v));
        self
    }
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        self.el.push_static_prop(Prop::FontFamily(v));
        self
    }
}
element_builder!(SecureInput);
style_methods!(SecureInput);
control_view!(SecureInput, SecureInput);

/// Horizontal slider over a continuous range.
pub struct Slider {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl Slider {
    pub fn new(min: f64, max: f64) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Slider));
        el.push_static_prop(Prop::Range { min, max });
        Self { el, tier: None }
    }

    /// Move in steps of `step` from `min`: the user can choose `min`,
    /// `min + step` and so on, and `max`, also when the steps miss it, by
    /// dragging, with the arrow keys (one step a press) and through
    /// assistive technology. By default, and with a step that is not a
    /// positive number, every value can be chosen. A value the app sets is
    /// shown as it is. There are no tick marks.
    pub fn step(mut self, step: f64) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::Step(_)));
        if step.is_finite() && step > 0.0 {
            self.el.push_static_prop(Prop::Step(step));
        }
        self
    }

    /// Two-way bind to an f64 signal. Composes with `on_change` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<f64>) -> Self {
        self.el.push_dynamic(Prop::Value, move || s.get());
        self.el.handlers.change_writeback = Some(Rc::new(move |v: f64| s.set(v)));
        self
    }

    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.push_dynamic(Prop::Value, f);
        self
    }
    pub fn on_change(mut self, f: impl Fn(f64) + 'static) -> Self {
        self.el.handlers.on_change = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
}
element_builder!(Slider);
style_methods!(Slider);
control_view!(Slider, Slider);

/// Multi-line editable text.
pub struct TextArea {
    el: Box<Element>,
}

impl TextArea {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::TextArea)),
        }
    }

    /// How the scroll bars show ([`ScrollBars`](crate::protocol::ScrollBars)):
    /// the platform's by default (Fluent's overlay bars on Windows, which
    /// take no room); `Classic` for a bar in a gutter of its own beside the
    /// content.
    ///
    /// On Windows a text area's bars are fixed when it is created: a native
    /// `EDIT` reads its scroll bar style once, so a later change is ignored
    /// (a scroll view follows changes). Query it with
    /// [`Capabilities::text_area_scroll_bars_after_creation`](crate::Capabilities::text_area_scroll_bars_after_creation),
    /// and which presentations show as asked with
    /// [`Capabilities::honours_scroll_bars`](crate::Capabilities::honours_scroll_bars).
    pub fn scroll_bars(
        mut self,
        bars: impl super::IntoReactive<crate::protocol::ScrollBars>,
    ) -> Self {
        self.el.push_reactive(bars, Prop::ScrollBars);
        self
    }
    /// What Tab does here ([`TextTabKey`](crate::protocol::TextTabKey)): by
    /// default it moves the focus on, and Shift-Tab back, as in every other
    /// field. With `InsertsTab` it types a tab, for an editor of code or
    /// tables, and Ctrl-Tab and Ctrl-Shift-Tab leave the field.
    pub fn tab_key(mut self, tab: impl super::IntoReactive<crate::protocol::TextTabKey>) -> Self {
        self.el.push_reactive(tab, Prop::TextTabKey);
        self
    }
    /// A plain editor with no frame or background: the text sits on the
    /// content behind it, as a note's body does. Needs
    /// `Capabilities::borderless_text` (else the editor keeps its frame).
    pub fn borderless(mut self) -> Self {
        self.el.push_static_prop(Prop::Borderless(true));
        self
    }

    /// Two-way bind to a string signal: the area shows the signal's value
    /// and edits write back to it. Composes with `on_input` in either call
    /// order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.push_dynamic(Prop::Text, move || s.get());
        // The echo back into this widget is suppressed by the core's
        // controlled-input rule, so the caret is safe.
        self.el.handlers.input_writeback = Some(Rc::new(move |text: String| s.set(text)));
        self
    }

    /// Reactive value (one-way; pair with `on_input` for custom handling).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.push_dynamic(Prop::Text, f);
        self
    }
    /// Called after every user edit with the full new value.
    pub fn on_input(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_input = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.push_static_prop(Prop::FontSize(size));
        self
    }
}
element_builder!(TextArea);
style_methods!(TextArea);
into_view!(TextArea);

/// Editable numeric field with increment/decrement arrows (a spin box).
/// Arrow clicks step the value within the range; typed edits commit on
/// Enter or focus loss (unparseable input reverts silently).
pub struct NumberInput {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl NumberInput {
    /// A field for values from `min` to `max`. A bound that is not a
    /// number is no bound on that side (`f64::MIN` or `f64::MAX`); a range
    /// whose `max` is below its `min` holds `min` alone. Backends clamp
    /// every value to the range, and clamping to an empty or NaN range is
    /// undefined (Rust's `f64::clamp` panics on it).
    pub fn new(min: f64, max: f64) -> Self {
        let (min, max) = crate::protocol::number_range(min, max);
        let mut el = Box::new(Element::new(ElementKind::NumberInput));
        el.push_static_prop(Prop::Range { min, max });
        el.push_static_prop(Prop::Step(1.0));
        Self { el, tier: None }
    }

    /// Change the arrow-click increment (static; the default is 1).
    pub fn step(mut self, step: f64) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::Step(_)));
        self.el.push_static_prop(Prop::Step(step));
        self
    }

    /// Two-way bind to an f64 signal. Composes with `on_change` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<f64>) -> Self {
        self.el.push_dynamic(Prop::Value, move || s.get());
        self.el.handlers.change_writeback = Some(Rc::new(move |v: f64| s.set(v)));
        self
    }

    /// Reactive value (one-way; pair with `on_change`).
    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.push_dynamic(Prop::Value, f);
        self
    }
    /// Called when the user commits a new value (arrow click, or a typed
    /// edit committed by Enter/focus loss), already clamped to the range.
    pub fn on_change(mut self, f: impl Fn(f64) + 'static) -> Self {
        self.el.handlers.on_change = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.push_static_prop(Prop::FontSize(size));
        self
    }
}
element_builder!(NumberInput);
style_methods!(NumberInput);
control_view!(NumberInput, NumberInput);

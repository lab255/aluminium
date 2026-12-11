//! Buttons, text entry, sliders and number inputs.

use super::{Element, ElementBuilder, ElementKind, IntoReactive, Reactive, View, ViewNode};
use crate::protocol::{FontFamily, Prop};
use crate::reactive::Signal;
use crate::style::{Align, Dim, Edges, Style};
use std::rc::Rc;

/// Push button.
pub struct Button {
    el: Element,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Button);
        el.props.push(Prop::Text(label.into()));
        Self { el }
    }

    /// A button whose label re-renders reactively.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Element::new(ElementKind::Button);
        el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        Self { el }
    }

    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_click = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        match enabled.into_reactive() {
            Reactive::Static(value) => self.el.props.push(Prop::Enabled(value)),
            Reactive::Dynamic(f) => self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f()))),
        }
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
}
element_builder!(Button);
style_methods!(Button);
into_view!(Button);

/// Single-line text input.
pub struct TextInput {
    el: Element,
}

impl TextInput {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::TextInput),
        }
    }

    /// Two-way bind to a string signal: the input shows the signal's value
    /// and edits write back to it. Composes with `on_input` in either call
    /// order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(s.get())));
        // Normal set: other subscribers (labels, memos) must update. The
        // echo back into this widget is suppressed by the core's
        // controlled-input rule, so the caret is safe.
        self.el.handlers.input_writeback = Some(Rc::new(move |text: String| s.set(text)));
        self
    }

    /// Reactive value (one-way; pair with `on_input` for custom handling).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        self
    }
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.el.props.push(Prop::Placeholder(text.into()));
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
        match enabled.into_reactive() {
            Reactive::Static(value) => self.el.props.push(Prop::Enabled(value)),
            Reactive::Dynamic(f) => self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f()))),
        }
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
}
element_builder!(TextInput);
style_methods!(TextInput);
into_view!(TextInput);

/// Password entry with the same controlled-input API as [`TextInput`].
pub struct SecureInput {
    el: Element,
}
impl SecureInput {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::SecureInput),
        }
    }
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(s.get())));
        self.el.handlers.input_writeback = Some(Rc::new(move |v| s.set(v)));
        self
    }
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        self
    }
    pub fn placeholder(mut self, v: impl Into<String>) -> Self {
        self.el.props.push(Prop::Placeholder(v.into()));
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
        match enabled.into_reactive() {
            Reactive::Static(value) => self.el.props.push(Prop::Enabled(value)),
            Reactive::Dynamic(f) => self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f()))),
        }
        self
    }
    pub fn font_size(mut self, v: f32) -> Self {
        self.el.style.font_size = Some(v);
        self.el.props.push(Prop::FontSize(v));
        self
    }
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        self.el.props.push(Prop::FontFamily(v));
        self
    }
}
element_builder!(SecureInput);
style_methods!(SecureInput);
into_view!(SecureInput);

/// Horizontal slider over a continuous range.
pub struct Slider {
    el: Element,
}

impl Slider {
    pub fn new(min: f64, max: f64) -> Self {
        let mut el = Element::new(ElementKind::Slider);
        el.props.push(Prop::Range { min, max });
        Self { el }
    }

    /// Two-way bind to an f64 signal. Composes with `on_change` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<f64>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Value(s.get())));
        self.el.handlers.change_writeback = Some(Rc::new(move |v: f64| s.set(v)));
        self
    }

    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Value(f())));
        self
    }
    pub fn on_change(mut self, f: impl Fn(f64) + 'static) -> Self {
        self.el.handlers.on_change = Some(Rc::new(f));
        self
    }
    /// Enable or disable: takes a `bool`, a closure re-run reactively, or a
    /// signal.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        match enabled.into_reactive() {
            Reactive::Static(value) => self.el.props.push(Prop::Enabled(value)),
            Reactive::Dynamic(f) => self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f()))),
        }
        self
    }
}
element_builder!(Slider);
style_methods!(Slider);
into_view!(Slider);

/// Multi-line editable text.
pub struct TextArea {
    el: Element,
}

impl TextArea {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::TextArea),
        }
    }

    /// Two-way bind to a string signal: the area shows the signal's value
    /// and edits write back to it. Composes with `on_input` in either call
    /// order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(s.get())));
        // The echo back into this widget is suppressed by the core's
        // controlled-input rule, so the caret is safe.
        self.el.handlers.input_writeback = Some(Rc::new(move |text: String| s.set(text)));
        self
    }

    /// Reactive value (one-way; pair with `on_input` for custom handling).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(f())));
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
        match enabled.into_reactive() {
            Reactive::Static(value) => self.el.props.push(Prop::Enabled(value)),
            Reactive::Dynamic(f) => self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f()))),
        }
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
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
    el: Element,
}

impl NumberInput {
    pub fn new(min: f64, max: f64) -> Self {
        let mut el = Element::new(ElementKind::NumberInput);
        el.props.push(Prop::Range { min, max });
        el.props.push(Prop::Step(1.0));
        Self { el }
    }

    /// Change the arrow-click increment (static; the default is 1).
    pub fn step(mut self, step: f64) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::Step(_)));
        self.el.props.push(Prop::Step(step));
        self
    }

    /// Two-way bind to an f64 signal. Composes with `on_change` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<f64>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Value(s.get())));
        self.el.handlers.change_writeback = Some(Rc::new(move |v: f64| s.set(v)));
        self
    }

    /// Reactive value (one-way; pair with `on_change`).
    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Value(f())));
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
        match enabled.into_reactive() {
            Reactive::Static(value) => self.el.props.push(Prop::Enabled(value)),
            Reactive::Dynamic(f) => self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f()))),
        }
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
}
element_builder!(NumberInput);
style_methods!(NumberInput);
into_view!(NumberInput);

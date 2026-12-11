//! Toggles and pickers: checkboxes, switches, selects and radio groups.

use super::{Element, ElementBuilder, ElementKind, IntoReactive, Reactive, View, ViewNode};
use crate::protocol::Prop;
use crate::reactive::Signal;
use crate::style::{Align, Dim, Edges, Style};
use std::rc::Rc;

/// Checkbox with a built-in label.
pub struct Checkbox {
    el: Element,
}

impl Checkbox {
    pub fn new(label: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Checkbox);
        el.props.push(Prop::Text(label.into()));
        Self { el }
    }

    /// Two-way bind to a bool signal. Composes with `on_toggle` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<bool>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Checked(s.get())));
        self.el.handlers.toggle_writeback = Some(Rc::new(move |v: bool| s.set(v)));
        self
    }

    pub fn checked(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Checked(f())));
        self
    }
    pub fn on_toggle(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.el.handlers.on_toggle = Some(Rc::new(f));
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
element_builder!(Checkbox);
style_methods!(Checkbox);
into_view!(Checkbox);

/// Drop-down list of exclusive options. Always has a selection; the initial
/// one is index 0 unless `selected`/`bind` says otherwise.
pub struct Select {
    el: Element,
}

impl Select {
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut el = Element::new(ElementKind::Select);
        el.props
            .push(Prop::Items(items.into_iter().map(Into::into).collect()));
        Self { el }
    }

    /// A select whose option list re-renders reactively. The backend keeps
    /// the current selection when its index is still in range, otherwise
    /// clamps.
    pub fn dynamic(f: impl Fn() -> Vec<String> + 'static) -> Self {
        let mut el = Element::new(ElementKind::Select);
        el.dyn_props.push(Rc::new(move || Prop::Items(f())));
        Self { el }
    }

    /// Two-way bind the selected index to a signal. Composes with
    /// `on_select` in either call order — the write-back runs first, then
    /// the user handler.
    pub fn bind(mut self, s: Signal<usize>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Selected(s.get())));
        self.el.handlers.select_writeback = Some(Rc::new(move |i: usize| s.set(i)));
        self
    }

    /// Reactive selected index (one-way; pair with `on_select`).
    pub fn selected(mut self, f: impl Fn() -> usize + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Selected(f())));
        self
    }
    /// Called when the user picks an option, with its index.
    pub fn on_select(mut self, f: impl Fn(usize) + 'static) -> Self {
        self.el.handlers.on_select = Some(Rc::new(f));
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
element_builder!(Select);
style_methods!(Select);
into_view!(Select);

/// Bare on/off toggle switch, with no built-in label.
pub struct Switch {
    el: Element,
}

impl Switch {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Switch),
        }
    }

    /// Two-way bind to a bool signal. Composes with `on_toggle` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<bool>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Checked(s.get())));
        self.el.handlers.toggle_writeback = Some(Rc::new(move |v: bool| s.set(v)));
        self
    }

    /// Reactive checked state (one-way; pair with `on_toggle`).
    pub fn checked(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Checked(f())));
        self
    }
    /// Called when the user flips the switch, with the new state.
    pub fn on_toggle(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.el.handlers.on_toggle = Some(Rc::new(f));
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
element_builder!(Switch);
style_methods!(Switch);
into_view!(Switch);

/// Vertical stack of mutually exclusive radio buttons — one logical widget.
/// Always has a selection; the initial one is index 0 unless
/// `selected`/`bind` says otherwise.
pub struct RadioGroup {
    el: Element,
}

impl RadioGroup {
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut el = Element::new(ElementKind::RadioGroup);
        el.props
            .push(Prop::Items(items.into_iter().map(Into::into).collect()));
        Self { el }
    }

    /// A group whose item list re-renders reactively. The backend keeps the
    /// current selection when its index is still in range, otherwise
    /// clamps.
    pub fn dynamic(f: impl Fn() -> Vec<String> + 'static) -> Self {
        let mut el = Element::new(ElementKind::RadioGroup);
        el.dyn_props.push(Rc::new(move || Prop::Items(f())));
        Self { el }
    }

    /// Two-way bind the selected index to a signal. Composes with
    /// `on_select` in either call order — the write-back runs first, then
    /// the user handler.
    pub fn bind(mut self, s: Signal<usize>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Selected(s.get())));
        self.el.handlers.select_writeback = Some(Rc::new(move |i: usize| s.set(i)));
        self
    }

    /// Reactive selected index (one-way; pair with `on_select`).
    pub fn selected(mut self, f: impl Fn() -> usize + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Selected(f())));
        self
    }
    /// Called when the user picks a radio button, with its index.
    pub fn on_select(mut self, f: impl Fn(usize) + 'static) -> Self {
        self.el.handlers.on_select = Some(Rc::new(f));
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
element_builder!(RadioGroup);
style_methods!(RadioGroup);
into_view!(RadioGroup);

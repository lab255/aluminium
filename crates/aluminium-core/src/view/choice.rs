//! Toggles and pickers: checkboxes, switches, selects and radio groups.

use super::{Element, ElementBuilder, ElementKind, IntoReactive, View};
use crate::protocol::Prop;
use crate::reactive::Signal;
use crate::style::{Align, Dim, Style};
use crate::theme::ControlStyle;
use std::rc::Rc;

/// Checkbox with a built-in label.
pub struct Checkbox {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl Checkbox {
    pub fn new(label: impl Into<String>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Checkbox));
        el.push_static_prop(Prop::Text(label.into()));
        Self { el, tier: None }
    }

    /// Two-way bind to a bool signal. Composes with `on_toggle` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<bool>) -> Self {
        self.el.push_dynamic(Prop::Checked, move || s.get());
        self.el.handlers.toggle_writeback = Some(Rc::new(move |v: bool| s.set(v)));
        self
    }

    pub fn checked(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.push_dynamic(Prop::Checked, f);
        self
    }
    pub fn on_toggle(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.el.handlers.on_toggle = Some(Rc::new(f));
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
element_builder!(Checkbox);
style_methods!(Checkbox);
control_view!(Checkbox, Checkbox);

/// Drop-down list of exclusive options. Always has a selection; the initial
/// one is index 0 unless `selected`/`bind` says otherwise.
pub struct Select {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl Select {
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Select));
        el.props
            .push(Prop::Items(items.into_iter().map(Into::into).collect()));
        Self { el, tier: None }
    }

    /// A select whose option list re-renders reactively. The backend keeps
    /// the current selection when its index is still in range, otherwise
    /// clamps.
    pub fn dynamic(f: impl Fn() -> Vec<String> + 'static) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Select));
        el.push_dynamic(Prop::Items, f);
        Self { el, tier: None }
    }

    /// Two-way bind the selected index to a signal. Composes with
    /// `on_select` in either call order — the write-back runs first, then
    /// the user handler.
    pub fn bind(mut self, s: Signal<usize>) -> Self {
        self.el.push_dynamic(Prop::Selected, move || s.get());
        let model = crate::controls::Model::Signal(s.key());
        self.el.handlers.part = Some(Rc::new(super::PartHandlers::Chooses(model)));
        self.el.handlers.select_writeback = Some(Rc::new(move |i: usize| s.set(i)));
        self
    }

    /// Reactive selected index (one-way; pair with `on_select`).
    pub fn selected(mut self, f: impl Fn() -> usize + 'static) -> Self {
        self.el.push_dynamic(Prop::Selected, f);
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
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
}
element_builder!(Select);
style_methods!(Select);
control_view!(Select, Select);

/// Bare on/off toggle switch, with no built-in label.
pub struct Switch {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl Switch {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::Switch)),
            tier: None,
        }
    }

    /// Two-way bind to a bool signal. Composes with `on_toggle` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<bool>) -> Self {
        self.el.push_dynamic(Prop::Checked, move || s.get());
        self.el.handlers.toggle_writeback = Some(Rc::new(move |v: bool| s.set(v)));
        self
    }

    /// Reactive checked state (one-way; pair with `on_toggle`).
    pub fn checked(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.push_dynamic(Prop::Checked, f);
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
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
}
element_builder!(Switch);
style_methods!(Switch);
control_view!(Switch, Switch);

/// Vertical stack of mutually exclusive radio buttons — one logical widget.
/// Always has a selection; the initial one is index 0 unless
/// `selected`/`bind` says otherwise.
pub struct RadioGroup {
    el: Box<Element>,
    /// The tier `.control_style(..)` asked for.
    tier: Option<ControlStyle>,
}

impl RadioGroup {
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::RadioGroup));
        el.props
            .push(Prop::Items(items.into_iter().map(Into::into).collect()));
        Self { el, tier: None }
    }

    /// A group whose item list re-renders reactively. The backend keeps the
    /// current selection when its index is still in range, otherwise
    /// clamps.
    pub fn dynamic(f: impl Fn() -> Vec<String> + 'static) -> Self {
        let mut el = Box::new(Element::new(ElementKind::RadioGroup));
        el.push_dynamic(Prop::Items, f);
        Self { el, tier: None }
    }

    /// Two-way bind the selected index to a signal. Composes with
    /// `on_select` in either call order — the write-back runs first, then
    /// the user handler.
    pub fn bind(mut self, s: Signal<usize>) -> Self {
        self.el.push_dynamic(Prop::Selected, move || s.get());
        self.el.handlers.select_writeback = Some(Rc::new(move |i: usize| s.set(i)));
        self
    }

    /// Reactive selected index (one-way; pair with `on_select`).
    pub fn selected(mut self, f: impl Fn() -> usize + 'static) -> Self {
        self.el.push_dynamic(Prop::Selected, f);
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
        self.el.push_reactive(enabled, Prop::Enabled);
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.push_static_prop(Prop::FontSize(size));
        self
    }
}
element_builder!(RadioGroup);
style_methods!(RadioGroup);
control_view!(RadioGroup, RadioGroup);

//! The themed push button.

use super::dispatch::{reader, take_value, Common};
use super::shell::{min_height, Shell};
use super::state::{Machine, Painter};
use crate::protocol::{AccessibilityRole, ButtonRole, ButtonStyle, ControlSize, Prop};
use crate::theme::{use_theme, TextRole};
use crate::view::{Element, Reactive, Text, View};
use std::rc::Rc;

/// A themed button's props.
#[non_exhaustive]
pub struct ButtonProps {
    /// The visible text, also its accessible name.
    pub label: Reactive<String>,
    /// The visual style; picks `components.button.<style>`.
    pub style: ButtonStyle,
    /// The role. A `Default` button draws as `Prominent` unless it has a
    /// style other than `Bordered`.
    pub role: ButtonRole,
    pub size: ControlSize,
    pub enabled: Reactive<bool>,
}

impl ButtonProps {
    pub fn new(label: impl Into<String>) -> Self {
        ButtonProps {
            label: Reactive::Static(label.into()),
            style: ButtonStyle::Bordered,
            role: ButtonRole::Normal,
            size: ControlSize::Regular,
            enabled: Reactive::Static(true),
        }
    }
}

/// The text role for a control's text at `size`.
pub(super) fn text_role(size: ControlSize) -> TextRole {
    match size {
        ControlSize::Small => TextRole::Callout,
        _ => TextRole::Body,
    }
}

/// A themed button from a [`Button`](crate::view::Button) builder's
/// element.
pub(super) fn from_element(mut el: Element) -> View {
    let common = Common::take(&mut el);
    let label = take_value(&mut el, Prop::Text(String::new()), |p| match p {
        Prop::Text(s) => Some(s),
        _ => None,
    });
    let style = take_value(
        &mut el,
        Prop::ButtonStyle(ButtonStyle::Bordered),
        |p| match p {
            Prop::ButtonStyle(s) => Some(s),
            _ => None,
        },
    );
    let role = take_value(&mut el, Prop::ButtonRole(ButtonRole::Normal), |p| match p {
        Prop::ButtonRole(r) => Some(r),
        _ => None,
    });
    let enabled = take_value(&mut el, Prop::Enabled(true), |p| match p {
        Prop::Enabled(e) => Some(e),
        _ => None,
    });
    let props = ButtonProps {
        label: label.unwrap_or(Reactive::Static(String::new())),
        style: static_or(style, ButtonStyle::Bordered),
        role: static_or(role, ButtonRole::Normal),
        size: common.style.control_size,
        enabled: enabled.unwrap_or(Reactive::Static(true)),
    };
    build(props, el.handlers.on_click.take(), common)
}

/// A static prop's value; a reactive one (no builder makes one for these
/// props) falls back to `default`.
pub(super) fn static_or<T>(value: Option<Reactive<T>>, default: T) -> T {
    match value {
        Some(Reactive::Static(v)) => v,
        _ => default,
    }
}

fn build(props: ButtonProps, on_click: Option<Rc<dyn Fn()>>, common: Common) -> View {
    let theme = use_theme();
    let machine = Machine::new(reader(props.enabled));
    let variant = match (props.role, props.style) {
        (ButtonRole::Default, ButtonStyle::Bordered) => ButtonStyle::Prominent,
        (_, style) => style,
    };
    let m = machine.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(move |t| *t.components.button_style(variant)),
        flags: Rc::new(move || m.flags(false)),
    };
    let label = reader(props.label);
    let text = {
        let label = label.clone();
        let p = painter.clone();
        Text::dynamic(move || label())
            .text_style(text_role(props.size))
            .dynamic_color(move || p.foreground())
            .a11y_hidden(true)
    };
    let (height, padding) = theme.with(|t| {
        let rest = t.components.button_style(variant).rest;
        (t.metrics.control_height(props.size), rest.padding)
    });
    let activate = on_click.map(|f| f as Rc<dyn Fn()>);
    let shell = Shell {
        role: AccessibilityRole::Button,
        machine,
        common,
        name: Some(label),
        // A button without a handler is still pressable (and announced as
        // a button); pressing it does nothing.
        activate: Some(activate.unwrap_or_else(|| Rc::new(|| {}))),
        keys: None,
        drag: None,
    };
    let mut surface = shell.build(vec![text.into()], Some(&painter), true);
    if variant != ButtonStyle::Link {
        min_height(&mut surface, height);
    }
    super::shell::pad(&mut surface, padding);
    surface.into()
}

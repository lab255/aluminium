//! The themed push button.

use super::dispatch::{reader, take_value, Common};
use super::shell::{control_box, Shell};
use super::state::{Machine, Painter};
use crate::protocol::{AccessibilityRole, ButtonRole, ButtonStyle, ControlSize, Prop};
use crate::style::Style;
use crate::theme::{use_theme, ColorToken, TextRole};
use crate::view::{Element, ElementBuilder, Reactive, Text, View};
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

/// A control's text in the theme's type for its size, unless the app set a
/// font on the control (`.font_size(..)`, `.font_family(..)`), which the
/// text then takes.
pub(super) fn label_text(text: Text, size: ControlSize, style: &Style) -> Text {
    let Some(font_size) = style.font_size else {
        return text.text_style(text_role(size));
    };
    let text = text.font_size(font_size).font_family(style.font_family);
    if style.bold {
        text.bold()
    } else {
        text
    }
}

fn build(props: ButtonProps, on_click: Option<Rc<dyn Fn()>>, common: Common) -> View {
    let theme = use_theme();
    let machine = Machine::new(reader(props.enabled));
    let variant = match (props.role, props.style) {
        (ButtonRole::Default, ButtonStyle::Bordered) => ButtonStyle::Prominent,
        (_, style) => style,
    };
    let destructive = props.role == ButtonRole::Destructive;
    let m = machine.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(move |t| {
            let mut style = *t.components.button_style(variant);
            if destructive {
                // A destructive action is drawn in the danger colour: the
                // fill of a prominent button, the text of any other.
                let danger = Some(ColorToken::Danger.into());
                if variant == ButtonStyle::Prominent {
                    style.rest.background = danger;
                } else {
                    style.rest.foreground = danger;
                }
            }
            style
        }),
        flags: Rc::new(move || m.flags(false)),
        // A link is as tall as its text; other buttons as their size.
        cap: (variant != ButtonStyle::Link)
            .then(|| super::state::control_cap(props.size))
            .flatten(),
    };
    let label = reader(props.label);
    let text = {
        let label = label.clone();
        let p = painter.clone();
        label_text(Text::dynamic(move || label()), props.size, &common.style)
            .dynamic_color(move || p.foreground())
            .a11y_hidden(true)
    };
    let activate = on_click.map(|f| f as Rc<dyn Fn()>);
    let enabled = machine.enabled.clone();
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
    keyboard_role(surface.el_mut(), props.role, enabled);
    let size = props.size;
    control_box(&mut surface, move |t| {
        // A link is as tall as its text.
        let height = (variant != ButtonStyle::Link).then(|| t.metrics.control_height(size));
        (height, t.components.button_style(variant).rest.padding)
    });
    surface.into()
}

/// Give a themed button's surface its role in the window's keyboard model,
/// as a native button has it: plain Return clicks the `Default` button and
/// plain Escape the `Cancel` button (the backend's `surface_button_roles`,
/// "Keyboard dispatch" in `BACKEND_CONTRACT.md`). The focused control
/// still has the first claim on Return: a focused themed button takes it
/// where the platform's buttons do ([`Shell`]).
///
/// A disabled button holds no role, so it never takes the key from the
/// window's other buttons: the role follows `enabled`.
fn keyboard_role(el: &mut Element, role: ButtonRole, enabled: Rc<dyn Fn() -> bool>) {
    if !matches!(role, ButtonRole::Default | ButtonRole::Cancel) {
        return;
    }
    crate::view::chrome::supports(
        |c| c.surface_button_roles,
        "surface_button_roles",
        "Return and Escape reaching a themed default or cancel button",
    );
    el.push_dyn_prop(
        Prop::ButtonRole(ButtonRole::Normal),
        Rc::new(move || Prop::ButtonRole(if enabled() { role } else { ButtonRole::Normal })),
    );
}

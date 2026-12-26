//! The themed push button.

use super::dispatch::{reader, take_value, Common};
use super::shell::{control_box, Shell};
use super::state::{Machine, Painter};
use crate::protocol::{
    AccessibilityRole, ButtonRole, ButtonStyle, ColorValue, ControlSize, Key, Modifiers, Prop,
    Shortcut,
};
use crate::style::Style;
use crate::theme::kit::readable;
use crate::theme::{
    use_theme, Color, ColorToken, ReturnKey, StateStyle, TextRole, Theme, ThemeHandle,
};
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
    /// The keyboard shortcut that clicks it (`Button::shortcut`), in the
    /// app's convention ([`Shortcut::primary`] for ⌘ or Ctrl): sent in the
    /// backend's keyboard convention, resolved at mount.
    pub shortcut: Option<Shortcut>,
    /// A `Button`'s shortcut, already resolved at mount by the button
    /// (WS-10B2): it wins over `shortcut`.
    resolved_shortcut: Option<Rc<dyn Fn() -> Shortcut>>,
}

impl ButtonProps {
    pub fn new(label: impl Into<String>) -> Self {
        ButtonProps {
            label: Reactive::Static(label.into()),
            style: ButtonStyle::Bordered,
            role: ButtonRole::Normal,
            size: ControlSize::Regular,
            enabled: Reactive::Static(true),
            shortcut: None,
            resolved_shortcut: None,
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
    let shortcut = take_value(
        &mut el,
        Prop::KeyEquivalent(Shortcut::primary('a')),
        |p| match p {
            Prop::KeyEquivalent(s) => Some(s),
            _ => None,
        },
    );
    let props = ButtonProps {
        label: label.unwrap_or(Reactive::Static(String::new())),
        style: static_or(style, ButtonStyle::Bordered),
        role: static_or(role, ButtonRole::Normal),
        size: common.style.control_size,
        enabled: enabled.unwrap_or(Reactive::Static(true)),
        shortcut: match &shortcut {
            Some(Reactive::Static(s)) => Some(*s),
            _ => None,
        },
        // `Button::shortcut` resolves at mount (the keyboard platform is
        // the core's), so its prop is reactive: keep it as it is.
        resolved_shortcut: match shortcut {
            Some(Reactive::Dynamic(f)) => Some(f),
            _ => None,
        },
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

/// The theme's own fill and text for a destructive prominent button (a
/// design kit's). At high contrast the fill gives way until the text
/// reaches 7:1, as a kit's accent does.
fn destructive_fill(handle: &ThemeHandle, theme: &Theme) -> StateStyle {
    let mut style = theme.components.button.destructive;
    if let (None, Some(fill), Some(text)) =
        (theme.native_palette, style.background, style.foreground)
    {
        let high = theme.resolves_high(handle.increase_contrast());
        let resolve = |color: Color| theme.resolve_with(color, handle.appearance(), high);
        if let (true, ColorValue::Rgba(fill), ColorValue::Rgba(text)) =
            (high, resolve(fill), resolve(text))
        {
            style.background = Some(readable(fill, &[text], 7.1).into());
        }
    }
    style
}

/// In a dialog, Return on a focused destructive button does nothing: the
/// author made another action the default, or none, and Space presses it.
/// (On macOS no focused button takes Return.)
fn keeps_return() -> Rc<dyn Fn(Key, Modifiers) -> bool> {
    let focused_takes_return = crate::runtime::return_key() == ReturnKey::FocusedControl;
    Rc::new(move |key, modifiers| {
        focused_takes_return
            && key == Key::Enter
            && modifiers.is_empty()
            && crate::runtime::modal_focus::focus_is_in_modal()
    })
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
    let handle = theme.clone();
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
                    // A kit solves its danger colour to read on its control
                    // background, so the reverse reads too, at either
                    // contrast; the text on the accent need not. A platform
                    // preset keeps the platform's white.
                    if t.native_palette.is_none() {
                        style.rest.foreground = Some(ColorToken::ControlBackground.into());
                    }
                    style.rest = destructive_fill(&handle, t).or(style.rest);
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
    let shell = Shell {
        role: AccessibilityRole::Button,
        machine,
        common,
        name: Some(label),
        // A button without a handler is still pressable (and announced as
        // a button); pressing it does nothing.
        activate: Some(activate.unwrap_or_else(|| Rc::new(|| {}))),
        keys: destructive.then(keeps_return),
        drag: None,
    };
    let mut surface = shell
        .build(vec![text.into()], Some(&painter), true)
        // WS-1D2: Return and Escape reach a themed default or cancel
        // button as they reach a native one.
        .button_role(props.role);
    // Its shortcut clicks it as a native button's does
    // (`surface_key_equivalents`, checked at mount).
    let shortcut: Option<Rc<dyn Fn() -> Shortcut>> = match (props.resolved_shortcut, props.shortcut)
    {
        (Some(resolved), _) => Some(resolved),
        (None, Some(shortcut)) => {
            Some(Rc::new(move || crate::runtime::platform_shortcut(shortcut)))
        }
        (None, None) => None,
    };
    if let Some(shortcut) = shortcut {
        surface.el_mut().push_dyn_prop(
            Prop::KeyEquivalent(Shortcut::primary('a')),
            Rc::new(move || Prop::KeyEquivalent(shortcut())),
        );
    }
    let size = props.size;
    control_box(&mut surface, move |t| {
        // A link is as tall as its text.
        let height = (variant != ButtonStyle::Link).then(|| t.metrics.control_height(size));
        (height, t.components.button_style(variant).rest.padding)
    });
    surface.into()
}

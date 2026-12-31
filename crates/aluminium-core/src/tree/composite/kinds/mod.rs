//! The composite kinds for the controls, layout primitives and semantic
//! components that existed when the composite host landed (WS-3 Phase B).
//! Components added later declare their kind beside the component and list
//! it in [`crate::components::COMPOSITES`].

pub(crate) mod cells;
pub(crate) mod content;
pub(crate) mod controls;
pub(crate) mod layout;
pub(crate) mod shell;
pub(crate) mod views;

use super::{Composite, PropDefault, PropSpec, PropType};
use crate::protocol::{ControlSize, CursorKind, Figures, FontFamily, Key, Modifiers, Shortcut};
use crate::theme::Length;
use crate::view::View;

/// The control size names, for a `controlSize` prop.
pub(crate) const CONTROL_SIZES: &[&str] = &["Inherit", "Small", "Regular", "Large"];

/// The `controlSize` prop every sized control and container declares.
pub(crate) const CONTROL_SIZE: PropSpec = PropSpec::choice(
    "controlSize",
    CONTROL_SIZES,
    "Inherit",
    "The size class: inherited from the enclosing container by default.",
);

/// The `controlSize` prop, `None` for `Inherit`.
pub(crate) fn control_size(c: &Composite) -> Option<ControlSize> {
    size_named(&c.choice("controlSize"))
}

/// The size class called `name`, `None` for `Inherit`.
pub(crate) fn size_named(name: &str) -> Option<ControlSize> {
    match name {
        "Small" => Some(ControlSize::Small),
        "Regular" => Some(ControlSize::Regular),
        "Large" => Some(ControlSize::Large),
        _ => None,
    }
}

/// The enumeration prop `name` as one of `table`'s values (the first when
/// unset).
pub(crate) fn pick<T: Copy>(c: &Composite, name: &str, table: &[(&str, T)]) -> T {
    let chosen = c.choice(name);
    table
        .iter()
        .find(|(n, _)| *n == chosen)
        .unwrap_or(&table[0])
        .1
}

/// The views of slot `name`, in order.
pub(crate) fn children(c: &Composite, name: &str) -> Vec<View> {
    c.slot(name).iter().map(|child| child.view()).collect()
}

/// The first view in slot `name`, or an empty column.
pub(crate) fn first_view(c: &Composite, name: &str) -> View {
    match c.first(name) {
        Some(child) => child.view(),
        None => crate::view::Column::new().into(),
    }
}

/// The length prop `name`, if set.
pub(crate) fn length(c: &Composite, name: &str) -> Option<Length> {
    c.length(name)
}

/// The font of a control's text, and of a `Text`: each part over the theme's.
pub(crate) const FONT_SIZE: PropSpec = PropSpec::new(
    "fontSize",
    PropType::Number,
    PropDefault::Null,
    "The text's size in points, which no theme or control size changes (theirs when unset).",
);
pub(crate) const FONT_FAMILY: PropSpec = PropSpec::opt_text(
    "fontFamily",
    "The text's family alone: `system`, `mono`, `monoDigits`, or one the app registered (the theme's when unset).",
);
pub(crate) const FIGURES: PropSpec = PropSpec::new(
    "figures",
    PropType::Enum(&["Proportional", "Tabular"]),
    PropDefault::Null,
    "Digits as wide as each is, or all as wide as another (the theme's when unset).",
);

/// The pointer over a control.
pub(crate) const CURSOR: PropSpec = PropSpec::new(
    "cursor",
    PropType::Enum(&[
        "Default",
        "PointingHand",
        "Text",
        "Crosshair",
        "Move",
        "Grab",
        "Grabbing",
        "ResizeHorizontal",
        "ResizeVertical",
        "NotAllowed",
    ]),
    PropDefault::Null,
    "The pointer over it (the platform's when unset).",
);

/// The number prop `name`, if it is more than nothing.
pub(crate) fn positive(c: &Composite, name: &str) -> Option<f32> {
    let n = c.number(name) as f32;
    (n.is_finite() && n > 0.0).then_some(n)
}

/// The family called `name`: one of the platform's, or one of the app's.
pub(crate) fn font_family(name: &str) -> FontFamily {
    match name.replace('-', "").to_ascii_lowercase().as_str() {
        "system" => FontFamily::System,
        "mono" => FontFamily::Mono,
        "monodigits" => FontFamily::MonoDigits,
        _ => FontFamily::named(name),
    }
}

/// The `fontFamily` prop, if it names one.
pub(crate) fn family(c: &Composite) -> Option<FontFamily> {
    let name = c.opt_text("fontFamily")?;
    (!name.trim().is_empty()).then(|| font_family(&name))
}

/// The `figures` prop, if set.
pub(crate) fn figures(c: &Composite) -> Option<Figures> {
    match c.opt_text("figures")?.as_str() {
        "Proportional" => Some(Figures::Proportional),
        "Tabular" => Some(Figures::Tabular),
        _ => None,
    }
}

/// The `cursor` prop, if set.
pub(crate) fn cursor(c: &Composite) -> Option<CursorKind> {
    Some(match c.opt_text("cursor")?.as_str() {
        "Default" => CursorKind::Default,
        "PointingHand" => CursorKind::PointingHand,
        "Text" => CursorKind::Text,
        "Crosshair" => CursorKind::Crosshair,
        "Move" => CursorKind::Move,
        "Grab" => CursorKind::Grab,
        "Grabbing" => CursorKind::Grabbing,
        "ResizeHorizontal" => CursorKind::ResizeHorizontal,
        "ResizeVertical" => CursorKind::ResizeVertical,
        "NotAllowed" => CursorKind::NotAllowed,
        _ => return None,
    })
}

/// The shortcut `text` names: modifiers and one key joined with `+`, as
/// `primary+shift+k` or `ctrl+F5`. A key is a character or a [`Key`]'s name;
/// `Plus` is the character `+`, as is a second `+` (`primary++`). `None` for
/// anything else.
pub(crate) fn shortcut(text: &str) -> Option<Shortcut> {
    let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let mut name = parts.pop()?;
    if name.is_empty() && parts.last() == Some(&"") {
        parts.pop();
        name = "plus";
    }
    let mut modifiers = Modifiers::NONE;
    for part in parts {
        modifiers |= match part.to_ascii_lowercase().as_str() {
            "primary" => Modifiers::PRIMARY,
            "shift" => Modifiers::SHIFT,
            "ctrl" | "control" => Modifiers::CONTROL,
            "alt" | "option" => Modifiers::ALT,
            "meta" | "cmd" | "command" => Modifiers::META,
            _ => return None,
        };
    }
    const NAMED: &[(&str, Key)] = &[
        ("plus", Key::Character('+')),
        ("enter", Key::Enter),
        ("tab", Key::Tab),
        ("space", Key::Space),
        ("escape", Key::Escape),
        ("backspace", Key::Backspace),
        ("delete", Key::Delete),
        ("arrowleft", Key::ArrowLeft),
        ("arrowright", Key::ArrowRight),
        ("arrowup", Key::ArrowUp),
        ("arrowdown", Key::ArrowDown),
        ("home", Key::Home),
        ("end", Key::End),
        ("pageup", Key::PageUp),
        ("pagedown", Key::PageDown),
        ("insert", Key::Insert),
    ];
    let lower = name.to_lowercase();
    let mut chars = lower.chars();
    let key = match (chars.next(), chars.as_str()) {
        (Some(c), "") => Key::Character(c),
        (Some('f'), n) if n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => {
            Key::F(n.parse().ok()?)
        }
        _ => NAMED.iter().find(|(n, _)| *n == lower)?.1,
    };
    Some(Shortcut::new(key, modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_is_modifiers_and_one_key() {
        let is = |text, key, modifiers| {
            assert_eq!(
                shortcut(text),
                Some(Shortcut::new(key, modifiers)),
                "{text}"
            )
        };
        is("primary+K", Key::Character('k'), Modifiers::PRIMARY);
        is(
            "ctrl+shift+F5",
            Key::F(5),
            Modifiers::CONTROL | Modifiers::SHIFT,
        );
        is("f", Key::Character('f'), Modifiers::NONE);
        is("alt+Plus", Key::Character('+'), Modifiers::ALT);
        is("primary++", Key::Character('+'), Modifiers::PRIMARY);
        is("+", Key::Character('+'), Modifiers::NONE);
        is("meta+ArrowLeft", Key::ArrowLeft, Modifiers::META);
        for none in ["", "ctrl+", "+k", "hyper+k", "ctrl+F25", "ctrl+nope"] {
            assert_eq!(shortcut(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_family_is_the_platforms_or_one_by_its_name() {
        for (name, family) in [
            ("system", FontFamily::System),
            ("mono", FontFamily::Mono),
            ("monoDigits", FontFamily::MonoDigits),
            ("mono-digits", FontFamily::MonoDigits),
            ("Inter", FontFamily::named("Inter")),
            ("Mono Lisa", FontFamily::named("Mono Lisa")),
        ] {
            assert_eq!(font_family(name), family, "{name}");
        }
    }
}

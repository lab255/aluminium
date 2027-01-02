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
use crate::protocol::{ControlSize, CursorKind, Figures, FocusRingVisibility, FontFamily, WebKeys};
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

/// `focusRing`, of a kind that takes it.
pub(crate) const FOCUS_RING: &[(&str, FocusRingVisibility)] = &[
    ("Platform", FocusRingVisibility::Platform),
    ("Shown", FocusRingVisibility::Shown),
    ("Hidden", FocusRingVisibility::Hidden),
];

/// `keys` of a web view.
pub(crate) const WEB_KEYS: &[(&str, WebKeys)] = &[
    ("AppFirst", WebKeys::AppFirst),
    ("PageFirst", WebKeys::PageFirst),
];

/// The spec of `focusRing`; `doc` says what the ring is round.
pub(crate) const fn focus_ring_prop(doc: &'static str) -> PropSpec {
    PropSpec::choice(
        "focusRing",
        &["Platform", "Shown", "Hidden"],
        "Platform",
        doc,
    )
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

/// The family called `name`: one of the platform's, or one of the app's. In
/// double quotes it is always the app's, also one called as the platform's
/// are (`"Mono"`).
pub(crate) fn font_family(name: &str) -> FontFamily {
    let quoted = name.strip_prefix('"').and_then(|n| n.strip_suffix('"'));
    if let Some(name) = quoted.filter(|n| !n.trim().is_empty()) {
        return FontFamily::named(name);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_the_platforms_or_one_by_its_name() {
        for (name, family) in [
            ("system", FontFamily::System),
            ("mono", FontFamily::Mono),
            ("monoDigits", FontFamily::MonoDigits),
            ("mono-digits", FontFamily::MonoDigits),
            ("Inter", FontFamily::named("Inter")),
            ("Mono Lisa", FontFamily::named("Mono Lisa")),
            ("\"Mono\"", FontFamily::named("Mono")),
            ("\"\"", FontFamily::named("\"\"")),
            ("\"", FontFamily::named("\"")),
        ] {
            assert_eq!(font_family(name), family, "{name}");
        }
    }
}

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

use super::{Composite, PropSpec};
use crate::protocol::ControlSize;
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

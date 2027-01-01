//! Colours of the system's, by name, in what a widget is told: the kinds only
//! get concrete ones. Kept, and told again when the window or the system looks
//! different.

use std::mem::{discriminant, Discriminant};

use aluminium_core::protocol::{ColorValue, Prop, TableLook};
use aluminium_windows::line::View;

/// The props of a widget that name a colour, as the core gave them.
#[derive(Default)]
pub(super) struct Named(Vec<Prop>);

impl Named {
    /// Take note of `prop`, which takes the place of an earlier one. Whether it
    /// names a colour.
    pub(super) fn note(&mut self, prop: &Prop) -> bool {
        let of: Discriminant<Prop> = discriminant(prop);
        self.0.retain(|other| discriminant(other) != of);
        let names = (colors_in(&mut prop.clone()).iter())
            .any(|color| !matches!(color, ColorValue::Rgba(_)));
        if names {
            self.0.push(prop.clone());
        }
        names
    }

    pub(super) fn all(&self) -> Vec<Prop> {
        self.0.clone()
    }
}

/// `prop` with the colours that `view` has for those it names.
pub(super) fn resolved(mut prop: Prop, view: &View) -> Prop {
    for color in colors_in(&mut prop) {
        *color = ColorValue::Rgba(view.color(*color));
    }
    prop
}

fn colors_in(prop: &mut Prop) -> Vec<&mut ColorValue> {
    let one = match prop {
        Prop::Background(color) | Prop::BorderColor(color) | Prop::ImageTint(color) => Some(color),
        Prop::TextColor(color) | Prop::Fill(color) => color.as_mut(),
        Prop::Stroke(stroke) => stroke.as_mut().map(|stroke| &mut stroke.color),
        Prop::Shadow(shadow) => shadow.as_mut().map(|shadow| &mut shadow.color),
        Prop::TableLook(Some(look)) => return colors_of(look),
        _ => None,
    };
    one.into_iter().collect()
}

fn colors_of(look: &mut TableLook) -> Vec<&mut ColorValue> {
    let rows = [
        &mut look.header,
        &mut look.row,
        &mut look.hovered,
        &mut look.selected,
        &mut look.selected_unfocused,
        &mut look.disabled,
        &mut look.alternate,
    ];
    let rows = rows
        .into_iter()
        .flat_map(|row| [&mut row.background, &mut row.title, &mut row.detail]);
    rows.chain([&mut look.background, &mut look.separator, &mut look.border])
        .collect()
}

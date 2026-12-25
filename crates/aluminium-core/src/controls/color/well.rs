//! The well: the colour in a field's chrome, which opens the panel.

use super::super::dispatch::Common;
use super::super::field::FieldInvalid;
use super::super::shell::Shell;
use super::super::state::Painter;
use super::state::Picker;
use super::swatches;
use crate::protocol::{AccessibilityRole, Prop};
use crate::style::{Align, Dim, Edges, Style};
use crate::theme::{Length, Space, Theme};
use crate::view::{ElementBuilder, View};
use std::rc::Rc;

pub(super) fn build(p: &Rc<Picker>, common: Common) -> View {
    let size = p.size;
    let m = p.machine.clone();
    let invalid = crate::reactive::use_context::<FieldInvalid>();
    let painter = Painter {
        theme: p.theme.clone(),
        pick: Rc::new(move |t: &Theme| {
            let mut style = t.components.text_field;
            if invalid.as_ref().is_some_and(|invalid| (invalid.0)()) {
                let error = t.components.field_error;
                style.rest = error.or(style.rest);
                style.hover = error.or(style.hover);
                style.pressed = error.or(style.pressed);
            }
            style
        }),
        flags: Rc::new(move || m.flags(false)),
        cap: Some(Rc::new(move |t: &Theme| {
            t.metrics.control_height(size.get())
        })),
    };
    let act = p.clone();
    let shell = Shell {
        role: AccessibilityRole::ColorWell,
        machine: p.machine.clone(),
        common,
        // The app's, or that of a `Field` around it.
        name: None,
        activate: Some(Rc::new(move || act.open())),
        keys: None,
        drag: None,
    };
    let mut chip = swatches::chip(p, p.rgba).grow();
    if let Some(id) = p.id("chip") {
        chip = chip.test_id(id);
    }
    let mut surface = shell.build(vec![chip.into()], Some(&painter), true);
    let el = surface.el_mut();
    let spoken = p.spoken();
    el.push_dynamic(Prop::Text, move || spoken.get());
    el.interaction.shown_width = Some(p.width);
    el.style.align_items = Some(Align::Stretch);
    let theme = p.theme.clone();
    let given = el.style.width;
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        theme.with(|t| {
            let height = t.metrics.control_height(size.get());
            let inset = Length::Space(Space::Xxs, 1.0).resolve(t);
            style.padding = Edges::all(inset);
            style.min_height = Dim::Px(height);
            if given == Dim::Auto {
                style.width = Dim::Px(2.0 * height);
            }
        });
    }));
    surface.into()
}

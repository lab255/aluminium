//! The platform's own colour well, with the palette beside it.
//!
//! The picker's state ([`Picker`]) is the drawn one's; the well shows its
//! colour, and gives [`Picker::native_changed`] what the user chose in the
//! platform's panel.

use super::super::dispatch::Common;
use super::super::{resolve_tier_for, ControlKind, ControlNeeds, Tier};
use super::state::Picker;
use super::{swatches, ColorPickerProps, ColorPickerStyle};
use crate::protocol::{Capabilities, Prop, Rgba};
use crate::reactive::untrack;
use crate::style::{Align, Dim, Style};
use crate::theme::{ControlStyle, Space};
use crate::view::{
    Column, Dyn, Element, ElementBuilder, ElementKind, PartHandlers, PickerChanged, PickerHandlers,
    Reactive, Row, View, ViewNode,
};
use std::rc::Rc;

/// Whether a native well on a backend with `caps` does all `props` ask for:
/// the table of `WAVE6.md` §5.3. Whether the app or its theme wants a drawn
/// one is [`tier`]'s.
pub(super) fn can_show(props: &ColorPickerProps, caps: &Capabilities) -> bool {
    let well = matches!(
        props.style,
        ColorPickerStyle::Automatic | ColorPickerStyle::Well
    );
    // The platform's panel has the fields it has, and its own Escape.
    well && caps.color_well && !is_set(&props.hex_field) && !is_set(&props.escape)
}

fn is_set<T>(option: &Reactive<Option<T>>) -> bool {
    match option {
        Reactive::Static(value) => value.is_some(),
        // An ops client's, which says whether it is set.
        Reactive::Dynamic(f) => untrack(|| f()).is_some(),
    }
}

/// The tier of a picker a native well could show.
pub(super) fn tier(
    explicit: Option<ControlStyle>,
    theme: ControlStyle,
    caps: &Capabilities,
) -> Tier {
    let needs = ControlNeeds::default();
    resolve_tier_for(ControlKind::ColorPicker, needs, explicit, theme, caps)
}

/// The well, alone or, for a picker that can have a palette, in a row with
/// its swatches.
pub(super) fn build(p: &Rc<Picker>, palette: bool, mut common: Common) -> View {
    let mut el = Element::new(ElementKind::ColorWell);
    if let Some(label) = common.a11y_label.take() {
        el.push_reactive(label, Prop::AccessibilityLabel);
    }
    let style = std::mem::take(&mut common.style);
    common.apply_props(&mut el);
    el.interaction.shown_width = Some(p.width);
    let q = p.clone();
    el.push_dyn_prop(
        Prop::WellColor(Rgba::rgb(0, 0, 0)),
        Rc::new(move || Prop::WellColor(q.native_color())),
    );
    let alpha = p.alpha;
    el.push_dynamic(Prop::WellAlpha, move || alpha.get());
    let q = p.clone();
    el.push_dynamic(Prop::WellUpdate, move || q.update_now());
    let q = p.clone();
    el.push_dynamic(Prop::Enabled, move || q.machine.is_enabled());
    let size = p.size;
    el.push_dynamic(Prop::ControlSize, move || size.get());
    let spoken = p.spoken();
    el.push_dynamic(Prop::Text, move || spoken.get());
    let q = p.clone();
    el.handlers.part = Some(Rc::new(PartHandlers::Picker(PickerHandlers {
        model: p.model(),
        changed: PickerChanged::Color(Rc::new(move |color, committed| {
            q.native_changed(color, committed);
        })),
    })));
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.control_size = size.get();
    }));
    if !palette {
        el.style = style;
        return element(el);
    }
    let hidden = el.interaction.hidden.take();
    let q = p.clone();
    let swatches = Dyn::new(move || {
        if q.palette.with(Vec::is_empty) {
            return Column::new().into();
        }
        // The empty column has the gap before the swatches go with them.
        Row::new()
            .gap(Space::Related)
            .align(Align::Center)
            .child(Column::new())
            .child(beside(&q))
            .into()
    });
    let mut row = Row::new()
        .align(Align::Center)
        .child(element(el))
        .child(swatches);
    let outer = row.el_mut();
    let align = outer.style.align_items;
    outer.style = style;
    outer.style.align_items = align;
    outer.interaction.hidden = hidden;
    row.into()
}

/// The palette, as wide as its swatches or the room there is.
fn beside(p: &Rc<Picker>) -> View {
    let mut view = swatches::palette(p, false);
    if let ViewNode::Element(el) = &mut view.node {
        let q = p.clone();
        el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            style.width = Dim::Px(swatches::width(&q));
            style.max_width = Dim::Percent(100.0);
        }));
    }
    view
}

fn element(el: Element) -> View {
    View {
        place: None,
        node: ViewNode::Element(Box::new(el)),
    }
}

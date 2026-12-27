//! The themed select: a drawn face that opens the platform's own menu.

use super::button::label_text;
use super::dispatch::{reader, take_value, Common};
use super::glyphs;
use super::indicator::{glyph, items_prop, selected_prop, Choice, ChoiceEvents};
use super::shell::{control_box, Shell};
use super::state::{Machine, Model, Painter};
use crate::protocol::{AccessibilityRole, ControlSize, Prop};
use crate::style::Align;
use crate::theme::{use_theme, Space, Theme};
use crate::view::presentation::{AskedMenu, ContextMenuSource, MenuKind};
use crate::view::{Element, Menu, MenuItem, Reactive, Row, Text, View};
use std::rc::Rc;

/// A themed select's props.
#[non_exhaustive]
pub struct SelectProps {
    pub items: Reactive<Vec<String>>,
    /// The selected index, clamped to the items.
    pub selected: Reactive<usize>,
    pub size: ControlSize,
    pub enabled: Reactive<bool>,
}

/// A themed select from a [`Select`](crate::view::Select) builder's
/// element.
pub(super) fn from_element(mut el: Element) -> View {
    let common = Common::take(&mut el);
    let props = SelectProps {
        items: items_prop(&mut el),
        selected: selected_prop(&mut el),
        size: common.style.control_size,
        enabled: take_value(&mut el, Prop::Enabled(true), |p| match p {
            Prop::Enabled(v) => Some(v),
            _ => None,
        })
        .unwrap_or(Reactive::Static(true)),
    };
    let client = common.interaction.client.map(Model::Client);
    let model = client.or_else(|| el.handlers.chooses());
    let events = ChoiceEvents::take(&mut el);
    build(props, events, common, model)
}

fn build(
    props: SelectProps,
    events: ChoiceEvents,
    mut common: Common,
    model: Option<Model>,
) -> View {
    let theme = use_theme();
    let enabled = reader(props.enabled);
    let machine = Machine::new(enabled);
    let gate = machine.enabled.clone();
    let choice = Choice::new(props.items, props.selected, events);
    let m = machine.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.select),
        flags: Rc::new(move || m.flags(false)),
        cap: super::state::control_cap(props.size),
    };
    let title = {
        let choice = choice.clone();
        let p = painter.clone();
        label_text(
            Text::dynamic(move || {
                let items = (choice.items)();
                items.get(choice.current()).cloned().unwrap_or_default()
            }),
            props.size,
            &common.style,
        )
        .dynamic_color(move || p.foreground())
        .a11y_hidden(true)
        .grow()
    };
    let chevron = glyph(glyphs::chevron_down(), |t| t.type_scale.body.size, &painter);

    // Pressing the face opens the platform's menu under it, with the
    // selected item checked.
    let handle = common
        .interaction
        .focus_handle
        .get_or_insert_with(crate::view::FocusHandle::new)
        .clone();
    let open_choice = choice.clone();
    let source = {
        let choice = open_choice;
        // The section's gate as well as its own (review r1 #2).
        let enabled = gate;
        ContextMenuSource {
            build: Rc::new(move |open| {
                // An open menu goes on with a control that chooses for the
                // same model, and is not disabled now.
                if let Some(open) = open {
                    let same = model.is_some() && open.downcast_ref() == Some(&model);
                    if !same || !crate::reactive::untrack(|| enabled()) {
                        return AskedMenu::none();
                    }
                }
                let items = (choice.items)();
                let current = choice.current();
                let mut menu = Menu::new("");
                for (index, item) in items.into_iter().enumerate() {
                    let pick = choice.clone();
                    let enabled = enabled.clone();
                    let chosen = item.clone();
                    // The menu shows the items as they were when it opened:
                    // a choice counts only if the control is still enabled
                    // and the item is still there, at the same place.
                    let commit = move || {
                        let valid = crate::reactive::untrack(|| {
                            enabled() && (pick.items)().get(index) == Some(&chosen)
                        });
                        if valid {
                            pick.pick(index);
                        }
                    };
                    menu = menu.item(MenuItem::new(item, commit).checked(index == current));
                }
                AskedMenu {
                    menu,
                    subject: Rc::new(model),
                    holds: None,
                }
            }),
            // An open menu goes with this build of the control, unless the
            // one that takes over the widget is of the same model and items.
            owner: crate::reactive::current_scope(),
            mounted: None,
        }
    };
    let own_menu = source.clone();
    let open = Rc::new(move || {
        let Some(widget) = handle.widget() else {
            return;
        };
        let y = super::frame_of(widget).map_or(0.0, |f| f.height);
        let source = source.clone();
        if let Some(Some(handle)) = crate::runtime::with_current_host(|host, _, handle| {
            host.widget_window(widget).map(|_| handle)
        }) {
            let kind = MenuKind::Select;
            crate::view::presentation::context_menu_requested(
                &handle, widget, kind, source, 0.0, y,
            );
        }
    });
    let shell = Shell {
        role: AccessibilityRole::PopUpButton,
        machine,
        common,
        name: None,
        activate: Some(open),
        keys: Some(choice.keys()),
        drag: None,
    };
    let row = Row::new()
        .gap(Space::Related)
        .align(Align::Center)
        .child(title)
        .child(chevron);
    let mut surface = shell.build(vec![row.into()], Some(&painter), true);
    choice.expose(crate::view::ElementBuilder::el_mut(&mut surface));
    crate::view::ElementBuilder::el_mut(&mut surface)
        .handlers
        .part = Some(Rc::new(crate::view::PartHandlers::Menu(own_menu)));
    {
        let style = &mut crate::view::ElementBuilder::el_mut(&mut surface).style;
        style.align_items = Some(Align::Stretch);
    }
    let size = props.size;
    control_box(&mut surface, move |t| {
        (
            Some(t.metrics.control_height(size)),
            t.components.select.rest.padding,
        )
    });
    surface.into()
}

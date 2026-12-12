//! Controlled controls: an app that rejects a user's change by writing the
//! old value back must be heard, in the builders and for ops clients.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::{Event, Mutation, Prop, WidgetKind, WindowId};
use crate::runtime::tree::{EventMask, NodeId, NodeKind, Op, Ui, WindowOptions};

/// A checkbox, slider and select bound to signals whose handlers refuse
/// every change.
fn locked() -> App {
    App::new().window(Window::new("locked", || {
        let on = signal(false);
        let level = signal(0.25);
        let pick = signal(0usize);
        Column::new()
            .child(
                Checkbox::new("locked")
                    .bind(on)
                    .on_toggle(move |_| on.set(false)),
            )
            .child(
                Slider::new(0.0, 1.0)
                    .bind(level)
                    .on_change(move |_| level.set(0.25)),
            )
            .child(
                Select::new(["a", "b", "c"])
                    .bind(pick)
                    .on_select(move |_| pick.set(0)),
            )
            .into()
    }))
}

#[test]
fn a_builder_handler_can_revert_a_toggle_a_value_and_a_selection() {
    let mut ui = HeadlessUi::new(locked());
    ui.toggle("locked");
    let checkbox = ui.only(WidgetKind::Checkbox);
    assert!(
        !ui.widget(checkbox).checked,
        "the revert reached the widget"
    );

    let slider = ui.only(WidgetKind::Slider);
    ui.set_slider(slider, 0.75);
    assert_eq!(ui.widget(slider).value, 0.25);

    let select = ui.only(WidgetKind::Select);
    ui.select(select, 2);
    assert_eq!(ui.widget(select).selected, 0);
}

#[test]
fn an_ops_client_can_revert_a_toggle() {
    let mut ui = Ui::new();
    let id = NodeId(1);
    ui.apply(&[
        Op::CreateNode {
            id,
            kind: NodeKind::Checkbox,
        },
        Op::SetProp {
            id,
            prop: Prop::Checked(false),
        },
        Op::Listen {
            id,
            events: EventMask::TOGGLED,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new(""),
            root: id,
        },
    ])
    .unwrap();
    ui.take_mutations();
    let widget = ui.widget(id).unwrap();
    assert_eq!(
        ui.handle_event(Event::Toggled {
            id: widget,
            value: true
        })
        .len(),
        1
    );
    ui.apply(&[Op::SetProp {
        id,
        prop: Prop::Checked(false),
    }])
    .unwrap();
    assert_eq!(
        ui.take_mutations(),
        [Mutation::SetProp {
            id: widget,
            prop: Prop::Checked(false)
        }]
    );
}

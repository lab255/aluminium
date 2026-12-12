//! How a composition ends: a commit beats a held programmatic write, a
//! cancel applies it (the coordinator's IME rule), for bound builder
//! inputs and for ops clients.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::{Event, Mutation, Prop, TextEdit, WidgetKind, WindowId};
use crate::runtime::tree::{
    AppEvent, EventMask, NodeEventKind, NodeId, NodeKind, Op, Ui, WindowOptions,
};

/// The AppKit sequence from WS-4B: a bound input, marked-text reports, a
/// programmatic write while composing, then a cancel. The cancel's restored
/// text is not a user edit: the model keeps the programmatic value and the
/// widget shows it.
#[test]
fn a_cancelled_composition_applies_the_held_write_to_a_bound_input() {
    let model = signal(String::from("before"));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("ime", move || {
        TextInput::new().bind(model).into()
    })));
    let input = ui.only(WidgetKind::TextInput);
    ui.compose_text(input, "beforek");
    ui.compose_text(input, "beforeか");
    model.set("programmatic".into());
    ui.flush();
    assert_eq!(ui.widget(input).text, "beforeか", "held while composing");
    ui.cancel_composition(input);
    assert_eq!(model.get(), "programmatic");
    assert_eq!(ui.widget(input).text, "programmatic");
}

/// The same input, committed instead: the commit is the user's and wins.
#[test]
fn a_committed_composition_beats_a_held_write_to_a_bound_input() {
    let model = signal(String::from("before"));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("ime", move || {
        TextInput::new().bind(model).into()
    })));
    let input = ui.only(WidgetKind::TextInput);
    ui.compose_text(input, "beforek");
    model.set("programmatic".into());
    ui.flush();
    ui.commit_text(input, "beforeか");
    assert_eq!(model.get(), "beforeか");
    assert_eq!(ui.widget(input).text, "beforeか");
}

/// A cancel with nothing held restores the model too.
#[test]
fn a_cancelled_composition_with_nothing_held_restores_a_bound_input() {
    let model = signal(String::from("before"));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("ime", move || {
        TextInput::new().bind(model).into()
    })));
    let input = ui.only(WidgetKind::TextInput);
    ui.compose_text(input, "beforek");
    assert_eq!(model.get(), "beforek", "bindings see provisional text");
    ui.cancel_composition(input);
    assert_eq!(model.get(), "before");
    assert_eq!(ui.widget(input).text, "before");
}

fn ops_input() -> (Ui, crate::WidgetId) {
    let id = NodeId(1);
    let mut ui = Ui::new();
    ui.apply(&[
        Op::CreateNode {
            id,
            kind: NodeKind::TextInput,
        },
        Op::Listen {
            id,
            events: EventMask::TEXT,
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
    (ui, widget)
}

fn text(widget: crate::WidgetId, s: &str) -> Mutation {
    Mutation::SetProp {
        id: widget,
        prop: Prop::Text(s.into()),
    }
}

/// Astra's two cases for an ops client, with the end of the composition
/// stated by the backend: a cancel applies the held write; a commit (even
/// one where the backend discarded a write) beats it.
#[test]
fn an_ops_clients_held_write_follows_how_the_composition_ended() {
    for (end, expected) in [
        (
            TextEdit::new(crate::WidgetId(0), "").cancelled(true),
            Some("held"),
        ),
        (
            TextEdit::new(crate::WidgetId(0), "committed").discarded_text(true),
            None,
        ),
    ] {
        let (mut ui, widget) = ops_input();
        ui.handle_event(Event::TextEdited(
            TextEdit::new(widget, "k").composing(true),
        ));
        ui.apply(&[Op::SetText {
            id: NodeId(1),
            text: "held".into(),
            seq: 1,
        }])
        .unwrap();
        assert!(ui.take_mutations().is_empty());
        let end = TextEdit { id: widget, ..end };
        let cancelled = end.cancelled;
        let events = ui.handle_event(Event::TextEdited(end));
        assert_eq!(
            ui.take_mutations(),
            expected
                .map(|s| text(widget, s))
                .into_iter()
                .collect::<Vec<_>>()
        );
        if cancelled {
            assert!(
                events.is_empty(),
                "a cancel's restored text is no user edit"
            );
        } else {
            assert!(matches!(
                events[..],
                [AppEvent::Node {
                    seq: 2,
                    kind: NodeEventKind::TextChanged { .. },
                    ..
                }]
            ));
        }
    }
}

/// Astra's backend case: a write the backend held (and discarded) cannot
/// overwrite the user's commit.
#[test]
fn a_backend_held_write_cannot_overwrite_an_ime_commit() {
    let (mut ui, widget) = ops_input();
    ui.apply(&[Op::SetText {
        id: NodeId(1),
        seq: 0,
        text: "old".into(),
    }])
    .unwrap();
    assert!(!ui.take_mutations().is_empty());
    ui.handle_event(Event::TextEdited(
        TextEdit::new(widget, "k").composing(true),
    ));
    ui.handle_event(Event::TextEdited(
        TextEdit::new(widget, "か").discarded_text(true),
    ));
    assert_eq!(ui.take_mutations(), []);
    // A cancel instead applies the discarded write.
    let (mut ui, widget) = ops_input();
    ui.apply(&[Op::SetText {
        id: NodeId(1),
        seq: 0,
        text: "old".into(),
    }])
    .unwrap();
    ui.take_mutations();
    ui.handle_event(Event::TextEdited(
        TextEdit::new(widget, "k").composing(true),
    ));
    ui.handle_event(Event::TextEdited(
        TextEdit::new(widget, "")
            .discarded_text(true)
            .cancelled(true),
    ));
    assert_eq!(ui.take_mutations(), [text(widget, "old")]);
}

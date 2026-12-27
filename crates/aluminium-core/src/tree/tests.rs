//! Tests of the tree-ops layer, driven only by ops and backend events.

use super::*;
use crate::protocol::{NativeParent, Rect, TextEdit, WidgetKind};

const ROOT: NodeId = NodeId(1);
const LABEL: NodeId = NodeId(2);
const BUTTON: NodeId = NodeId(3);
const W: WindowId = WindowId(1);

fn text(s: &str) -> Prop {
    Prop::Text(s.into())
}

/// The counter, as an ops-only client with no closures: a label and a
/// button in a column, in a window.
fn counter() -> (Ui, Vec<Mutation>) {
    let mut ui = Ui::new();
    ui.apply(&[
        Op::CreateNode {
            id: ROOT,
            kind: NodeKind::Column,
        },
        Op::CreateNode {
            id: LABEL,
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id: LABEL,
            prop: text("0"),
        },
        Op::CreateNode {
            id: BUTTON,
            kind: NodeKind::Button,
        },
        Op::SetProp {
            id: BUTTON,
            prop: text("+1"),
        },
        Op::Listen {
            id: BUTTON,
            events: EventMask::CLICKED,
        },
        Op::InsertChild {
            parent: ROOT,
            child: LABEL,
            before: None,
        },
        Op::InsertChild {
            parent: ROOT,
            child: BUTTON,
            before: None,
        },
        Op::OpenWindow {
            window: W,
            options: WindowOptions::new("Counter"),
            root: ROOT,
        },
    ])
    .unwrap();
    let batch = ui.take_mutations();
    (ui, batch)
}

fn creates(batch: &[Mutation]) -> Vec<(WidgetKind, Vec<Prop>, Option<WidgetId>)> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Create {
                kind,
                props,
                before,
                ..
            } => Some((*kind, props.clone(), *before)),
            _ => None,
        })
        .collect()
}

fn frame(batch: &[Mutation], id: WidgetId) -> Option<Rect> {
    batch.iter().rev().find_map(|m| match m {
        Mutation::SetFrame { id: i, frame } if *i == id => Some(*frame),
        _ => None,
    })
}

#[test]
fn an_ops_only_client_builds_the_counter_and_updates_it_on_click() {
    let (mut ui, batch) = counter();
    assert!(matches!(batch[0], Mutation::CreateWindow { window: W, .. }));
    assert_eq!(
        creates(&batch),
        [
            (WidgetKind::Label, vec![text("0")], None),
            (WidgetKind::Button, vec![text("+1")], None),
        ]
    );
    let (label, button) = (ui.widget(LABEL).unwrap(), ui.widget(BUTTON).unwrap());
    let (l, b) = (
        frame(&batch, label).unwrap(),
        frame(&batch, button).unwrap(),
    );
    assert!(l.height > 0.0 && b.y >= l.y + l.height, "{l:?} {b:?}");

    // A click on the label's widget is not listened to.
    assert!(ui.handle_event(Event::Clicked { id: label }).is_empty());
    let events = ui.handle_event(Event::Clicked { id: button });
    assert_eq!(
        events,
        [AppEvent::Node {
            id: BUTTON,
            seq: 0,
            subject: 0,
            kind: NodeEventKind::Clicked
        }]
    );
    ui.apply(&[Op::SetProp {
        id: LABEL,
        prop: text("1"),
    }])
    .unwrap();
    let batch = ui.take_mutations();
    assert_eq!(
        batch[0],
        Mutation::SetProp {
            id: label,
            prop: text("1")
        }
    );
    // An unchanged value costs nothing.
    ui.apply(&[Op::SetProp {
        id: LABEL,
        prop: text("1"),
    }])
    .unwrap();
    assert!(ui.take_mutations().is_empty());
}

#[test]
fn bad_ops_are_errors_and_change_nothing() {
    let (mut ui, _) = counter();
    let n = |id| NodeId(id);
    let cases: Vec<(Op, OpError)> = vec![
        (
            Op::SetProp {
                id: n(99),
                prop: text("x"),
            },
            OpError::UnknownNode(n(99)),
        ),
        (
            Op::CreateNode {
                id: LABEL,
                kind: NodeKind::Label,
            },
            OpError::DuplicateNode(LABEL),
        ),
        (
            Op::CreateNode {
                id: n(NodeId::RESERVED + 5),
                kind: NodeKind::Label,
            },
            OpError::ReservedId(n(NodeId::RESERVED + 5)),
        ),
        (
            Op::InsertChild {
                parent: LABEL,
                child: ROOT,
                before: None,
            },
            OpError::CannotInsert {
                parent: LABEL,
                child: ROOT,
            },
        ),
        (
            Op::InsertChild {
                parent: ROOT,
                child: ROOT,
                before: None,
            },
            OpError::CannotInsert {
                parent: ROOT,
                child: ROOT,
            },
        ),
        (Op::RemoveNode { id: ROOT }, OpError::IsWindowRoot(ROOT)),
        (
            Op::OpenWindow {
                window: WindowId(2),
                options: WindowOptions::new("x"),
                root: LABEL,
            },
            OpError::RootNotDetached(LABEL),
        ),
        (
            Op::OpenWindow {
                window: W,
                options: WindowOptions::new("x"),
                root: LABEL,
            },
            OpError::DuplicateWindow(W),
        ),
        (
            Op::CloseWindow {
                window: WindowId(7),
            },
            OpError::UnknownWindow(WindowId(7)),
        ),
        (
            Op::StartTimer {
                id: 1,
                ms: 0,
                repeat: true,
            },
            OpError::ZeroDuration,
        ),
    ];
    for (op, error) in cases {
        assert_eq!(ui.apply(std::slice::from_ref(&op)), Err(error), "{op:?}");
        assert!(ui.take_mutations().is_empty(), "{op:?} changed something");
    }
    // A cycle through a detached subtree.
    ui.apply(&[
        Op::CreateNode {
            id: n(10),
            kind: NodeKind::Column,
        },
        Op::CreateNode {
            id: n(11),
            kind: NodeKind::Column,
        },
        Op::InsertChild {
            parent: n(10),
            child: n(11),
            before: None,
        },
    ])
    .unwrap();
    assert_eq!(
        ui.apply(&[Op::InsertChild {
            parent: n(11),
            child: n(10),
            before: None
        }]),
        Err(OpError::CannotInsert {
            parent: n(11),
            child: n(10)
        })
    );
    // `before` must be a child of the parent.
    assert_eq!(
        ui.apply(&[Op::InsertChild {
            parent: ROOT,
            child: n(10),
            before: Some(n(11))
        }]),
        Err(OpError::NotAChild {
            parent: ROOT,
            child: n(11)
        })
    );
    // Removed ids are retired.
    ui.apply(&[Op::RemoveNode { id: LABEL }]).unwrap();
    assert_eq!(
        ui.apply(&[Op::CreateNode {
            id: LABEL,
            kind: NodeKind::Label
        }]),
        Err(OpError::DuplicateNode(LABEL))
    );
    // A batch stops at its first failing op; earlier ops stay applied.
    let result = ui.apply(&[
        Op::CreateNode {
            id: n(20),
            kind: NodeKind::Label,
        },
        Op::RemoveNode { id: n(21) },
        Op::CreateNode {
            id: n(22),
            kind: NodeKind::Label,
        },
    ]);
    assert_eq!(result, Err(OpError::UnknownNode(n(21))));
    assert!(ui.apply(&[Op::RemoveNode { id: n(20) }]).is_ok());
    assert_eq!(
        ui.apply(&[Op::RemoveNode { id: n(22) }]),
        Err(OpError::UnknownNode(n(22)))
    );
}

#[test]
fn a_detached_subtree_is_created_in_document_order_when_attached() {
    let (mut ui, _) = counter();
    let n = |id| NodeId(id);
    // A surface holding a row of two labels, configured while detached.
    ui.apply(&[
        Op::CreateNode {
            id: n(10),
            kind: NodeKind::Surface,
        },
        Op::CreateNode {
            id: n(11),
            kind: NodeKind::Row,
        },
        Op::CreateNode {
            id: n(12),
            kind: NodeKind::Label,
        },
        Op::CreateNode {
            id: n(13),
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id: n(13),
            prop: text("b"),
        },
        Op::InsertChild {
            parent: n(11),
            child: n(13),
            before: None,
        },
        Op::InsertChild {
            parent: n(11),
            child: n(12),
            before: Some(n(13)),
        },
        Op::SetProp {
            id: n(12),
            prop: text("a"),
        },
        Op::InsertChild {
            parent: n(10),
            child: n(11),
            before: None,
        },
    ])
    .unwrap();
    assert!(
        ui.take_mutations().is_empty(),
        "nothing native while detached"
    );
    assert_eq!(ui.widget(n(12)), None);
    // Attach before the button.
    ui.apply(&[Op::InsertChild {
        parent: ROOT,
        child: n(10),
        before: Some(BUTTON),
    }])
    .unwrap();
    let batch = ui.take_mutations();
    let surface = ui.widget(n(10)).unwrap();
    let button = ui.widget(BUTTON).unwrap();
    let created: Vec<_> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Create {
                id,
                parent,
                props,
                before,
                ..
            } => Some((*id, *parent, props.clone(), *before)),
            _ => None,
        })
        .collect();
    let (a, b) = (ui.widget(n(12)).unwrap(), ui.widget(n(13)).unwrap());
    assert_eq!(
        created,
        [
            (surface, NativeParent::Window(W), vec![], Some(button)),
            (
                a,
                NativeParent::SurfaceContent(surface),
                vec![text("a")],
                None
            ),
            (
                b,
                NativeParent::SurfaceContent(surface),
                vec![text("b")],
                None
            ),
        ]
    );
    for id in [surface, a, b] {
        assert!(frame(&batch, id).is_some(), "every Create gets a frame");
    }
    assert!(frame(&batch, a).unwrap().x < frame(&batch, b).unwrap().x);
}

#[test]
fn moving_a_child_reorders_its_widgets_and_removing_destroys_leaf_first() {
    let (mut ui, _) = counter();
    let (label, button) = (ui.widget(LABEL).unwrap(), ui.widget(BUTTON).unwrap());
    // Move the label after the button.
    ui.apply(&[Op::InsertChild {
        parent: ROOT,
        child: LABEL,
        before: None,
    }])
    .unwrap();
    let batch = ui.take_mutations();
    assert_eq!(
        batch[0],
        Mutation::Reorder {
            id: label,
            before: None
        }
    );
    assert!(frame(&batch, label).unwrap().y > frame(&batch, button).unwrap().y);
    assert_eq!(
        ui.tree.document_order(),
        [(NativeParent::Window(W), vec![button, label])]
    );
    // Moving it before itself, or where it already is, does nothing.
    ui.apply(&[
        Op::InsertChild {
            parent: ROOT,
            child: LABEL,
            before: Some(LABEL),
        },
        Op::InsertChild {
            parent: ROOT,
            child: BUTTON,
            before: Some(LABEL),
        },
    ])
    .unwrap();
    assert!(ui.take_mutations().is_empty());
    // Closing the window destroys its widgets, then the window.
    ui.apply(&[Op::CloseWindow { window: W }]).unwrap();
    let batch = ui.take_mutations();
    assert_eq!(
        batch,
        [
            Mutation::Destroy { id: button },
            Mutation::Destroy { id: label },
            Mutation::CloseWindow { window: W },
        ]
    );
    assert_eq!(ui.widget(LABEL), None);
}

#[test]
fn a_text_write_carrying_a_stale_seq_is_dropped() {
    let mut ui = Ui::new();
    let input = NodeId(2);
    ui.apply(&[
        Op::CreateNode {
            id: ROOT,
            kind: NodeKind::Column,
        },
        Op::CreateNode {
            id: input,
            kind: NodeKind::TextInput,
        },
        Op::Listen {
            id: input,
            events: EventMask::TEXT,
        },
        Op::InsertChild {
            parent: ROOT,
            child: input,
            before: None,
        },
        Op::OpenWindow {
            window: W,
            options: WindowOptions::new("t"),
            root: ROOT,
        },
    ])
    .unwrap();
    ui.take_mutations();
    let widget = ui.widget(input).unwrap();
    let edit = |ui: &mut Ui, s: &str| ui.handle_event(Event::TextEdited(TextEdit::new(widget, s)));
    let seq_of = |events: &[AppEvent]| match events {
        [AppEvent::Node { seq, .. }] => *seq,
        other => panic!("{other:?}"),
    };
    // The user types "a", then "ab"; the client answers the first edit
    // (an upper-casing controlled input) after the second has happened.
    let first = seq_of(&edit(&mut ui, "a"));
    let second = seq_of(&edit(&mut ui, "ab"));
    assert_eq!((first, second), (1, 2));
    ui.apply(&[Op::SetText {
        id: input,
        text: "A".into(),
        seq: first,
    }])
    .unwrap();
    assert!(
        ui.take_mutations().is_empty(),
        "a write answering a superseded edit must not clobber the user's text"
    );
    // The answer to the latest edit goes through.
    ui.apply(&[Op::SetText {
        id: input,
        text: "AB".into(),
        seq: second,
    }])
    .unwrap();
    assert_eq!(
        ui.take_mutations(),
        [Mutation::SetProp {
            id: widget,
            prop: text("AB")
        }]
    );
    // And an echo of what the input already shows is suppressed.
    edit(&mut ui, "ABc");
    ui.apply(&[Op::SetText {
        id: input,
        text: "ABc".into(),
        seq: 3,
    }])
    .unwrap();
    assert!(ui.take_mutations().is_empty());
}

#[test]
fn timers_repeat_or_fire_once() {
    let mut ui = Ui::new();
    ui.apply(&[
        Op::StartTimer {
            id: 7,
            ms: 10,
            repeat: true,
        },
        Op::StartTimer {
            id: 8,
            ms: 10,
            repeat: false,
        },
    ])
    .unwrap();
    assert_eq!(
        ui.apply(&[Op::StartTimer {
            id: 7,
            ms: 5,
            repeat: true
        }]),
        Err(OpError::DuplicateTimer(7))
    );
    let started: Vec<u64> = ui
        .take_mutations()
        .iter()
        .filter_map(|m| match m {
            Mutation::StartTimer { id, ms: 10 } => Some(*id),
            _ => None,
        })
        .collect();
    let [repeating, once] = started[..] else {
        panic!("{started:?}")
    };
    assert_eq!(
        ui.handle_event(Event::Tick { id: once }),
        [AppEvent::Timer { id: 8 }]
    );
    assert_eq!(ui.take_mutations(), [Mutation::StopTimer { id: once }]);
    assert!(ui.handle_event(Event::Tick { id: once }).is_empty());
    for _ in 0..2 {
        assert_eq!(
            ui.handle_event(Event::Tick { id: repeating }),
            [AppEvent::Timer { id: 7 }]
        );
    }
    ui.apply(&[Op::StopTimer { id: 7 }]).unwrap();
    assert_eq!(ui.take_mutations(), [Mutation::StopTimer { id: repeating }]);
}

#[test]
fn window_events_reach_the_client_and_a_close_request_waits_for_it() {
    let (mut ui, _) = counter();
    assert_eq!(
        ui.handle_event(Event::WindowCloseRequested { window: W }),
        [AppEvent::Window {
            window: W,
            kind: WindowEventKind::CloseRequested
        }]
    );
    assert!(ui.take_mutations().is_empty(), "the window stays open");
    let resized = ui.handle_event(Event::WindowResized {
        window: W,
        width: 600.0,
        height: 400.0,
    });
    assert_eq!(
        resized,
        [AppEvent::Window {
            window: W,
            kind: WindowEventKind::Resized {
                width: 600.0,
                height: 400.0
            }
        }]
    );
    let button = ui.widget(BUTTON).unwrap();
    let batch = ui.take_mutations();
    assert_eq!(frame(&batch, button).map(|f| f.width), Some(600.0));
}

#[test]
fn hidden_nodes_leave_layout_and_keep_their_widgets() {
    let (mut ui, _) = counter();
    let (label, button) = (ui.widget(LABEL).unwrap(), ui.widget(BUTTON).unwrap());
    ui.apply(&[Op::SetProp {
        id: LABEL,
        prop: Prop::Hidden(true),
    }])
    .unwrap();
    let batch = ui.take_mutations();
    assert!(batch.contains(&Mutation::SetProp {
        id: label,
        prop: Prop::Hidden(true)
    }));
    assert_eq!(frame(&batch, button).map(|f| f.y), Some(0.0));
    assert!(!batch.iter().any(|m| matches!(m, Mutation::Destroy { .. })));
}

/// The ops layer never panics: random batches of valid and invalid ops,
/// interleaved with backend events for live and dead widgets, only ever
/// fail with `OpError`, and every live widget keeps exactly one place in
/// document order.
#[test]
fn random_op_batches_never_panic() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }
    const KINDS: [NodeKind; 8] = [
        NodeKind::Column,
        NodeKind::Row,
        NodeKind::Label,
        NodeKind::Button,
        NodeKind::TextInput,
        NodeKind::Scroll,
        NodeKind::Surface,
        NodeKind::Select,
    ];
    for seed in 1..=200u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut ui = Ui::new();
        let mut errors = 0;
        for _ in 0..60 {
            let a = NodeId(rng.below(24));
            let b = NodeId(rng.below(24));
            let op = match rng.below(10) {
                0..=2 => Op::CreateNode {
                    id: a,
                    kind: KINDS[rng.below(KINDS.len() as u64) as usize],
                },
                3..=4 => Op::InsertChild {
                    parent: a,
                    child: b,
                    before: (rng.below(2) == 0).then(|| NodeId(rng.below(24))),
                },
                5 => Op::RemoveNode { id: a },
                6 => Op::SetProp {
                    id: a,
                    prop: match rng.below(4) {
                        0 => text("x"),
                        1 => Prop::Hidden(rng.below(2) == 0),
                        2 => Prop::Items(vec!["a".into(); rng.below(3) as usize]),
                        _ => Prop::Selected(rng.below(3) as usize),
                    },
                },
                7 => Op::OpenWindow {
                    window: WindowId(rng.below(4) as u32),
                    options: WindowOptions::new("w"),
                    root: a,
                },
                8 => Op::CloseWindow {
                    window: WindowId(rng.below(4) as u32),
                },
                _ => Op::Listen {
                    id: a,
                    events: EventMask::ALL,
                },
            };
            if ui.apply(&[op]).is_err() {
                errors += 1;
            }
            if rng.below(3) == 0 {
                let widget = WidgetId(rng.below(30));
                ui.handle_event(match rng.below(3) {
                    0 => Event::Clicked { id: widget },
                    1 => Event::TextChanged {
                        id: widget,
                        text: "t".into(),
                    },
                    _ => Event::WindowResized {
                        window: WindowId(rng.below(4) as u32),
                        width: 100.0 + rng.below(400) as f32,
                        height: 100.0,
                    },
                });
            }
            ui.take_mutations();
            let mut seen = std::collections::HashSet::new();
            for (_, widgets) in ui.tree.document_order() {
                for w in widgets {
                    assert!(seen.insert(w), "seed {seed}: {w:?} listed twice");
                    assert!(ui.node_of(w).is_some(), "seed {seed}: dead {w:?}");
                }
            }
        }
        assert!(
            errors > 0,
            "seed {seed}: the generator must exercise errors"
        );
    }
}

/// The coordinator's IME rule, for ops clients: a write that arrives during
/// a composition is held; the user's commit beats it, a cancelled
/// composition applies it.
#[test]
fn a_commit_beats_a_held_text_write_and_a_cancel_applies_it() {
    let input = NodeId(2);
    let setup = || {
        let mut ui = Ui::new();
        ui.apply(&[
            Op::CreateNode {
                id: ROOT,
                kind: NodeKind::Column,
            },
            Op::CreateNode {
                id: input,
                kind: NodeKind::TextInput,
            },
            Op::Listen {
                id: input,
                events: EventMask::TEXT,
            },
            Op::InsertChild {
                parent: ROOT,
                child: input,
                before: None,
            },
            Op::OpenWindow {
                window: W,
                options: WindowOptions::new("t"),
                root: ROOT,
            },
        ])
        .unwrap();
        ui.take_mutations();
        let widget = ui.widget(input).unwrap();
        // Composing "k"; the client answers that edit with a write, which
        // must wait for the composition.
        ui.handle_event(Event::TextEdited(
            TextEdit::new(widget, "k").composing(true),
        ));
        ui.apply(&[Op::SetText {
            id: input,
            text: "held".into(),
            seq: 1,
        }])
        .unwrap();
        assert!(
            ui.take_mutations().is_empty(),
            "held during the composition"
        );
        (ui, widget)
    };

    let (mut ui, widget) = setup();
    let events = ui.handle_event(Event::TextEdited(TextEdit::new(widget, "か")));
    assert!(matches!(events[..], [AppEvent::Node { seq: 2, .. }]));
    assert!(
        ui.take_mutations().is_empty(),
        "the commit wins over the held write"
    );
    // The client answers the commit; that write applies.
    ui.apply(&[Op::SetText {
        id: input,
        text: "カ".into(),
        seq: 2,
    }])
    .unwrap();
    assert_eq!(
        ui.take_mutations(),
        [Mutation::SetProp {
            id: widget,
            prop: text("カ")
        }]
    );

    let (mut ui, widget) = setup();
    ui.handle_event(Event::TextEdited(TextEdit::new(widget, "").cancelled(true)));
    assert_eq!(
        ui.take_mutations(),
        [Mutation::SetProp {
            id: widget,
            prop: text("held")
        }],
        "a cancel applies the held write"
    );
}

/// The wanted text is what the app wants the input to show; after a user
/// commit beats a held write, that is the committed text, for both the
/// core-held and the backend-discarded case. (No contract-following
/// sequence reads the stale value today, since every later held write
/// refreshes it first; this pins the invariant the cancel path relies on.)
#[test]
fn a_commit_over_a_held_write_makes_it_the_wanted_text() {
    for core_held in [true, false] {
        let id = NodeId(1);
        let mut ui = Ui::new();
        ui.apply(&[
            Op::CreateNode {
                id,
                kind: NodeKind::TextInput,
            },
            Op::OpenWindow {
                window: WindowId(1),
                options: WindowOptions::new(""),
                root: id,
            },
        ])
        .unwrap();
        ui.take_mutations();
        let w = ui.widget(id).unwrap();
        if !core_held {
            // Sent, then held and discarded by the backend.
            ui.apply(&[Op::SetText {
                id,
                text: "late".into(),
                seq: 0,
            }])
            .unwrap();
        }
        ui.handle_event(Event::TextEdited(TextEdit::new(w, "k").composing(true)));
        if core_held {
            ui.apply(&[Op::SetText {
                id,
                text: "late".into(),
                seq: 1,
            }])
            .unwrap();
        }
        ui.handle_event(Event::TextEdited(
            TextEdit::new(w, "か").discarded_text(!core_held),
        ));
        assert_eq!(
            ui.tree.wanted_text.get(&w).map(String::as_str),
            Some("か"),
            "core held: {core_held}"
        );
    }
}

/// A resize re-sends only the corner radius in effect (WS-2C review round
/// 2). `CornerRadius` and `CornerRadii` replace each other; a surface
/// given radii and then a plain radius is not sent the old radii when its
/// box grows past their clamp, which would bring back the replaced corners.
#[test]
fn a_resize_resends_only_the_corner_radius_in_effect() {
    use crate::protocol::CornerRadii;
    use crate::style::Dim;
    let (mut ui, _) = counter();
    let surface = NodeId(10);
    let sized = |side: f32| Op::SetStyle {
        id: surface,
        style: Style {
            width: Dim::Px(side),
            height: Dim::Px(side),
            ..Style::default()
        },
    };
    ui.apply(&[
        Op::CreateNode {
            id: surface,
            kind: NodeKind::Surface,
        },
        sized(40.0),
        Op::SetProp {
            id: surface,
            prop: Prop::CornerRadii(CornerRadii::all(30.0)),
        },
        Op::InsertChild {
            parent: ROOT,
            child: surface,
            before: None,
        },
    ])
    .unwrap();
    ui.take_mutations();
    ui.apply(&[Op::SetProp {
        id: surface,
        prop: Prop::CornerRadius(4.0),
    }])
    .unwrap();
    ui.take_mutations();
    ui.apply(&[sized(100.0)]).unwrap();
    let radii: Vec<Prop> = ui
        .take_mutations()
        .into_iter()
        .filter_map(|m| match m {
            Mutation::SetProp { prop, .. }
                if matches!(prop, Prop::CornerRadius(_) | Prop::CornerRadii(_)) =>
            {
                Some(prop)
            }
            _ => None,
        })
        .collect();
    assert!(
        radii.is_empty(),
        "the 4pt radius needs no re-send: {radii:?}"
    );
}

/// A window placed on a backend without `window_placement` opens where the
/// platform puts it, and the app is told once.
#[test]
fn a_placement_without_the_capability_is_warned_of_once() {
    use crate::headless::{headless_capabilities, HeadlessUi};
    use crate::protocol::WindowPlacement;
    use crate::{App, Window};
    let mut caps = headless_capabilities();
    caps.window_placement = false;
    let before = super::store::PLACEMENT_WARNINGS.with(|w| w.get());
    let app = App::new()
        .window(
            Window::new("a", || crate::view::Text::new("a").into())
                .placement(WindowPlacement::Centered),
        )
        .window(
            Window::new("b", || crate::view::Text::new("b").into())
                .placement(WindowPlacement::At { x: 10.0, y: 20.0 }),
        );
    let ui = HeadlessUi::with_capabilities(app, caps);
    assert!(ui
        .windows
        .values()
        .all(|w| w.placement == WindowPlacement::Auto));
    assert_eq!(
        super::store::PLACEMENT_WARNINGS.with(|w| w.get()),
        before + 1
    );
    // With the capability, nothing to warn of.
    let app = App::new().window(
        Window::new("c", || crate::view::Text::new("c").into())
            .placement(WindowPlacement::Centered),
    );
    let _ui = HeadlessUi::with_capabilities(app, headless_capabilities());
    assert_eq!(
        super::store::PLACEMENT_WARNINGS.with(|w| w.get()),
        before + 1
    );
}

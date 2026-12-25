//! What assistive technology calls an ops client's `Surface` that can be
//! pressed (docs/TYPESCRIPT.md, "Components"): one app and one script for
//! the native tests of every backend. The client names nothing; the surface
//! is a button called by the text it shows, a primitive's and a `Text`'s,
//! without what is hidden, and follows it.

use super::own_name::Named;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Prop, WindowId};
use aluminium_core::tree::composite::{lookup, Value};
use aluminium_core::tree::{EventMask, NodeId, NodeKind, Op, WindowOptions};

const CARD: NodeId = NodeId(1);
const TITLE: NodeId = NodeId(2);
const PAGES: NodeId = NodeId(3);
const DRAFT: NodeId = NodeId(4);
const SECRET: NodeId = NodeId(5);

/// The app has no window of its own: the client opens it.
pub fn app() -> App {
    App::new()
}

fn set(id: NodeId, prop: Prop) -> Op {
    Op::SetProp { id, prop }
}

fn text(id: NodeId, text: &str) -> Op {
    Op::SetCompositeProp {
        id,
        name: "text".into(),
        value: Value::Text(text.into()),
    }
}

fn open() -> Vec<Op> {
    let composite = |id, kind: &str| Op::CreateNode {
        id,
        kind: lookup(kind).expect("a kind").kind.node_kind(),
    };
    let mut ops = vec![
        composite(CARD, "Surface"),
        set(CARD, Prop::AccessibilityIdentifier("card".into())),
        Op::Listen {
            id: CARD,
            events: EventMask::INVOKED,
        },
        Op::CreateNode {
            id: TITLE,
            kind: NodeKind::Label,
        },
        set(TITLE, Prop::Text("Report".into())),
        composite(PAGES, "Text"),
        text(PAGES, "42 pages"),
        composite(DRAFT, "Text"),
        text(DRAFT, "Draft"),
        set(DRAFT, Prop::Hidden(true)),
        composite(SECRET, "Text"),
        text(SECRET, "Secret"),
        set(SECRET, Prop::AccessibilityHidden(true)),
    ];
    for child in [TITLE, PAGES, DRAFT, SECRET] {
        ops.push(Op::InsertSlotChild {
            parent: CARD,
            slot: "children".into(),
            child,
            before: None,
        });
    }
    ops.push(Op::OpenWindow {
        window: WindowId(1),
        options: WindowOptions::new("Card").size(320.0, 240.0),
        root: CARD,
    });
    ops
}

/// Open the window and change its texts; `send` applies ops to the core and
/// what comes of them to the backend.
pub fn run<C: Named>(client: &mut C, mut send: impl FnMut(&mut C, Vec<Op>)) {
    send(client, open());
    let card = client.find("card").expect("the surface");
    let steps = [
        (vec![], "Report 42 pages"),
        (vec![text(PAGES, "43 pages")], "Report 43 pages"),
        (
            vec![set(TITLE, Prop::Text("Notes".into()))],
            "Notes 43 pages",
        ),
        (
            vec![set(DRAFT, Prop::Hidden(false))],
            "Notes 43 pages Draft",
        ),
        (vec![set(PAGES, Prop::Hidden(true))], "Notes Draft"),
    ];
    for (ops, expected) in steps {
        send(client, ops);
        let name = client.name(card, "card");
        assert!(name.contains(expected), "{expected:?}: {name:?}");
        let hidden = ["Secret", "Draft", "pages"];
        for part in hidden.into_iter().filter(|h| !expected.contains(h)) {
            assert!(!name.contains(part), "{part} is hidden: {name:?}");
        }
    }
}

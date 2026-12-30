//! What becomes of a client's batches when the core refuses an op
//! ([`Op::Batch`], wire 26): what is in the core after a refusal at every
//! place, what happens to the batches on their way, and how a client goes on.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::tree::composite::{CompositeKind, Value};
use aluminium_core::tree::*;
use aluminium_core::{App, UiCore, WindowId};

const ROOT: NodeId = NodeId(1);
const LIST: NodeId = NodeId(2);
const FIRST: u64 = 10;

fn id(number: u64) -> BatchId {
    BatchId {
        generation: 1,
        number,
    }
}

fn named(number: u64, resumes: Option<u64>, mut ops: Vec<Op>) -> Vec<Op> {
    let head = Op::Batch {
        id: id(number),
        resumes,
        confirm: false,
    };
    ops.insert(0, head);
    ops
}

fn fence(number: u64, resumes: Option<u64>) -> Vec<Op> {
    vec![Op::Batch {
        id: id(number),
        resumes,
        confirm: true,
    }]
}

fn label(node: u64, text: &str) -> [Op; 3] {
    let id = NodeId(node);
    [
        Op::CreateNode {
            id,
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id,
            prop: aluminium_core::Prop::Text(text.into()),
        },
        Op::InsertChild {
            parent: ROOT,
            child: id,
            before: None,
        },
    ]
}

fn refused() -> Op {
    Op::RemoveNode { id: NodeId(9999) }
}

const ERROR: OpError = OpError::UnknownNode(NodeId(9999));

fn client() -> HeadlessUi {
    let core = UiCore::new(App::new());
    core.apply_ops(&[
        Op::CreateNode {
            id: ROOT,
            kind: NodeKind::Column,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Batches"),
            root: ROOT,
        },
    ])
    .expect("the window opens");
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui.core().take_app_events();
    ui
}

fn post(ui: &HeadlessUi, ops: Vec<Op>) {
    ui.core().handle().post_ops(ops).expect("the core runs");
}

fn events(ui: &mut HeadlessUi) -> Vec<AppEvent> {
    ui.flush();
    ui.core().take_app_events()
}

fn rejected(number: u64, op: u32, error: OpError) -> AppEvent {
    AppEvent::Rejected {
        error,
        batch: Some(id(number)),
        op,
    }
}

#[test]
fn a_refusal_at_every_place_leaves_what_is_before_it_and_can_be_made_good() {
    let whole: Vec<Op> = (0..3)
        .flat_map(|i| label(FIRST + i, &format!("label {i}")))
        .collect();
    for at in 0..=whole.len() {
        let mut ui = client();
        let mut ops = whole.clone();
        ops.insert(at, refused());
        post(&ui, named(1, None, ops));
        // On its way already: it counts on what the first one was to do.
        post(&ui, named(2, None, label(20, "later").to_vec()));
        let place = at as u32 + 1; // the header is op 0
        assert_eq!(events(&mut ui), [rejected(1, place, ERROR)]);
        let shown: Vec<_> = (0..at / 3).map(|i| format!("label {i}")).collect();
        assert_eq!(ui.texts(), shown, "refused at {at}");

        // What was lost, in order: each op is carried out once.
        let mut lost = whole[at..].to_vec();
        lost.extend(label(20, "later"));
        post(&ui, named(3, Some(1), lost));
        post(&ui, fence(4, None));
        assert_eq!(events(&mut ui), [AppEvent::Accepted { batch: id(4) }]);
        assert_eq!(ui.texts(), ["label 0", "label 1", "label 2", "later"]);
    }
}

#[test]
fn after_a_refusal_only_the_batch_that_resumes_is_applied() {
    let mut ui = client();
    post(&ui, named(1, None, vec![refused()]));
    post(&ui, named(2, None, label(20, "skipped").to_vec()));
    post(&ui, fence(3, None));
    // One that no client named is nobody's to skip.
    post(&ui, label(21, "unnamed").to_vec());
    // The repair is refused as well: now that one is to be resumed after.
    let mut repair = label(22, "repaired").to_vec();
    repair.push(refused());
    post(&ui, named(4, Some(1), repair));
    post(&ui, named(5, Some(1), label(23, "too late").to_vec()));
    assert_eq!(
        events(&mut ui),
        [rejected(1, 1, ERROR), rejected(4, 4, ERROR)]
    );
    assert_eq!(ui.texts(), ["unnamed", "repaired"]);
    post(&ui, named(6, Some(4), label(24, "again").to_vec()));
    post(&ui, named(7, None, label(25, "on").to_vec()));
    assert_eq!(events(&mut ui), []);
    assert_eq!(ui.texts(), ["unnamed", "repaired", "again", "on"]);
}

#[test]
fn a_batch_without_a_name_is_as_before() {
    let mut ui = client();
    post(&ui, vec![refused(), refused()]);
    post(&ui, label(20, "next").to_vec());
    assert_eq!(
        events(&mut ui),
        [AppEvent::Rejected {
            error: ERROR,
            batch: None,
            op: 0,
        }]
    );
    assert_eq!(ui.texts(), ["next"]);
}

#[test]
fn a_batch_that_is_applied_directly_is_answered_twice() {
    let mut ui = client();
    let mut ops = label(20, "kept").to_vec();
    ops.push(refused());
    let core = ui.core().clone();
    assert_eq!(core.apply_ops(&named(1, None, ops)), Err(ERROR));
    // Skipped, which is no error of its own.
    assert_eq!(
        core.apply_ops(&named(2, None, label(21, "lost").to_vec())),
        Ok(())
    );
    assert_eq!(events(&mut ui), [rejected(1, 4, ERROR)]);
    assert_eq!(ui.texts(), ["kept"]);
    // Without a name the error is the answer.
    assert_eq!(core.apply_ops(&[refused()]), Err(ERROR));
    assert_eq!(events(&mut ui), []);
}

#[test]
fn a_header_counts_up_and_comes_first() {
    let bad = |events: &[AppEvent], place: u32| matches!(events, [AppEvent::Rejected { error: OpError::BadBatch(_), op, .. }] if *op == place);
    let mut ui = client();
    post(&ui, named(5, None, vec![]));
    for number in [5, 4] {
        post(&ui, named(number, None, label(20, "old").to_vec()));
        assert!(bad(&events(&mut ui), 0), "number {number}");
    }
    // Which holds up nothing: it was none of the client's that is here.
    post(&ui, named(8, None, label(21, "a gap").to_vec()));
    assert_eq!(events(&mut ui), []);
    let mut ops = label(22, "before").to_vec();
    ops.extend(fence(9, None));
    ops.extend(label(23, "after"));
    post(&ui, ops);
    assert!(bad(&events(&mut ui), 3));
    assert_eq!(ui.texts(), ["a gap", "before"]);
}

#[test]
fn another_generation_starts_anew_and_ends_the_one_before() {
    let next = |number, ops: Vec<Op>| {
        let mut ops = named(number, None, ops);
        if let Op::Batch { id, .. } = &mut ops[0] {
            id.generation = 2;
        }
        ops
    };
    let mut ui = client();
    post(&ui, named(7, None, vec![refused()]));
    post(&ui, next(1, label(20, "new").to_vec()));
    // Of the client before: on its way when the new one took over.
    post(&ui, named(8, Some(7), label(21, "old").to_vec()));
    post(&ui, next(2, label(22, "newer").to_vec()));
    let events = events(&mut ui);
    assert_eq!(events[0], rejected(7, 1, ERROR));
    assert!(matches!(
        &events[1..],
        [AppEvent::Rejected {
            error: OpError::BadBatch(_),
            batch: Some(BatchId {
                generation: 1,
                number: 8
            }),
            op: 0
        }]
    ));
    assert_eq!(ui.texts(), ["new", "newer"]);
}

/// A selection waits for the rows of its batch. Where the core refuses an op
/// between the two, the rows come with the next batch: the client does not hear
/// before that what the list has without them, as it would take it for the
/// user's choice.
#[test]
fn a_selection_whose_rows_were_lost_is_not_told_before_they_can_come() {
    let text = |t: &str| Value::Text(t.into());
    let row =
        |key: &str| Value::Record(vec![("key".into(), text(key)), ("title".into(), text(key))]);
    let prop = |name: &str, value| Op::SetCompositeProp {
        id: LIST,
        name: name.into(),
        value,
    };
    let mut ui = client();
    post(
        &ui,
        named(
            1,
            None,
            vec![
                Op::CreateNode {
                    id: LIST,
                    kind: NodeKind::Composite(CompositeKind::named("List")),
                },
                Op::Listen {
                    id: LIST,
                    events: EventMask::SELECTION,
                },
                prop("label", text("Rows")),
                prop("selection", text("Multiple")),
                prop("items", Value::List(vec![row("a"), row("b")])),
                Op::InsertChild {
                    parent: ROOT,
                    child: LIST,
                    before: None,
                },
            ],
        ),
    );
    assert_eq!(events(&mut ui), []);
    let edit = |at: i64, key: &str| {
        Value::List(vec![Value::Record(vec![
            ("at".into(), Value::Int(at)),
            ("insert".into(), Value::List(vec![row(key)])),
        ])])
    };
    // "c" is lost, and "d" never comes.
    let selected = Value::List(vec![text("b"), text("c"), text("d")]);
    post(
        &ui,
        named(
            2,
            None,
            vec![
                prop("selected", selected),
                refused(),
                prop("rows", edit(2, "c")),
            ],
        ),
    );
    assert_eq!(events(&mut ui), [rejected(2, 2, ERROR)]);
    // One that is skipped, and one without a name, are not what it waits for.
    post(&ui, named(3, None, vec![refused()]));
    post(&ui, vec![Op::Focus { id: ROOT }]);
    assert_eq!(events(&mut ui), []);
    // Refused once more, still before the rows.
    post(
        &ui,
        named(4, Some(2), vec![refused(), prop("rows", edit(2, "c"))]),
    );
    assert_eq!(events(&mut ui), [rejected(4, 1, ERROR)]);
    post(&ui, named(5, Some(4), vec![prop("rows", edit(2, "c"))]));
    let told = events(&mut ui);
    assert!(
        matches!(&told[..], [AppEvent::Node { id: LIST, kind: NodeEventKind::Selected(keys), .. }]
            if *keys == ["b", "c"]),
        "{told:?}"
    );
}

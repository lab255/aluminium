//! What becomes of a client's named batches when the core refuses an op of
//! them ([`Op::Batch`], wire 26): only that op is lost, whatever it is, and
//! the client hears which. The widgets that show a record are in
//! `tree/composite/tests/records.rs`.

use aluminium_core::headless::{headless_capabilities, DownloadStart, HeadlessUi};
use aluminium_core::protocol::{
    AlertButton, AlertOptions, AnnouncementPriority, DownloadAnswer, FileDialogKind,
    FileDialogOptions, Mutation, WidgetKind,
};
use aluminium_core::tree::composite::{CompositeKind, Value};
use aluminium_core::tree::*;
use aluminium_core::{App, Prop, UiCore, WindowId};

const ROOT: NodeId = NodeId(1);
const W: WindowId = WindowId(1);

fn batch(generation: u64, number: u64, mut ops: Vec<Op>) -> Vec<Op> {
    let id = BatchId { generation, number };
    ops.insert(0, Op::Batch { id });
    ops
}

fn named(number: u64, ops: Vec<Op>) -> Vec<Op> {
    batch(1, number, ops)
}

fn create(node: u64, kind: NodeKind) -> Op {
    let id = NodeId(node);
    Op::CreateNode { id, kind }
}

fn insert(node: u64) -> Op {
    let child = NodeId(node);
    Op::InsertChild {
        parent: ROOT,
        child,
        before: None,
    }
}

fn text(node: u64, text: &str) -> Op {
    let prop = Prop::Text(text.into());
    let id = NodeId(node);
    Op::SetProp { id, prop }
}

fn label(node: u64, shown: &str) -> [Op; 3] {
    [
        create(node, NodeKind::Label),
        text(node, shown),
        insert(node),
    ]
}

fn refused() -> Op {
    Op::RemoveNode { id: NodeId(9999) }
}

const ERROR: OpError = OpError::UnknownNode(NodeId(9999));

/// One that a host could not read.
fn unreadable(op: &str, node: Option<u64>) -> Op {
    Op::Unreadable {
        op: op.into(),
        prop: None,
        node: node.map(NodeId),
        window: None,
        request: None,
        error: "no such variant".into(),
    }
}

fn client() -> HeadlessUi {
    let core = UiCore::new(App::new());
    core.apply_ops(&[
        create(1, NodeKind::Column),
        Op::OpenWindow {
            window: W,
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

/// `(batch, op, error, lost)` of each refusal; there is nothing else.
fn refusals(ui: &mut HeadlessUi) -> Vec<(u64, u32, OpError, u32)> {
    let told = events(ui).into_iter().map(|event| match event {
        AppEvent::Rejected {
            error,
            batch: Some(id),
            op,
            lost,
            ..
        } => (id.number, op, error, lost),
        other => panic!("not a refusal: {other:?}"),
    });
    told.collect()
}

#[test]
fn a_refusal_at_every_place_loses_that_op_and_no_other() {
    let whole: Vec<Op> = (0..3)
        .flat_map(|i| label(10 + i, &format!("label {i}")))
        .collect();
    for op in [
        refused(),
        unreadable("SetProp", Some(10)),
        unreadable("", None),
    ] {
        for at in 0..=whole.len() {
            let mut ui = client();
            let mut ops = whole.clone();
            ops.insert(at, op.clone());
            post(&ui, named(1, ops));
            post(&ui, named(2, label(20, "later").to_vec()));
            let told = refusals(&mut ui);
            assert_eq!(told.len(), 1, "{told:?}");
            assert_eq!(
                (told[0].0, told[0].1),
                (1, at as u32 + 1),
                "the header is op 0"
            );
            assert_eq!(ui.texts(), ["label 0", "label 1", "label 2", "later"]);
        }
    }
}

#[test]
fn a_refusal_names_the_node_or_the_request() {
    let mut ui = client();
    let mut alert = unreadable("ShowAlert", None);
    if let Op::Unreadable { request, .. } = &mut alert {
        *request = Some(6);
    }
    let file = Op::ShowFileDialog {
        id: 7,
        window: WindowId(9),
        kind: FileDialogKind::Open,
        options: FileDialogOptions::new("Nowhere"),
    };
    post(&ui, named(1, vec![refused(), alert, file]));
    let about: Vec<_> = events(&mut ui)
        .into_iter()
        .map(|event| match event {
            AppEvent::Rejected { node, request, .. } => (node, request),
            other => panic!("not a refusal: {other:?}"),
        })
        .collect();
    let node = (Some(NodeId(9999)), None);
    assert_eq!(about, [node, (None, Some(6)), (None, Some(7))]);
}

/// What was to be done with a node that was never made is lost for that: one
/// report, with a count. In a later batch it is still that one's fault.
#[test]
fn a_node_that_was_not_made_is_told_of_once() {
    let mut ui = client();
    let mut ops = vec![
        create(10, NodeKind::Column),
        insert(10),
        unreadable("CreateNode", Some(11)),
        text(11, "never"),
        insert(11),
        // It is no node of the client's twice: this one is there.
        create(10, NodeKind::Column),
        Op::InsertChild {
            parent: NodeId(11),
            child: NodeId(10),
            before: None,
        },
    ];
    ops.extend(label(12, "there"));
    post(&ui, named(1, ops));
    let told = refusals(&mut ui);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!((told[0].1, told[0].3), (3, 3), "{told:?}");
    let duplicate = OpError::DuplicateNode(NodeId(10));
    assert_eq!(told[1], (1, 6, duplicate, 0));

    post(&ui, named(2, vec![text(11, "still not"), refused()]));
    assert_eq!(refusals(&mut ui), [(2, 2, ERROR, 0)]);
    // Now it is.
    post(&ui, named(3, label(11, "made").to_vec()));
    post(&ui, named(4, vec![Op::RemoveNode { id: NodeId(11) }]));
    post(&ui, named(5, vec![text(11, "gone")]));
    let gone = OpError::UnknownNode(NodeId(11));
    assert_eq!(refusals(&mut ui), [(5, 1, gone, 0)]);
    assert_eq!(ui.texts(), ["there"]);
}

/// What the client waits for is always told of, also where the window it was
/// for did not open.
#[test]
fn a_request_for_what_is_not_there_is_told_of_by_itself() {
    let mut ui = client();
    let options = AlertOptions::new("Nowhere");
    let alert = Op::ShowAlert {
        id: 5,
        window: Some(WindowId(2)),
        options,
    };
    let ops = vec![open(2, 999), alert];
    post(&ui, named(1, ops));
    let told = refusals(&mut ui);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[1].2, OpError::UnknownWindow(WindowId(2)));
}

fn open(window: u32, root: u64) -> Op {
    Op::OpenWindow {
        window: WindowId(window),
        options: WindowOptions::new("Next"),
        root: NodeId(root),
    }
}

fn close(window: u32) -> Op {
    let window = WindowId(window);
    Op::CloseWindow { window }
}

/// One window follows another: where it does not open, the one before stays,
/// or the app would be gone.
#[test]
fn a_window_is_not_closed_for_one_that_did_not_open() {
    let mut ui = client();
    post(&ui, named(1, vec![open(2, 999), close(2), close(1)]));
    let kept = OpError::WindowKept(W);
    let told = refusals(&mut ui);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!((told[0].1, told[0].3), (1, 1), "{told:?}");
    assert_eq!(told[1], (1, 3, kept, 0));
    assert!(!ui.is_quit());
    assert!(ui.windows.contains_key(&W));
    // By itself it closes.
    post(&ui, named(2, vec![close(1)]));
    assert_eq!(refusals(&mut ui), []);
    assert!(ui.is_quit(), "it was the last one");
}

#[test]
fn a_batch_without_a_name_is_as_before() {
    let mut ui = client();
    let ops = [vec![refused(), refused()], label(21, "lost").to_vec()].concat();
    post(&ui, ops);
    post(&ui, label(20, "next").to_vec());
    let told = events(&mut ui);
    assert!(
        matches!(
            &told[..],
            [AppEvent::Rejected {
                error: ERROR,
                batch: None,
                op: 0,
                ..
            }]
        ),
        "{told:?}"
    );
    assert_eq!(ui.texts(), ["next"]);
    let core = ui.core().clone();
    assert_eq!(core.apply_ops(&[refused()]), Err(ERROR));
    assert_eq!(events(&mut ui), []);
}

#[test]
fn a_named_batch_that_is_applied_directly_says_so_by_an_event() {
    let mut ui = client();
    let mut ops = vec![refused()];
    ops.extend(label(20, "kept"));
    let core = ui.core().clone();
    assert_eq!(core.apply_ops(&named(1, ops)), Ok(()));
    assert_eq!(refusals(&mut ui), [(1, 1, ERROR, 0)]);
    assert_eq!(ui.texts(), ["kept"]);
    // One that is refused whole is both.
    let again = core.apply_ops(&named(1, label(21, "twice").to_vec()));
    assert!(matches!(again, Err(OpError::BadBatch(_))), "{again:?}");
    assert_eq!(refusals(&mut ui).len(), 1);
    assert_eq!(ui.texts(), ["kept"]);
}

#[test]
fn a_name_counts_up_and_comes_first() {
    let bad = |told: &[(u64, u32, OpError, u32)], place: u32| matches!(told, [(_, op, OpError::BadBatch(_), _)] if *op == place);
    let mut ui = client();
    post(&ui, named(5, vec![]));
    for number in [5, 4] {
        post(&ui, named(number, label(20, "old").to_vec()));
        assert!(bad(&refusals(&mut ui), 0), "number {number}");
    }
    post(&ui, named(8, label(21, "a gap").to_vec()));
    assert_eq!(refusals(&mut ui), []);
    let mut ops = label(22, "before").to_vec();
    ops.extend(named(9, vec![]));
    ops.extend(label(23, "after"));
    post(&ui, ops);
    // It has no name itself, and ends at the one it refuses.
    let told = events(&mut ui);
    assert!(
        matches!(
            &told[..],
            [AppEvent::Rejected {
                error: OpError::BadBatch(_),
                batch: None,
                op: 3,
                ..
            }]
        ),
        "{told:?}"
    );
    assert_eq!(ui.texts(), ["a gap", "before"]);
}

/// A selection is settled at the end of its batch, whatever that lost.
#[test]
fn the_batches_after_a_refusal_are_what_they_were() {
    let mut ui = client();
    post(&ui, named(1, vec![refused()]));
    for number in 2..40 {
        post(&ui, named(number, label(20 + number, "next").to_vec()));
    }
    assert_eq!(refusals(&mut ui), [(1, 1, ERROR, 0)]);
    assert_eq!(ui.texts().len(), 38);
}

// ---------------------------------------------------------------------------
// A newer generation of the client.

/// What the core tells the backend when `op` was queued in the batch of one
/// generation and `takes_over` followed before it ran.
fn queued(ui: &mut HeadlessUi, op: Op, takes_over: bool) -> String {
    post(ui, named(50, vec![op, text(10, "carried out")]));
    if takes_over {
        post(ui, batch(2, 51, vec![text(11, "new build")]));
    }
    let batch = ui.core().flush();
    let told = format!("{batch:?}");
    ui.apply_mutations(batch);
    assert!(told.contains("carried out"), "the tree is the same: {told}");
    assert_eq!(told.contains("new build"), takes_over);
    told
}

/// The effect `op` shows in what the backend hears as `mark`, but not where the
/// client's next generation took over before it ran. `ready` is what it needs.
fn is_dropped(ready: impl Fn(&mut HeadlessUi) -> Op, mark: &str) {
    for takes_over in [false, true] {
        let mut ui = client();
        let ops = [label(10, "one"), label(11, "two")].concat();
        post(&ui, named(1, ops));
        assert_eq!(refusals(&mut ui), []);
        let op = ready(&mut ui);
        let told = queued(&mut ui, op, takes_over);
        assert_eq!(told.contains(mark), !takes_over, "{mark}: {told}");
        assert_eq!(refusals(&mut ui), [], "{mark}: it is no error");
    }
}

#[test]
fn an_alert_of_the_old_build_is_not_shown() {
    let options = AlertOptions::new("Of the old build");
    let alert = Op::ShowAlert {
        id: 5,
        window: Some(W),
        options,
    };
    is_dropped(|_| alert.clone(), "Of the old build");
}

#[test]
fn a_file_dialog_of_the_old_build_is_not_shown() {
    let options = FileDialogOptions::new("Of the old build");
    let dialog = Op::ShowFileDialog {
        id: 5,
        window: W,
        kind: FileDialogKind::Open,
        options,
    };
    is_dropped(|_| dialog.clone(), "Of the old build");
}

#[test]
fn a_dialog_of_the_old_build_is_not_shown_and_leaves_no_view() {
    let ready = |ui: &mut HeadlessUi| {
        let ops = vec![create(12, NodeKind::Label), text(12, "Its content")];
        post(ui, named(2, ops));
        ui.flush();
        let button = AlertButton::new("OK");
        Op::ShowDialog {
            id: 5,
            window: W,
            dialog: DialogSpec::new("Of the old build", vec![button]),
            content: NodeId(12),
        }
    };
    is_dropped(ready, "Of the old build");
    let mut ui = client();
    let ops = [label(10, "one"), label(11, "two")].concat();
    post(&ui, named(1, ops));
    let op = ready(&mut ui);
    queued(&mut ui, op, true);
    post(&ui, batch(2, 52, vec![Op::RemoveNode { id: NodeId(12) }]));
    let gone = OpError::UnknownNode(NodeId(12));
    assert_eq!(refusals(&mut ui), [(52, 1, gone, 0)]);
}

#[test]
fn a_toast_of_the_old_build_is_not_shown() {
    let toast = Op::ShowToast {
        window: W,
        toast: ToastSpec::new("t", "Of the old build"),
    };
    is_dropped(|_| toast.clone(), "Of the old build");
}

#[test]
fn an_announcement_of_the_old_build_is_not_read() {
    let said = Op::Announce {
        window: Some(W),
        message: "Of the old build".into(),
        priority: AnnouncementPriority::Polite,
    };
    is_dropped(|_| said.clone(), "Announce");
}

#[test]
fn a_focus_of_the_old_build_moves_nothing() {
    let ready = |ui: &mut HeadlessUi| {
        post(
            ui,
            named(2, vec![create(12, NodeKind::TextInput), insert(12)]),
        );
        ui.flush();
        Op::Focus { id: NodeId(12) }
    };
    is_dropped(ready, "Focus {");
    is_dropped(|_| Op::FocusWindow { window: W }, "FocusWindow {");
}

#[test]
fn a_timer_of_the_old_build_does_not_start() {
    let timer = Op::StartTimer {
        id: 5,
        ms: 30,
        repeat: false,
    };
    is_dropped(|_| timer.clone(), "StartTimer");
}

fn page(ui: &mut HeadlessUi, events: EventMask) {
    let id = NodeId(12);
    let kind = NodeKind::Composite(CompositeKind::named("WebView"));
    let url = Op::SetCompositeProp {
        id,
        name: "url".into(),
        value: Value::Text("https://example.com/".into()),
    };
    let ops = vec![create(12, kind), url, Op::Listen { id, events }, insert(12)];
    post(ui, named(2, ops));
    ui.flush();
}

#[test]
fn a_message_of_the_old_build_does_not_reach_a_page() {
    for (name, value, mark) in [
        ("postMessage", Value::Text("hello".into()), "PostWebMessage"),
        ("reload", Value::Bool(true), "ReloadWebView"),
    ] {
        let ready = |ui: &mut HeadlessUi| {
            page(ui, EventMask::NONE);
            Op::SetCompositeProp {
                id: NodeId(12),
                name: name.into(),
                value: value.clone(),
            }
        };
        is_dropped(ready, mark);
    }
}

#[test]
fn a_download_that_the_old_build_allowed_does_not_start() {
    let ready = |ui: &mut HeadlessUi| {
        page(ui, EventMask::DOWNLOADS);
        let page = ui.only(WidgetKind::WebView);
        ui.start_download(page, DownloadStart::new("https://example.com/a"));
        let asked = ui.core().take_app_events();
        assert_eq!(asked.len(), 1, "{asked:?}");
        Op::AnswerDownload {
            id: NodeId(12),
            download: 1,
            answer: DownloadAnswer::Save {
                path: NativePath::Utf8("/tmp/a".into()),
                overwrite: false,
            },
        }
    };
    is_dropped(ready, "AnswerWebDownload");
}

/// All that ends something, and all of the tree, is carried out: the new build
/// goes on with what is there.
#[test]
fn what_the_old_build_ended_is_over() {
    let mut ui = client();
    let timer = Op::StartTimer {
        id: 5,
        ms: 30,
        repeat: false,
    };
    post(&ui, named(1, [label(10, "one"), label(11, "two")].concat()));
    post(&ui, named(2, vec![timer]));
    ui.flush();
    let told = queued(&mut ui, Op::StopTimer { id: 5 }, true);
    assert!(told.contains("StopTimer"), "{told}");
    // Refusals of the old build's are told of: the tree is the new one's now.
    post(&ui, named(60, vec![refused()]));
    post(&ui, batch(2, 61, vec![]));
    let told = events(&mut ui);
    let old = matches!(&told[..], [AppEvent::Rejected { error: OpError::BadBatch(_), batch: Some(id), .. }] if id.generation == 1);
    assert!(old, "it came after the new one: {told:?}");
}

/// Of batches without a name nobody knows which build they are of.
#[test]
fn a_batch_without_a_name_is_of_no_generation() {
    let mut ui = client();
    let toast = ToastSpec::new("t", "Unnamed");
    post(&ui, vec![Op::ShowToast { window: W, toast }]);
    post(&ui, batch(2, 1, vec![]));
    let batch: Vec<Mutation> = ui.core().flush();
    ui.apply_mutations(batch);
    assert!(ui.has_text("Unnamed"));
}

/// A second node with an id that is taken is refused, and what follows goes to
/// the one that has it.
#[test]
fn an_id_made_twice_leaves_the_first_node_and_its_updates() {
    let mut ui = client();
    post(&ui, named(1, label(2, "original").to_vec()));
    let ops = vec![create(2, NodeKind::Label), text(2, "updated")];
    post(&ui, named(2, ops));
    let told = refusals(&mut ui);
    let twice = OpError::DuplicateNode(NodeId(2));
    assert_eq!(told, [(2, 1, twice, 0)]);
    assert!(ui.has_text("updated") && !ui.has_text("original"));
}

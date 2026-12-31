//! The widgets that show a record ([`Op::SetRecord`]): one op carries it,
//! whole or not at all, and a widget that missed a part of one is quiet until
//! the next arrives. What becomes of the other ops of a batch is in
//! `tests/batches.rs`.

use super::rows::*;
use super::*;
use crate::headless::DownloadStart;
use crate::inspect::NativeAction;
use crate::protocol::{CellKey, DateTime, PointerButton, Rgba, WebDownloadAnswer, WidgetId};
use crate::tree::{BatchId, MenuEntrySpec};

type Way = (&'static str, &'static str, bool);

/// Every kind with a record, each way it is shown: a kind, its `buildRows`,
/// and whether the backend has tables and pickers.
const RECORDS: [Way; 12] = [
    ("List", "All", true),
    ("List", "Visible", true),
    ("Table", "Visible", true),
    ("Table", "Visible", false),
    ("Sidebar", "", true),
    ("Select", "", true),
    ("DatePicker", "", true),
    ("DatePicker", "", false),
    ("TimePicker", "", true),
    ("DateTimePicker", "", true),
    ("ColorPicker", "", true),
    ("WebView", "", true),
];

/// A record of the app's.
#[derive(Clone, Copy)]
struct Record {
    subject: u64,
    names: [&'static str; 2],
    value: usize,
    command: &'static str,
}

const A: Record = Record {
    subject: 1,
    names: ["ada", "bea"],
    value: 0,
    command: "of A",
};
const C: Record = Record {
    subject: 3,
    names: ["cyd", "dan"],
    value: 1,
    command: "of C",
};

fn has_rows(kind: &str) -> bool {
    matches!(kind, "List" | "Table" | "Sidebar")
}

fn has_views(kind: &str) -> bool {
    matches!(kind, "List" | "Table")
}

/// The row `name`, whose view (where the kind has one) `factory` builds.
fn row_of(kind: &str, name: &str, factory: i64) -> Value {
    let mut fields = vec![("key", text(name))];
    match kind {
        "Table" => {
            let cell = record(&[("column", Value::Int(1)), ("view", Value::Int(factory))]);
            fields.push(("cells", Value::List(vec![text(name), text("")])));
            fields.push(("cellOptions", Value::List(vec![cell])));
        }
        "List" => fields.extend([("title", text(name)), ("accessory", Value::Int(factory))]),
        _ => fields.push(("title", text(name))),
    }
    record(&fields)
}

/// The factories of `of`'s rows.
fn factories(of: Record) -> [i64; 2] {
    let first = of.subject as i64 * 10;
    [first, first + 1]
}

/// Every part of the record but its selection and menu.
fn props_of(kind: &str, of: Record) -> Vec<(String, Value)> {
    let rows = || {
        let rows = of.names.iter().zip(factories(of));
        Value::List(rows.map(|(name, f)| row_of(kind, name, f)).collect())
    };
    let one = |texts: [&str; 2]| vec![("value", text(texts[of.value]))];
    let props = match kind {
        "List" => vec![("items", rows()), ("accessoryKeys", Value::Null)],
        "Table" => {
            let column = |key: &str| record(&[("key", text(key)), ("title", text(key))]);
            let columns = vec![column("name"), column("view")];
            vec![("columns", Value::List(columns)), ("items", rows())]
        }
        "Sidebar" => vec![("items", rows()), ("footer", Value::Null)],
        "Select" => vec![("items", Value::List(of.names.map(text).to_vec()))],
        "DatePicker" => one(["2026-01-01", "2026-03-03"]),
        "TimePicker" => one(["01:01", "03:03"]),
        "DateTimePicker" => one(["2026-01-01T01:01", "2026-03-03T03:03"]),
        "ColorPicker" => one(["#010101", "#030303"]),
        "WebView" => vec![(
            "url",
            text(["https://a.example", "https://c.example"][of.value]),
        )],
        other => panic!("no record in {other}"),
    };
    let named = props.into_iter().map(|(name, value)| (name.into(), value));
    named.collect()
}

fn menu(kind: &str, of: Record) -> Vec<MenuEntrySpec> {
    match has_rows(kind) {
        true => vec![MenuEntrySpec::Command(of.command.into())],
        false => vec![],
    }
}

fn set(kind: &str, of: Record, maybe: bool) -> Op {
    Op::SetRecord {
        id: NodeId(1),
        subject: of.subject,
        maybe,
        props: props_of(kind, of),
        menu: menu(kind, of),
    }
}

/// [`set`] with nothing selected: what heals a widget says that too, as a
/// selection may be among what was lost.
fn heal(kind: &str, of: Record, maybe: bool) -> Op {
    let selects = lookup(kind).unwrap().record.contains(&"selected");
    with(set(kind, of, maybe), |props| {
        if selects {
            props.push(("selected".into(), Value::Null));
        }
    })
}

/// `op`, a [`Op::SetRecord`], with other parts.
fn with(op: Op, change: impl FnOnce(&mut Vec<(String, Value)>)) -> Op {
    let Op::SetRecord {
        id,
        subject,
        maybe,
        mut props,
        menu,
    } = op
    else {
        panic!("no record: {op:?}")
    };
    change(&mut props);
    Op::SetRecord {
        id,
        subject,
        maybe,
        props,
        menu,
    }
}

fn unreadable(op: &str, prop: Option<&str>, node: Option<u64>) -> Op {
    Op::Unreadable {
        op: op.into(),
        prop: prop.map(Into::into),
        node: node.map(NodeId),
        window: None,
        request: None,
        error: "no such variant".into(),
    }
}

/// A client whose window shows one widget with a record, and its batches.
struct World {
    ui: HeadlessUi,
    way: Way,
    batches: u64,
}

impl World {
    fn new(way: Way, first: Record) -> World {
        let (kind, build_rows, tables) = way;
        let mut ops = vec![
            commands(vec![command(A.command, 101), command(C.command, 103)]),
            create(1, kind),
            Op::Listen {
                id: NodeId(1),
                events: EventMask::ALL,
            },
        ];
        if has_views(kind) {
            ops.push(prop(1, "buildRows", text(build_rows)));
            ops.push(prop(1, "selection", text("Single")));
        }
        ops.extend([set(kind, first, false), open(1)]);
        let mut ui = client_on(tables, &ops);
        heard(&mut ui);
        World {
            ui,
            way,
            batches: 0,
        }
    }

    /// Send `ops` in a batch with a name.
    fn send(&mut self, mut ops: Vec<Op>) {
        self.batches += 1;
        let id = BatchId {
            generation: 1,
            number: self.batches,
        };
        ops.insert(0, Op::Batch { id });
        self.ui.core().handle().post_ops(ops).expect("it runs");
        self.ui.flush();
    }

    /// The widgets each refusal made stale; whatever else was heard is of no
    /// user.
    fn refusals(&mut self) -> Vec<Vec<u64>> {
        let mut out = Vec::new();
        for event in heard(&mut self.ui) {
            match event {
                AppEvent::Rejected { stale, .. } => out.push(stale.iter().map(|n| n.0).collect()),
                // What was selected in A is not in C.
                AppEvent::Node {
                    kind: NodeEventKind::Selected(keys),
                    ..
                } if keys.is_empty() => {}
                event => assert_eq!(log(&[event]), [""; 0], "{:?}", self.way),
            }
        }
        out
    }

    /// All that a user can do to the widget while it shows `of`.
    fn act(&mut self, of: Record) -> Vec<String> {
        let ui = &mut self.ui;
        let (kind, _, native) = self.way;
        let name = of.names[1];
        let date = |text: &str| text.parse::<DateTime>().expect("a date");
        match kind {
            "List" | "Table" | "Sidebar" => {
                context_click(ui, Some(name));
                for command in [A.command, C.command] {
                    if ui.context_menu_item(&[command]).is_some() {
                        ui.choose_context_menu_item(&[command]).unwrap();
                    }
                }
                ui.dismiss_context_menu();
                click_name(ui, name, 1);
            }
            "Select" => ui.select(ui.only(WidgetKind::Select), 1),
            "ColorPicker" => {
                let well = ui.only(WidgetKind::ColorWell);
                ui.set_color(well, Rgba::rgb(9, 9, 9), true);
            }
            "WebView" => {
                let page = ui.only(WidgetKind::WebView);
                ui.post_from_page(page, "hello");
                let download = ui.start_download(page, DownloadStart::new("data:,x"));
                ui.flush();
                if let Some(answer) = ui.download_answer(download) {
                    assert!(matches!(answer, WebDownloadAnswer::Refuse), "{answer:?}");
                }
            }
            // One of the core's own: a key in its first part.
            _ if !native => {
                let ops = [Op::Focus { id: NodeId(1) }];
                ui.core().apply_ops(&ops).unwrap();
                ui.flush();
                ui.press_key(WindowId(1), Key::ArrowUp, Modifiers::NONE);
            }
            _ => ui.set_date(ui.only(WidgetKind::DatePicker), date("2026-09-09T09:09")),
        }
        log(&heard(ui))
    }

    /// The names of both records that are on the screen.
    fn shown(&self) -> String {
        on_screen(&self.ui, &["ada", "bea", "cyd", "dan"])
    }
}

/// The native table, where there is one.
fn native_table(ui: &HeadlessUi) -> Option<WidgetId> {
    let mut tables = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Table);
    tables.next().map(|(id, _)| *id)
}

/// Click the row `row`, which reads `shown`.
fn click_name(ui: &mut HeadlessUi, shown: &str, row: u32) {
    if let Some(table) = native_table(ui) {
        return ui.click_row(table, row);
    }
    let label = ui
        .find_by_text(shown)
        .unwrap_or_else(|| panic!("no {shown:?}"));
    let f = ui.absolute_frame(label);
    let window = ui.window_of(label);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down(window, x, y, PointerButton::Primary);
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

/// What a user did, as the client hears it.
fn log(events: &[AppEvent]) -> Vec<String> {
    let mut out = Vec::new();
    for event in events {
        match event {
            AppEvent::Node {
                kind:
                    NodeEventKind::CellsWanted(_)
                    | NodeEventKind::CellsReleased(_)
                    | NodeEventKind::FocusChanged(_)
                    | NodeEventKind::HoverChanged(_)
                    | NodeEventKind::Pointer(_),
                ..
            } => {}
            AppEvent::Node {
                id, subject, kind, ..
            } => out.push(match kind {
                NodeEventKind::DownloadRequested(_) => format!("{}@{subject} download", id.0),
                kind => format!("{}@{subject} {kind:?}", id.0),
            }),
            AppEvent::Command {
                callback, row_menu, ..
            } => out.push(format!("command {} {row_menu:?}", callback.0)),
            AppEvent::CallbacksRetired { .. } | AppEvent::Window { .. } => {}
            other => out.push(format!("{other:?}")),
        }
    }
    out
}

/// What makes the widget miss a part of the record C, and what it is called.
fn faults(kind: &'static str) -> Vec<(String, Op)> {
    let spec = lookup(kind).unwrap();
    let good = || set(kind, C, false);
    let mut out = vec![
        ("unreadable".into(), unreadable("SetRecord", None, Some(1))),
        ("of no known name".into(), unreadable("", None, Some(1))),
    ];
    let refuse = |name: &str, prop: Op, out: &mut Vec<(String, Op)>| {
        out.push((name.into(), prop));
    };
    for part in spec.record {
        let bad = with(good(), |props| {
            props.retain(|(name, _)| name != part);
            props.push((part.to_string(), Value::Bool(true)));
        });
        refuse(&format!("a bad {part}"), bad, &mut out);
        if *part != "selected" {
            let none = with(good(), |props| props.retain(|(name, _)| name != part));
            refuse(&format!("no {part}"), none, &mut out);
        }
        let alone = prop(1, part, Value::Bool(true));
        refuse(&format!("a bad {part} by itself"), alone, &mut out);
        let alone = unreadable("SetCompositeProp", Some(part), Some(1));
        refuse(&format!("an unreadable {part} by itself"), alone, &mut out);
    }
    for name in ["subject", "maybeSubject"] {
        let alone = prop(1, name, Value::Int(3));
        refuse(&format!("{name} by itself"), alone, &mut out);
    }
    let unknown = vec![MenuEntrySpec::Command("nobody's".into())];
    let mut bad = good();
    if let Op::SetRecord { menu, .. } = &mut bad {
        *menu = unknown.clone();
    }
    refuse("a bad menu", bad, &mut out);
    let alone = Op::SetContextMenu {
        id: NodeId(1),
        entries: unknown,
    };
    refuse("a bad menu by itself", alone, &mut out);
    let alone = unreadable("SetContextMenu", None, Some(1));
    refuse("an unreadable menu by itself", alone, &mut out);
    out
}

/// Writes to parts of C that arrive one by one, of a client that has not heard
/// of the refusal.
fn loose(kind: &str) -> Vec<Op> {
    let mut ops: Vec<Op> = props_of(kind, C)
        .into_iter()
        .map(|(name, value)| prop(1, &name, value))
        .collect();
    if has_rows(kind) {
        ops.push(menu_of(1, &[C.command]));
    }
    if has_views(kind) {
        ops.push(prop(1, "rows", Value::List(vec![])));
    }
    ops
}

/// The matrix: every part of the record of each kind, refused and unreadable,
/// with the next writes in the same batch and in batches of their own. The
/// widget stays as it was and nobody hears of it; then C arrives, and each
/// thing the user does is heard once, as if nothing had happened.
#[test]
fn a_widget_that_missed_a_part_is_quiet_until_a_whole_record_arrives() {
    for way in RECORDS {
        let (kind, ..) = way;
        let mut clean = World::new(way, A);
        let of_a = clean.act(A);
        assert!(!of_a.is_empty(), "{way:?}: the user is heard");
        clean.send(vec![set(kind, C, false)]);
        assert_eq!(clean.refusals(), [[0; 0]; 0], "{way:?}");
        let of_c = clean.act(C);
        assert_eq!(of_c.len(), of_a.len(), "{way:?}: {of_c:?}");
        assert!(of_c.iter().all(|e| !e.contains("@1 ")), "{way:?}: {of_c:?}");

        for (what, fault) in faults(kind) {
            for spread in [false, true] {
                let at = format!("{way:?}, {what}, spread {spread}");
                let mut it = World::new(way, A);
                assert_eq!(it.act(A), of_a, "{at}");
                let before = it.shown();
                if spread {
                    it.send(vec![fault.clone()]);
                    assert_eq!(it.refusals(), [[1]], "{at}");
                    for op in loose(kind) {
                        it.send(vec![op]);
                    }
                } else {
                    let mut ops = vec![fault.clone()];
                    ops.extend(loose(kind));
                    it.send(ops);
                    assert_eq!(it.refusals(), [[1]], "{at}");
                }
                assert_eq!(it.refusals(), [[0; 0]; 0], "{at}: the rest is no error");
                assert_eq!(it.shown(), before, "{at}: as it was");
                assert_eq!(it.act(A), [""; 0], "{at}: nobody hears");
                it.send(vec![heal(kind, C, false)]);
                assert_eq!(it.refusals(), [[0; 0]; 0], "{at}: healed");
                assert_eq!(it.act(C), of_c, "{at}: heard once each");
                assert_eq!(it.shown(), clean.shown(), "{at}");
                assert_eq!(dump(&it.ui), dump(&clean.ui), "{at}");
            }
        }
    }
}

/// Between two batches the user acts on what the last one left: A whole, or C
/// whole, whatever the app has changed since.
#[test]
fn a_click_between_two_batches_is_of_the_record_on_the_screen() {
    for way in RECORDS {
        let (kind, ..) = way;
        let mut it = World::new(way, A);
        let of_a = it.act(A);
        // The app has gone on to C, and a label comes first.
        it.send(vec![new_node(2, NodeKind::Label)]);
        let again = it.act(A);
        let of = |events: &[String], r: Record| {
            let marks = [
                format!("@{} ", r.subject),
                format!("command 10{} ", r.subject),
            ];
            let its = |e: &String| marks.iter().any(|mark| e.contains(mark));
            events.iter().all(its)
        };
        assert!(!of_a.is_empty() && of(&of_a, A), "{way:?}: {of_a:?}");
        // What is chosen already is no news.
        assert!(of(&again, A), "{way:?}: {again:?}");
        it.send(vec![set(kind, C, false)]);
        let of_c = it.act(C);
        assert!(!of_c.is_empty() && of(&of_c, C), "{way:?}: {of_c:?}");
    }
}

/// An op that nobody can say what it was about may have been for any widget
/// of the batch whose record it touches, and for no other.
#[test]
fn an_unreadable_op_without_a_node_makes_those_of_the_batch_stale() {
    let mut it = World::new(("Select", "", true), A);
    it.send(vec![unreadable("SetRecord", None, None)]);
    assert_eq!(it.refusals(), [[0; 0]], "the batch touches none");
    assert_eq!(it.act(A).len(), 1);
    it.send(vec![
        unreadable("SetRecord", None, None),
        heal("Select", A, true),
    ]);
    // It had the whole record in the same batch, after the refusal.
    assert_eq!(it.refusals(), [[0; 0]]);
    it.send(vec![
        set("Select", A, true),
        unreadable("SetRecord", None, None),
    ]);
    assert_eq!(it.refusals(), [[1]]);
    // What is not of a record says nothing of one.
    let mut it = World::new(("Select", "", true), A);
    it.send(vec![
        set("Select", A, true),
        unreadable("ShowToast", None, None),
    ]);
    assert_eq!(it.refusals(), [[0; 0]]);
}

/// Checked first, applied whole or not at all: a record with one bad part
/// changes nothing, not even the parts before it.
#[test]
fn a_refused_record_changes_nothing() {
    for way in RECORDS {
        let (kind, ..) = way;
        let mut whole = faults(kind);
        whole.retain(|(_, op)| matches!(op, Op::SetRecord { .. }));
        assert!(whole.len() >= 3, "{kind}");
        for (what, fault) in whole {
            let mut it = World::new(way, A);
            let before = dump(&it.ui);
            it.send(vec![fault]);
            assert_eq!(it.refusals(), [[1]], "{way:?}, {what}");
            assert_eq!(dump(&it.ui), before, "{way:?}, {what}");
        }
    }
    // Nor does one whose edit is of a row that is not there.
    for way in WAYS {
        let mut it = World::new(way, A);
        let before = dump(&it.ui);
        let edit = record(&[("at", Value::Int(9)), ("remove", Value::Int(1))]);
        let op = with(set(way.0, A, true), |props| {
            props.retain(|(name, _)| name != "items");
            props.push(("rows".into(), Value::List(vec![edit])));
        });
        it.send(vec![op]);
        assert_eq!(it.refusals(), [[1]], "{way:?}");
        assert_eq!(dump(&it.ui), before, "{way:?}");
    }
}

/// Layout, style and listeners are no part of the record, and a stale widget
/// can be removed.
#[test]
fn what_is_no_part_of_the_record_reaches_a_stale_widget() {
    for way in WAYS {
        let mut it = World::new(way, A);
        it.send(vec![unreadable("SetRecord", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]]);
        it.send(vec![prop(1, "label", text("People"))]);
        assert_eq!(it.refusals(), [[0; 0]; 0]);
        let named = |w: &crate::headless::FakeWidget| w.a11y_label.as_deref() == Some("People");
        assert!(it.ui.widgets.values().any(named), "{way:?}");
        it.send(vec![
            Op::CloseWindow {
                window: WindowId(1),
            },
            Op::RemoveNode { id: NodeId(1) },
        ]);
        let mut retired = cells(&heard(&mut it.ui)).2;
        // The app ends with its window, and the commands' too.
        retired.retain(|callback| *callback < 100);
        retired.sort();
        assert_eq!(retired, [10, 11], "{way:?}: once each");
    }
}

/// The repair may fail as well. The widget then says that it is of no use, by
/// looking disabled, until a record arrives.
#[test]
fn a_widget_whose_repair_fails_looks_disabled() {
    for way in RECORDS {
        let (kind, ..) = way;
        // A page has no such look: it is quiet.
        if kind == "WebView" {
            continue;
        }
        let mut it = World::new(way, A);
        let look = dump(&it.ui);
        it.send(vec![unreadable("SetRecord", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]]);
        assert_eq!(
            dump(&it.ui),
            look,
            "{way:?}: while the repair is on its way"
        );
        for _ in 0..2 {
            it.send(vec![unreadable("SetRecord", None, Some(1))]);
            assert_eq!(it.refusals(), [[1]], "{way:?}: told each time");
            let off = if let Some(table) = native_table(&it.ui) {
                let mut rows = it.ui.table(table).rows();
                rows.all(|row| !row.enabled)
            } else {
                dump(&it.ui) != look
            };
            assert!(off, "{way:?}: disabled");
        }
        it.send(vec![heal(kind, A, true)]);
        assert_eq!(it.refusals(), [[0; 0]; 0]);
        assert_eq!(dump(&it.ui), look, "{way:?}: and as before again");
        assert!(!it.act(A).is_empty(), "{way:?}");
    }
}

/// What the user selected while nobody listened is undone with the same
/// record; with another one nothing of it is left.
#[test]
fn a_selection_nobody_heard_of_does_not_stay() {
    for way in WAYS {
        let click = |it: &mut World, row: u32| {
            click_name(&mut it.ui, A.names[row as usize], row);
        };
        for (of, maybe, want) in [
            (A, true, vec!["ada"]),
            (C, true, vec![]),
            (C, false, vec![]),
        ] {
            let at = format!("{way:?}, {} {maybe}", of.subject);
            let mut it = World::new(way, A);
            click(&mut it, 0);
            assert_eq!(log(&heard(&mut it.ui)), ["1@1 Selected([\"ada\"])"], "{at}");
            it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
            assert_eq!(it.refusals(), [[1]]);
            click(&mut it, 1);
            assert_eq!(log(&heard(&mut it.ui)), [""; 0], "{at}");
            it.send(vec![set(way.0, of, maybe)]);
            heard(&mut it.ui);
            assert_eq!(selected_titles(&it.ui), want, "{at}");
        }
    }
}

// ---------------------------------------------------------------------------
// The views in the rows

/// `World`, whose view of the row "ada" is a button and that of "bea" a text
/// input.
fn with_views(way: Way) -> (World, Vec<(CellKey, u64)>) {
    let (kind, build_rows, tables) = way;
    let ops = [
        commands(vec![command(A.command, 101), command(C.command, 103)]),
        create(1, kind),
        prop(1, "buildRows", text(build_rows)),
        set(kind, A, false),
        open(1),
    ];
    let mut ui = client_on(tables, &ops);
    let wanted = cells(&heard(&mut ui)).0;
    let whose: Vec<u64> = wanted.iter().map(|(_, factory)| *factory).collect();
    assert_eq!(whose, [10, 11], "{way:?}");
    attach_views(&mut ui, &wanted, 10);
    let it = World {
        ui,
        way,
        batches: 0,
    };
    (it, wanted)
}

/// Build the views of two rows: a button, the node `first`, and a text input.
fn attach_views(ui: &mut HeadlessUi, at: &[(CellKey, u64)], first: u64) {
    for (cell, factory) in at {
        let (kind, id) = match factory % 10 {
            0 => (NodeKind::Button, first),
            _ => (NodeKind::TextInput, first + 1),
        };
        let mut ops = vec![new_node(id, kind), listen(id)];
        if kind == NodeKind::Button {
            ops.push(Op::SetProp {
                id: NodeId(id),
                prop: Prop::Text("Delete".into()),
            });
        }
        ops.push(Op::AttachCell {
            cell: *cell,
            content: NodeId(id),
        });
        apply(ui, &ops);
    }
    heard(ui);
}

fn listen(id: u64) -> Op {
    Op::Listen {
        id: NodeId(id),
        events: EventMask::ALL,
    }
}

/// Each way a user has to a control in a row.
fn use_views(ui: &mut HeadlessUi) -> Vec<String> {
    // A drawn table's headers are buttons too.
    let button = ui.find_by_text("Delete").expect("the button");
    let input = ui.only(WidgetKind::TextInput);
    ui.click_id(button);
    ui.focus(button);
    ui.press_key(WindowId(1), Key::Enter, Modifiers::NONE);
    ui.perform(button, &NativeAction::Click).unwrap();
    ui.perform(input, &NativeAction::SetText("typed".into()))
        .unwrap();
    ui.perform(input, &NativeAction::Submit).unwrap();
    log(&heard(ui))
}

/// The controls in the rows are the widget's as well: a click, Return and an
/// accessibility action on them are for nobody while it is stale, and its own
/// keys too.
#[test]
fn the_controls_in_a_stale_widget_reach_nobody() {
    for way in WAYS {
        let (mut it, wanted) = with_views(way);
        let clean = use_views(&mut it.ui);
        let clicks = clean.iter().filter(|e| e.contains("Clicked")).count();
        assert!(clicks >= 2 && clean.len() >= 4, "{way:?}: {clean:?}");
        it.send(vec![unreadable("SetRecord", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]], "{way:?}");
        assert_eq!(use_views(&mut it.ui), [""; 0], "{way:?}");
        // C: A's views end, once each, and so do their callbacks.
        it.send(vec![heal(way.0, C, false)]);
        let (new, mut released, mut retired) = cells(&heard(&mut it.ui));
        released.sort_by_key(|cell| format!("{cell:?}"));
        retired.sort();
        assert_eq!(released.len(), wanted.len(), "{way:?}");
        assert_eq!(retired, [10, 11], "{way:?}");
        let whose: Vec<u64> = new.iter().map(|(_, factory)| *factory).collect();
        assert_eq!(whose, [30, 31], "{way:?}");
        assert_eq!(cells(&heard(&mut it.ui)), (vec![], vec![], vec![]));
    }
}

/// The same record repairs it as well. Its rows come in full, so their views
/// are new, but for one being typed in, and each is heard once.
#[test]
fn the_controls_in_a_repaired_widget_are_heard_again() {
    for way in WAYS {
        let (mut it, wanted) = with_views(way);
        let clean = use_views(&mut it.ui);
        it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]], "{way:?}");
        assert_eq!(use_views(&mut it.ui), [""; 0], "{way:?}");
        it.send(vec![heal(way.0, A, true)]);
        let (again, released, retired) = cells(&heard(&mut it.ui));
        // A native list or table keeps the view that has the focus.
        let new = if native_table(&it.ui).is_some() { 1 } else { 2 };
        assert_eq!((again.len(), released.len()), (new, new), "{way:?}");
        assert!(released
            .iter()
            .all(|cell| wanted.iter().any(|w| w.0 == *cell)));
        assert_eq!(retired, [0; 0], "{way:?}: their callbacks go on");
        attach_views(&mut it.ui, &again, 20);
        let again: Vec<String> = use_views(&mut it.ui)
            .iter()
            .map(|e| e.replace("20@", "10@").replace("21@", "11@"))
            .collect();
        assert_eq!(again, clean, "{way:?}");
    }
}

/// A view that the client had built for a row of A and attaches once the
/// widget shows C is shown nowhere.
#[test]
fn a_view_attached_too_late_is_shown_nowhere() {
    for way in WAYS {
        let mut it = World::new(way, A);
        // In place of one whose cells are asked for already.
        let (kind, build_rows, tables) = way;
        let ops = [
            commands(vec![command(A.command, 101), command(C.command, 103)]),
            create(1, kind),
            prop(1, "buildRows", text(build_rows)),
            set(kind, A, false),
            open(1),
        ];
        it.ui = client_on(tables, &ops);
        let wanted = cells(&heard(&mut it.ui)).0;
        let late = |id: u64, cell: CellKey| {
            vec![
                new_node(id, NodeKind::Button),
                Op::SetProp {
                    id: NodeId(id),
                    prop: Prop::Text("Delete".into()),
                },
                listen(id),
                Op::AttachCell {
                    cell,
                    content: NodeId(id),
                },
            ]
        };
        // Into a stale one it goes, and is quiet there.
        it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]]);
        it.send(late(10, wanted[0].0));
        let button = it.ui.find_by_text("Delete").expect("the button");
        it.ui.click_id(button);
        assert_eq!(log(&heard(&mut it.ui)), [""; 0], "{way:?}");
        it.send(vec![set(way.0, C, false)]);
        heard(&mut it.ui);
        it.send(late(11, wanted[1].0));
        heard(&mut it.ui);
        assert!(it.ui.find_by_text("Delete").is_none(), "{way:?}");
    }
}

/// Whether the record is surely another one may be in the op that was lost
/// alone: the one that repairs it need not say so again. The user's selection
/// in A is none of another record's, though that has a row of the same key.
#[test]
fn a_repair_is_of_another_record_when_the_lost_one_was() {
    for way in WAYS {
        let b = Record { subject: 2, ..A };
        for sure in [true, false] {
            let mut it = World::new(way, A);
            it.act(A);
            assert_eq!(selected_titles(&it.ui), ["bea"], "{way:?}");
            // The menu, so that the selection is not among what is missing.
            let mut lost = set(way.0, b, !sure);
            if let Op::SetRecord { menu, .. } = &mut lost {
                *menu = vec![MenuEntrySpec::Command("nobody's".into())];
            }
            it.send(vec![lost]);
            assert_eq!(it.refusals(), [[1]]);
            it.send(vec![set(way.0, b, true)]);
            heard(&mut it.ui);
            let want: &[&str] = if sure { &[] } else { &["bea"] };
            assert_eq!(selected_titles(&it.ui), want, "{way:?}, {sure}");
        }
    }
}

/// Edits come in the op of the record too. A true subject makes the views of
/// all the rows new, `maybe` keeps those of the rows that stay.
#[test]
fn an_edit_with_a_subject_says_whether_the_views_stay() {
    for way in WAYS {
        for maybe in [true, false] {
            let (mut it, _) = with_views(way);
            let edit = record(&[("at", Value::Int(1)), ("remove", Value::Int(1))]);
            let op = with(set(way.0, C, maybe), |props| {
                props.retain(|(name, _)| name != "items");
                props.push(("rows".into(), Value::List(vec![edit])));
            });
            it.send(vec![op]);
            let (new, released, retired) = cells(&heard(&mut it.ui));
            let want = if maybe { (0, 1) } else { (1, 2) };
            assert_eq!((new.len(), released.len()), want, "{way:?}, {maybe}");
            assert_eq!(retired, [11], "{way:?}, {maybe}");
            assert_eq!(it.shown(), "ada");
        }
    }
}

/// Edits are of rows that a stale widget may not have: they are passed over,
/// and what they brought is retired once a record arrives.
#[test]
fn edits_do_not_reach_a_stale_widget() {
    for way in WAYS {
        let (mut it, _) = with_views(way);
        it.send(vec![unreadable("SetRecord", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]]);
        let edit = record(&[
            ("at", Value::Int(0)),
            ("insert", Value::List(vec![row_of(way.0, "eve", 50)])),
        ]);
        let op = with(set(way.0, A, true), |props| {
            props.retain(|(name, _)| name != "items");
            props.push(("rows".into(), Value::List(vec![edit])));
        });
        it.send(vec![op]);
        assert_eq!(it.refusals(), [[0; 0]; 0], "{way:?}: no error");
        assert_eq!(on_screen(&it.ui, &["eve"]), "", "{way:?}");
        it.send(vec![heal(way.0, C, false)]);
        let mut retired = cells(&heard(&mut it.ui)).2;
        retired.sort();
        assert_eq!(retired, [10, 11, 50], "{way:?}: once each");
    }
}

/// An open menu is the record's: it closes with the refusal, and nothing can
/// be chosen in it.
#[test]
fn an_open_menu_closes_when_its_widget_gets_stale() {
    for way in RECORDS.into_iter().filter(|way| has_rows(way.0)) {
        let mut it = World::new(way, A);
        assert!(context_click(&mut it.ui, Some("ada")), "{way:?}");
        assert!(it.ui.context_menu_item(&[A.command]).is_some(), "{way:?}");
        it.send(vec![unreadable("SetRecord", None, Some(1))]);
        assert!(it.ui.context_menu_item(&[A.command]).is_none(), "{way:?}");
    }
}

/// A grid of cells has no record: a subject by itself numbers its events, and
/// a lost frame is an error and no more.
#[test]
fn a_cell_grid_is_never_stale() {
    let mut it = World {
        ui: client(&[create(1, "CellGrid"), open(1)]),
        way: ("CellGrid", "", true),
        batches: 0,
    };
    it.send(vec![unreadable("UpdateCells", None, Some(1))]);
    assert_eq!(it.refusals(), [[0; 0]]);
    it.send(vec![prop(1, "subject", Value::Int(7))]);
    assert_eq!(it.refusals(), [[0; 0]; 0]);
    it.send(vec![Op::SetRecord {
        id: NodeId(1),
        subject: 8,
        maybe: false,
        props: vec![],
        menu: vec![],
    }]);
    assert_eq!(it.refusals(), [[0; 0]], "it has none to set");
}

// ---------------------------------------------------------------------------
// The selection of a batch with a refused op

/// Two lists, 1 and 2, of the row "a", in one window.
fn two_lists() -> World {
    let rows = |id| prop(id, "items", Value::List(vec![named_row("a")]));
    let mut ops = vec![create(3, "VStack")];
    for id in [1, 2] {
        ops.extend([
            create(id, "List"),
            prop(id, "selection", text("Multiple")),
            rows(id),
            listen(id),
            slot(3, "children", id),
        ]);
    }
    ops.push(open(3));
    let mut ui = client_on(true, &ops);
    heard(&mut ui);
    World {
        ui,
        way: RECORDS[0],
        batches: 0,
    }
}

fn named_row(key: &str) -> Value {
    record(&[("key", text(key)), ("title", text(key))])
}

fn append(id: u64, at: i64, key: &str) -> Op {
    let edit = [
        ("at", Value::Int(at)),
        ("insert", Value::List(vec![named_row(key)])),
    ];
    prop(id, "rows", Value::List(vec![record(&edit)]))
}

fn select(id: u64, key: &str) -> Op {
    prop(id, "selected", Value::List(vec![text(key)]))
}

fn chosen(events: Vec<AppEvent>) -> Vec<(u64, Vec<String>)> {
    let selected = events.into_iter().filter_map(|event| match event {
        AppEvent::Node {
            id,
            kind: NodeEventKind::Selected(keys),
            ..
        } => Some((id.0, keys)),
        _ => None,
    });
    selected.collect()
}

/// A selection and the row it is of are one change, wherever an op between
/// them or beside them is refused.
#[test]
fn a_selection_with_its_row_outlives_a_refusal_in_the_batch() {
    let bad = [
        Op::RemoveNode { id: NodeId(9999) },
        unreadable("ShowToast", None, None),
    ];
    for bad in bad {
        for place in 0..3 {
            let mut it = two_lists();
            let mut ops = vec![select(1, "b"), append(1, 1, "b")];
            ops.insert(place, bad.clone());
            it.send(ops);
            assert_eq!(chosen(heard(&mut it.ui)), [], "{bad:?} at {place}");
            assert_eq!(selected_titles(&it.ui), ["b"], "{bad:?} at {place}");
        }
    }
}

/// A selection is settled when its batch ends, refusal or not: a row that
/// comes with the next one is not selected by it.
#[test]
fn a_refusal_does_not_join_two_batches() {
    let mut it = two_lists();
    let bad = Op::RemoveNode { id: NodeId(9999) };
    it.send(vec![bad, select(1, "b")]);
    it.send(vec![append(1, 1, "b")]);
    assert_eq!(chosen(heard(&mut it.ui)), [(1, vec![])]);
    assert_eq!(selected_titles(&it.ui), [""; 0]);
}

/// Nor does it hold up what another list says.
#[test]
fn a_refusal_delays_no_report_of_another_list() {
    let mut it = two_lists();
    it.send(vec![Op::RemoveNode { id: NodeId(9999) }]);
    let batch = vec![select(2, "nobody")];
    it.ui.core().handle().post_ops(batch).expect("it runs");
    assert_eq!(chosen(heard(&mut it.ui)), [(2, vec![])]);
}

// ---------------------------------------------------------------------------
// What the third review of wire 26 found

/// `op` with every part `Null`.
fn empty(op: Op) -> Op {
    with(op, |props| {
        for (_, value) in props {
            *value = Value::Null;
        }
    })
}

/// A part that is `Null` is empty: it is never what the record before had.
#[test]
fn a_null_part_is_empty() {
    for way in RECORDS {
        for maybe in [false, true] {
            let mut it = World::new(way, A);
            let clean = it.act(A);
            assert!(!clean.is_empty(), "{way:?}");
            it.send(vec![empty(set(way.0, C, maybe))]);
            assert_eq!(it.refusals(), [[0; 0]; 0], "{way:?}");
            assert_eq!(it.shown(), "", "{way:?}, {maybe}");
            if has_rows(way.0) || way.0 == "Select" {
                assert_eq!(selected_titles(&it.ui), [""; 0], "{way:?}, {maybe}");
            }
            if way.0 == "WebView" {
                let told = format!("{:?}", it.ui.widgets);
                assert!(!told.contains("a.example"), "{way:?}");
            }
        }
    }
}

/// So it is where the rows come as edits: `Null` is no rows.
#[test]
fn null_edits_are_no_rows() {
    for way in WAYS {
        for stale in [false, true] {
            let mut it = World::new(way, A);
            if stale {
                it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
                assert_eq!(it.refusals(), [[1]]);
            }
            let op = with(set(way.0, C, true), |props| {
                props.retain(|(name, _)| name != "items");
                props.push(("rows".into(), Value::Null));
            });
            it.send(vec![op]);
            assert_eq!(it.refusals(), [[0; 0]; 0], "{way:?}, {stale}");
            assert_eq!(it.shown(), "", "{way:?}, {stale}");
        }
    }
}

/// What acts on a widget's record is refused while the widget is stale: it is
/// meant for the one that did not arrive. Every such prop of every kind.
#[test]
fn nothing_acts_on_a_stale_widget() {
    let mut acts = Vec::new();
    for way in RECORDS {
        let spec = lookup(way.0).unwrap();
        for p in spec.props {
            if !p.stream || spec.part(p.name).is_some() {
                continue;
            }
            let value = match p.name {
                "scrollTo" => record(&[("key", text("bea"))]),
                "reload" => Value::Bool(true),
                _ => text("message for C"),
            };
            acts.push((way.0, p.name));
            let mut it = World::new(way, A);
            let bad = unreadable("SetContextMenu", None, Some(1));
            it.send(vec![bad, prop(1, p.name, value.clone())]);
            assert_eq!(it.refusals(), [vec![1], vec![]], "{way:?}, {}", p.name);
            it.send(vec![prop(1, p.name, value.clone())]);
            assert_eq!(it.refusals(), [[0; 0]], "{way:?}, {}", p.name);
            it.send(vec![heal(way.0, C, false), prop(1, p.name, value)]);
            assert_eq!(it.refusals(), [[0; 0]; 0], "{way:?}, {}", p.name);
        }
    }
    for one in [
        ("WebView", "postMessage"),
        ("WebView", "reload"),
        ("List", "scrollTo"),
    ] {
        assert!(acts.contains(&one), "{one:?} of {acts:?}");
    }
}

/// The page of A never gets the message for C.
#[test]
fn a_message_for_a_refused_page_reaches_no_other() {
    let mut it = World::new(("WebView", "", true), A);
    // What the backend is told when `ops` are carried out.
    let mut told = |ops: Vec<Op>| {
        it.batches += 1;
        let id = BatchId {
            generation: 1,
            number: it.batches,
        };
        let ops = [vec![Op::Batch { id }], ops].concat();
        it.ui.core().handle().post_ops(ops).expect("it runs");
        let batch = it.ui.core().flush();
        let told = format!("{batch:?}");
        it.ui.apply_mutations(batch);
        told
    };
    let message = || prop(1, "postMessage", text("message for C"));
    let mut lost = set("WebView", C, false);
    if let Op::SetRecord { menu, .. } = &mut lost {
        *menu = vec![MenuEntrySpec::Command("nobody's".into())];
    }
    assert!(!told(vec![lost, message()]).contains("message for C"));
    let healed = told(vec![heal("WebView", C, false), message()]);
    assert!(healed.contains("message for C"), "{healed}");
}

/// A selection waits for the rows that its batch writes later, but not past
/// another whole record: it was made in the one before.
#[test]
fn a_selection_does_not_wait_past_a_whole_record() {
    for way in WAYS {
        let mut it = World::new(way, A);
        // A row of the same key.
        let b = Record { subject: 2, ..A };
        let op = with(set(way.0, b, false), |props| {
            props.push(("selected".into(), Value::List(vec![text("bea")])));
        });
        it.send(vec![
            select(1, "ada"),
            op,
            prop(1, "rows", Value::List(vec![])),
        ]);
        assert_eq!(it.refusals(), [[0; 0]; 0], "{way:?}");
        assert_eq!(selected_titles(&it.ui), ["bea"], "{way:?}");
        // One that comes after the record still waits for its row.
        let mut it = World::new(way, A);
        let edit = record(&[
            ("at", Value::Int(2)),
            ("insert", Value::List(vec![row_of(way.0, "eve", 50)])),
        ]);
        let eve = prop(1, "rows", Value::List(vec![edit]));
        it.send(vec![set(way.0, b, false), select(1, "eve"), eve]);
        assert_eq!(it.refusals(), [[0; 0]; 0], "{way:?}");
        assert_eq!(selected_titles(&it.ui), ["eve"], "{way:?}");
    }
}

/// A client that cannot tell whether it is another record says nothing of the
/// selection: it stays where its row does. One that can, clears it.
#[test]
fn a_selection_stays_in_what_may_be_the_same_record() {
    for way in WAYS {
        for (names, maybe, want) in [
            (A.names, true, vec!["bea"]),
            (["bea", "cyd"], true, vec!["bea"]),
            (C.names, true, vec![]),
            (A.names, false, vec![]),
        ] {
            let mut it = World::new(way, A);
            it.act(A);
            assert_eq!(selected_titles(&it.ui), ["bea"], "{way:?}");
            let next = Record {
                subject: 2,
                names,
                ..A
            };
            it.send(vec![set(way.0, next, maybe)]);
            heard(&mut it.ui);
            assert_eq!(selected_titles(&it.ui), want, "{way:?}, {names:?}, {maybe}");
        }
    }
}

/// Where the core cannot tell what was lost, a client that holds no selection
/// need not name one: the user's stays.
#[test]
fn a_repair_may_leave_out_a_selection_the_client_does_not_hold() {
    for way in WAYS {
        let mut it = World::new(way, A);
        it.act(A);
        it.send(vec![unreadable("SetRecord", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]], "{way:?}");
        // It may have been of another record, so nothing of A stays; but it
        // is accepted.
        it.send(vec![set(way.0, A, true)]);
        assert_eq!(it.refusals(), [[0; 0]; 0], "{way:?}");
        assert_eq!(selected_titles(&it.ui), ["bea"], "{way:?}");
        // One that was sent and lost has to come.
        it.send(vec![unreadable(
            "SetCompositeProp",
            Some("selected"),
            Some(1),
        )]);
        assert_eq!(it.refusals(), [[1]], "{way:?}");
        it.send(vec![set(way.0, A, true)]);
        assert_eq!(it.refusals(), [[1]], "{way:?}: selected is missing");
    }
}

/// A date or a colour that the client does not hold may be left out of a record
/// that may be the same one: the user's stays. Of another one it has to come.
#[test]
fn a_value_the_client_does_not_hold_may_be_left_out() {
    let mut ways = 0;
    for way in RECORDS {
        let left_out = |maybe| {
            let mut op = set(way.0, Record { subject: 2, ..A }, maybe);
            let Op::SetRecord { props, .. } = &mut op else {
                unreachable!("it is a record")
            };
            props.retain(|(name, _)| name != "value");
            op
        };
        if left_out(true) == set(way.0, Record { subject: 2, ..A }, true) {
            continue;
        }
        ways += 1;
        for maybe in [false, true] {
            let mut it = World::new(way, A);
            let id = BatchId {
                generation: 1,
                number: 1,
            };
            let ops = vec![Op::Batch { id }, left_out(maybe)];
            it.ui.core().handle().post_ops(ops).unwrap();
            let told = heard(&mut it.ui);
            let refused = matches!(
                &told[..],
                [AppEvent::Rejected {
                    error: OpError::BadRecord(_),
                    ..
                }]
            );
            assert_eq!(
                (refused, told.is_empty()),
                (!maybe, maybe),
                "{way:?}: {told:?}"
            );
        }
    }
    assert!(ways >= 4, "{ways} pickers");
}

fn texts_told(events: Vec<AppEvent>) -> Vec<(u64, u64, String)> {
    let texts = events.into_iter().filter_map(|event| match event {
        AppEvent::Node {
            id,
            seq,
            kind: NodeEventKind::TextChanged { text, .. },
            ..
        } => Some((id.0, seq, text)),
        _ => None,
    });
    texts.collect()
}

/// What the user types in a row's editor while its widget is stale is told to
/// nobody, and is taken back: when the widget is healed, whichever record does
/// that, or when the client writes to the editor.
#[test]
fn an_editor_loses_what_was_typed_while_stale() {
    let (mut stayed, mut gone) = (0, 0);
    for way in WAYS {
        for (of, maybe, answered) in [(A, true, false), (A, true, true), (C, false, false)] {
            let at = format!("{way:?}, {}, {answered}", of.subject);
            let (mut it, _) = with_views(way);
            let input = it.ui.only(WidgetKind::TextInput);
            it.ui.focus(input);
            it.ui.type_text(input, "heard");
            assert_eq!(
                texts_told(heard(&mut it.ui)),
                [(11, 1, "heard".into())],
                "{at}"
            );
            it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
            it.ui.type_text(input, "typ");
            it.ui.type_text(input, "typed while stale");
            let shown = |ui: &HeadlessUi, text: &str| ui.texts().iter().any(|t| t == text);
            assert!(shown(&it.ui, "typed while stale"), "{at}");
            if answered {
                // To the last edit that it heard: it knows of no other.
                it.send(vec![Op::SetText {
                    id: NodeId(11),
                    text: "HEARD".into(),
                    seq: 1,
                }]);
                assert!(shown(&it.ui, "HEARD"), "{at}");
                it.ui.type_text(input, "typed again");
            }
            assert_eq!(texts_told(heard(&mut it.ui)), [], "{at}");
            it.send(vec![heal(way.0, of, maybe)]);
            it.send(vec![]);
            assert_eq!(texts_told(heard(&mut it.ui)), [], "{at}");
            let typed = ["typ", "typed while stale", "typed again"];
            assert!(!typed.iter().any(|t| shown(&it.ui, t)), "{at}");
            if !shown(&it.ui, if answered { "HEARD" } else { "heard" }) {
                // All rows are built anew, and the client builds the editor.
                gone += 1;
                continue;
            }
            stayed += 1;
            assert_eq!(of.subject, A.subject, "{at}");
            // The next edit is the second that it hears.
            it.ui.type_text(input, "after");
            let told = texts_told(heard(&mut it.ui));
            assert_eq!(told, [(11, 2, "after".into())], "{at}");
        }
    }
    assert!(
        stayed >= 4 && stayed + gone == 3 * WAYS.len(),
        "{stayed}, {gone}"
    );
}

/// The same for each kind of control, below a sidebar (they stay, whatever
/// record comes): a primitive and a composite, given a value or none.
#[test]
fn a_control_shows_again_what_it_did_before() {
    let field = |name: &str| CompositeKind::named(name);
    let set = |id, name: &str, value| Op::SetCompositeProp {
        id: NodeId(id),
        name: name.into(),
        value,
    };
    let of = |id, prop| Op::SetProp {
        id: NodeId(id),
        prop,
    };
    let (text, on) = (|t: &str| Value::Text(t.into()), Value::Bool(true));
    let controls = [
        NodeKind::TextInput,
        NodeKind::Checkbox,
        NodeKind::Slider,
        NodeKind::TextInput,
        NodeKind::Checkbox,
        NodeKind::Composite(field("TextInput")),
        NodeKind::Composite(field("Checkbox")),
        NodeKind::Composite(field("Slider")),
        NodeKind::Composite(field("TextInput")),
        NodeKind::Composite(field("Checkbox")),
    ];
    let values = vec![
        of(20, Prop::Text("given".into())),
        of(21, Prop::Checked(true)),
        of(22, Prop::Value(0.5)),
        set(25, "text", text("given")),
        set(26, "checked", on),
        set(27, "value", Value::Number(0.5)),
    ];
    for (of, maybe) in [(A, true), (C, false)] {
        let mut ops = vec![
            commands(vec![command(A.command, 101), command(C.command, 103)]),
            create(1, "Sidebar"),
            self::set("Sidebar", A, false),
            new_node(2, NodeKind::Column),
        ];
        for (id, kind) in (20..).zip(controls) {
            ops.extend([
                new_node(id, kind),
                listen(id),
                Op::InsertChild {
                    parent: NodeId(2),
                    child: NodeId(id),
                    before: None,
                },
            ]);
        }
        ops.extend(values.clone());
        ops.push(Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "footerAction".into(),
            child: NodeId(2),
            before: None,
        });
        ops.push(open(1));
        let mut it = World {
            ui: client_on(WAYS[0].2, &ops),
            way: WAYS[0],
            batches: 0,
        };
        heard(&mut it.ui);
        let state = |ui: &HeadlessUi| {
            let mut all: Vec<_> = (ui.widgets.iter())
                .filter(|(_, w)| {
                    use WidgetKind::{Checkbox, Slider, TextInput};
                    matches!(w.kind, TextInput | Checkbox | Slider)
                })
                .map(|(id, w)| (*id, w.kind, w.text.clone(), w.checked, w.value))
                .collect();
            all.sort_by_key(|w| w.0);
            all
        };
        let use_all = |ui: &mut HeadlessUi, typed: &str| {
            for (id, kind, _, _, value) in state(ui) {
                match kind {
                    WidgetKind::TextInput => ui.type_text(id, typed),
                    WidgetKind::Checkbox => ui.perform(id, &NativeAction::Toggle).unwrap(),
                    _ => ui.set_slider(id, 0.9 - value),
                };
            }
        };
        let before = state(&it.ui);
        assert_eq!(before.len(), controls.len());
        it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]]);
        use_all(&mut it.ui, "a");
        use_all(&mut it.ui, "b");
        use_all(&mut it.ui, "c");
        let changed = state(&it.ui);
        assert!(before.iter().zip(&changed).all(|(a, b)| a != b));
        it.send(vec![heal("Sidebar", of, maybe)]);
        assert_eq!(state(&it.ui), before);
        assert_eq!(log(&heard(&mut it.ui)), [""; 0]);
        // They are heard again, and the client's writes count.
        use_all(&mut it.ui, "d");
        let told = heard(&mut it.ui);
        assert_eq!(log(&told).len(), controls.len(), "{told:?}");
        let seqs: Vec<u64> = texts_told(told).iter().map(|t| t.1).collect();
        assert_eq!(seqs, [1; 4]);
    }
}

/// The date and time pickers, each with a value.
const PICKERS: [(&str, &str); 3] = [
    ("DatePicker", "2026-09-01"),
    ("TimePicker", "01:01"),
    ("DateTimePicker", "2026-09-01T01:01"),
];

/// A client whose window shows the picker `kind`, the platform's or a drawn one.
fn picker(kind: &'static str, native: bool, value: Value) -> World {
    let ops = [
        create(1, kind),
        a_value(value, false),
        listen(1),
        prop(1, "a11yLabel", text("When")),
        open(1),
    ];
    let mut ui = client_on(native, &ops);
    heard(&mut ui);
    World {
        ui,
        way: (kind, "", native),
        batches: 0,
    }
}

fn a_value(value: Value, maybe: bool) -> Op {
    Op::SetRecord {
        id: NodeId(1),
        subject: 1,
        maybe,
        props: vec![("value".into(), value)],
        menu: Vec::new(),
    }
}

/// What a picker shows: the native one's date, or the drawn one's texts.
fn picker_shows(ui: &HeadlessUi) -> String {
    let mut native = ui.widgets.values().filter_map(|w| w.wave6.date);
    match native.next() {
        Some(date) => date.to_string(),
        None => ui.texts().join(" "),
    }
}

/// A date that the user picks while the picker itself is stale goes the same way,
/// also where the client gave none.
#[test]
fn a_date_picked_while_stale_is_taken_back() {
    for (kind, given) in PICKERS {
        for native in [true, false] {
            for value in [text(given), Value::Null] {
                for refused_again in [false, true] {
                    let at = format!("{kind}, {native}, {value:?}, {refused_again}");
                    let mut it = picker(kind, native, value.clone());
                    let before = picker_shows(&it.ui);
                    it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
                    assert_eq!(it.refusals(), [[1]], "{at}");
                    assert_eq!(it.act(A), [""; 0], "{at}");
                    assert_ne!(picker_shows(&it.ui), before, "{at}");
                    if refused_again {
                        // It looks disabled from then on.
                        it.send(vec![unreadable("SetRecord", None, Some(1))]);
                        assert_eq!(it.refusals(), [[1]], "{at}");
                    }
                    // What was refused has to be there: the value as the client
                    // has it.
                    let mut repair = a_value(value.clone(), true);
                    if !refused_again {
                        repair = with(repair, Vec::clear);
                    }
                    it.send(vec![repair]);
                    assert_eq!(picker_shows(&it.ui), before, "{at}");
                    assert_eq!(log(&heard(&mut it.ui)), [""; 0], "{at}");
                    // The same date again is a change, and is heard.
                    assert_eq!(it.act(A).len(), 1, "{at}");
                }
            }
        }
    }
}

/// Without a refusal: a picker whose value the client takes away shows today, or
/// the time now, as one that never had any. The date it had is a change again.
#[test]
fn a_picker_whose_value_is_taken_away_shows_now() {
    for (kind, given) in PICKERS {
        for native in [true, false] {
            let at = format!("{kind}, {native}");
            let mut it = picker(kind, native, Value::Null);
            let unset = picker_shows(&it.ui);
            let first = it.act(A);
            assert_eq!(first.len(), 1, "{at}");
            let picked = picker_shows(&it.ui);
            assert_ne!(picked, unset, "{at}");
            it.send(vec![prop(1, "value", Value::Null)]);
            assert_eq!(picker_shows(&it.ui), unset, "{at}");
            assert_eq!(log(&heard(&mut it.ui)), [""; 0], "{at}");
            assert_eq!(it.act(A), first, "{at}");
            assert_eq!(picker_shows(&it.ui), picked, "{at}");
            it.send(vec![prop(1, "value", text(given))]);
            assert_ne!(picker_shows(&it.ui), unset, "{at}");
            it.send(vec![prop(1, "value", Value::Null)]);
            assert_eq!(picker_shows(&it.ui), unset, "{at}");
        }
    }
}

/// So does one that is disabled, or hidden, before the user is done.
#[test]
fn a_picker_without_a_value_drops_an_edit_it_cannot_write() {
    let hide = |hidden| Op::SetProp {
        id: NodeId(1),
        prop: Prop::Hidden(hidden),
    };
    for (kind, _) in PICKERS {
        for ops in [
            vec![prop(1, "enabled", Value::Bool(false))],
            vec![hide(true), hide(false)],
        ] {
            let mut it = picker(kind, false, Value::Null);
            let unset = picker_shows(&it.ui);
            it.send(vec![prop(1, "commit", text("OnEnd"))]);
            assert_eq!(it.act(A), [""; 0], "{kind}");
            assert_ne!(picker_shows(&it.ui), unset, "{kind}");
            for op in ops {
                it.send(vec![op]);
            }
            assert_eq!(picker_shows(&it.ui), unset, "{kind}");
            assert_eq!(log(&heard(&mut it.ui)), [""; 0], "{kind}");
        }
    }
}

/// A select in a stale widget that then becomes stale itself: what was selected
/// before the first refusal comes back, whichever is repaired first.
#[test]
fn a_selection_in_a_stale_widget_outlives_a_refusal_of_its_own() {
    let of_two = |props: Vec<(String, Value)>, maybe| Op::SetRecord {
        id: NodeId(2),
        subject: 1,
        maybe,
        props,
        menu: Vec::new(),
    };
    let items = || {
        (
            "items".to_string(),
            Value::List(["a", "b", "c"].map(text).into()),
        )
    };
    for inner_first in [true, false] {
        for touched in [true, false] {
            let at = format!("{inner_first}, {touched}");
            let ops = [
                commands(vec![command(A.command, 101), command(C.command, 103)]),
                create(1, "Sidebar"),
                self::set("Sidebar", A, false),
                create(2, "Select"),
                of_two(vec![items(), ("selected".into(), Value::Int(1))], false),
                listen(2),
                Op::InsertSlotChild {
                    parent: NodeId(1),
                    slot: "footerAction".into(),
                    child: NodeId(2),
                    before: None,
                },
                open(1),
            ];
            let mut it = World {
                ui: client_on(true, &ops),
                way: WAYS[0],
                batches: 0,
            };
            heard(&mut it.ui);
            let select = it.ui.only(WidgetKind::Select);
            let shown = |ui: &HeadlessUi| ui.widget(select).selected;
            assert_eq!(shown(&it.ui), 1, "{at}");
            it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
            assert_eq!(it.refusals(), [[1]], "{at}");
            if touched {
                it.ui.select(select, 2);
            }
            it.send(vec![unreadable("SetCompositeProp", Some("items"), Some(2))]);
            assert_eq!(it.refusals(), [[2]], "{at}");
            it.ui.select(select, 0);
            assert_eq!(shown(&it.ui), 0, "{at}");
            let mut repairs = [of_two(vec![items()], true), heal("Sidebar", A, true)];
            if !inner_first {
                repairs.reverse();
            }
            for repair in repairs {
                it.send(vec![repair]);
            }
            assert_eq!(shown(&it.ui), 1, "{at}");
            assert_eq!(log(&heard(&mut it.ui)), [""; 0], "{at}");
            it.ui.select(select, 2);
            assert_eq!(log(&heard(&mut it.ui)).len(), 1, "{at}");
        }
    }
}

/// A list there, the platform's or a drawn one, tells nobody of it either.
#[test]
fn a_lists_selection_in_a_stale_widget_is_undone_as_well() {
    let of_two = |props: &mut Vec<(String, Value)>| {
        props.push(("selected".into(), Value::List(vec![text("cyd")])));
    };
    let inner = |maybe| {
        let Op::SetRecord { props, menu, .. } = with(self::set("List", C, maybe), of_two) else {
            unreachable!("it is a record")
        };
        Op::SetRecord {
            id: NodeId(2),
            subject: C.subject,
            maybe,
            props,
            menu,
        }
    };
    for (native, inner_first) in [(true, true), (true, false), (false, true), (false, false)] {
        let at = format!("{native}, {inner_first}");
        let ops = [
            commands(vec![command(A.command, 101), command(C.command, 103)]),
            create(1, "Sidebar"),
            self::set("Sidebar", A, false),
            create(2, "List"),
            prop(2, "selection", text("Single")),
            inner(false),
            listen(2),
            Op::InsertSlotChild {
                parent: NodeId(1),
                slot: "footerAction".into(),
                child: NodeId(2),
                before: None,
            },
            open(1),
        ];
        let mut it = World {
            ui: client_on(native, &ops),
            way: ("List", "", native),
            batches: 0,
        };
        heard(&mut it.ui);
        assert_eq!(selected_titles(&it.ui), ["cyd"], "{at}");
        it.send(vec![unreadable("SetContextMenu", None, Some(1))]);
        assert_eq!(it.refusals(), [[1]], "{at}");
        click_name(&mut it.ui, "dan", 1);
        assert_eq!(selected_titles(&it.ui), ["dan"], "{at}");
        it.send(vec![unreadable("SetContextMenu", None, Some(2))]);
        assert_eq!(it.refusals(), [[2]], "{at}");
        // The client holds its selection, and leaves it out.
        let own = with(inner(true), |props| {
            props.retain(|(name, _)| name != "selected")
        });
        let mut repairs = [own, heal("Sidebar", A, true)];
        if !inner_first {
            repairs.reverse();
        }
        for repair in repairs {
            it.send(vec![repair]);
        }
        assert_eq!(selected_titles(&it.ui), ["cyd"], "{at}");
        assert_eq!(log(&heard(&mut it.ui)), [""; 0], "{at}");
    }
}

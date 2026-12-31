//! Version 16's golden bytes (`WAVE6.md` §2): one message of each new
//! family, and the patch of every vector of appendix B. The encoding is the
//! protocol: these bytes change only with [`PROTOCOL_VERSION`].
//!
//! Each case is checked both ways: the value encodes to the bytes, and the
//! bytes decode to the value.

use super::super::{
    AppEvent, CallbackId, CellRequest, CommandGroupSpec, CommandSpec, MenuEntrySpec, NodeEventKind,
    NodeId, NodeKind, Op, OpError, StandardCommandsSpec, ToolbarItemRoleSpec, ToolbarItemSpec,
    PROTOCOL_VERSION,
};
use super::{decode, encode, WireError};
use crate::protocol::*;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt::Debug;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `value` encodes as `want`, and `want` decodes as `value`.
fn pin<T: Serialize + DeserializeOwned + PartialEq + Debug>(name: &str, value: &T, want: &str) {
    let bytes = encode(value).unwrap();
    assert_eq!(hex(&bytes), want, "{name}: the bytes of {value:?}");
    assert_eq!(&decode::<T>(&bytes).unwrap(), value, "{name}: decoded");
}

fn black() -> ColorValue {
    Rgba::rgb(0, 0, 0).into()
}

fn white() -> ColorValue {
    Rgba::rgb(255, 255, 255).into()
}

/// The reserved paints 0 to 3. Their colours do not matter to the vectors;
/// these are fixed so the bytes are.
fn reserved() -> Vec<(u32, CellPaint)> {
    let mut cursor = CellPaint::new(white());
    cursor.background = Some(black());
    let mut selection = CellPaint::new(white());
    selection.background = Some(SystemColor::Accent.into());
    let mut unfocused = CellPaint::new(black());
    unfocused.background = Some(SystemColor::SecondaryLabel.into());
    vec![
        (PAINT_DEFAULT, CellPaint::new(black())),
        (PAINT_CURSOR, cursor),
        (PAINT_SELECTION, selection),
        (PAINT_SELECTION_UNFOCUSED, unfocused),
    ]
}

fn run(row: u16, column: u16, columns: u16, text: &str) -> CellRun {
    CellRun::new(row, column, columns, text, RunShape::Single, PAINT_DEFAULT)
}

fn patch(
    revision: u64,
    base: Option<u64>,
    size: (u16, u16),
    top_line: u64,
    history: (u64, u64),
) -> CellPatch {
    let mut p = CellPatch::new(revision, base, size, top_line);
    p.history = CellHistory::new(history.0, history.1);
    p
}

/// A snapshot: the reserved paints, no cursor, no selection.
fn snapshot(revision: u64, size: (u16, u16), top_line: u64, history: (u64, u64)) -> CellPatch {
    let mut p = patch(revision, None, size, top_line, history);
    p.paints = reserved();
    p.cursor = CursorPatch::Hidden;
    p.selection = Some(Vec::new());
    p
}

/// Appendix B: each vector's patches, by name. The history is given where
/// a vector leaves it out, consistently with its lines.
fn appendix_b() -> Vec<(&'static str, CellPatch)> {
    let mut out = Vec::new();

    // B1. Write, scroll, write: 4 × 3, revision 7 at line 10.
    let mut b1 = patch(8, Some(7), (4, 3), 11, (0, 14));
    b1.shift = Some(CellShift::new(0, 3, 1));
    b1.runs = vec![run(1, 0, 1, "A"), run(2, 0, 1, "B")];
    out.push(("B1", b1));

    // B2. A jump into history, then a write below the viewport.
    let mut b2 = patch(9, Some(8), (4, 3), 3, (0, 14));
    b2.runs = vec![run(0, 0, 2, "h3"), run(1, 0, 2, "h4"), run(2, 0, 2, "h5")];
    b2.cursor = CursorPatch::Hidden;
    out.push(("B2", b2));
    out.push(("B2 then", patch(10, Some(9), (4, 3), 3, (0, 15))));

    // B3. Resize from the end of B1, 4 × 3 to 5 × 2.
    let mut b3 = snapshot(9, (5, 2), 12, (0, 14));
    b3.runs = vec![run(0, 0, 1, "A"), run(1, 0, 1, "B"), run(1, 4, 1, "x")];
    b3.cursor = CursorPatch::At(CellCursor::new(1, 4));
    out.push(("B3", b3));

    // B4. Narrow over wide: one row of 4 cells, `世x·`.
    let b4 = |r: CellRun| {
        let mut p = patch(2, Some(1), (4, 1), 0, (0, 1));
        p.runs = vec![r];
        p
    };
    out.push(("B4 n", b4(run(0, 0, 2, "n"))));
    out.push(("B4 m", b4(run(0, 0, 2, " m"))));
    out.push((
        "B4 é",
        b4(CellRun::new(
            0,
            0,
            2,
            "e\u{301}",
            RunShape::Cluster { occupied: 1 },
            PAINT_DEFAULT,
        )),
    ));
    out.push((
        "B4 界",
        b4(CellRun::new(0, 2, 2, "界", RunShape::Wide, PAINT_DEFAULT)),
    ));

    // B5. Theme change, and a reused paint id: `ok··` in paint 4, green.
    let green = || CellPaint::new(Rgba::rgb(0, 128, 0));
    let red = || CellPaint::new(Rgba::rgb(192, 0, 0));
    let mut theme = patch(21, Some(20), (4, 1), 50, (0, 51));
    theme.paints = reserved();
    theme.paints.push((4, green()));
    out.push(("B5 theme", theme));
    let mut scrolled = patch(22, Some(21), (4, 1), 51, (0, 52));
    scrolled.paints = vec![(4, red())];
    scrolled.runs = vec![CellRun::new(0, 0, 2, "no", RunShape::Single, 4)];
    out.push(("B5 scrolled", scrolled));
    let mut back = patch(23, Some(22), (4, 1), 50, (0, 52));
    back.paints = vec![(4, green())];
    back.runs = vec![CellRun::new(0, 0, 2, "ok", RunShape::Single, 4)];
    out.push(("B5 back", back));
    let mut grown = snapshot(24, (4, 2), 50, (0, 52));
    grown.paints.push((4, green()));
    grown.paints.push((5, red()));
    grown.runs = vec![
        CellRun::new(0, 0, 2, "ok", RunShape::Single, 4),
        CellRun::new(1, 0, 2, "no", RunShape::Single, 5),
    ];
    out.push(("B5 grown", grown));

    // B6. A missing base: one row of 4 cells.
    let mut skipped = patch(9, Some(8), (4, 1), 0, (0, 1));
    skipped.runs = vec![run(0, 2, 1, "c")];
    out.push(("B6 rejected", skipped));
    let mut snap = snapshot(9, (4, 1), 0, (0, 1));
    snap.runs = vec![run(0, 0, 3, "abc")];
    out.push(("B6 snapshot", snap));
    let mut next = patch(10, Some(9), (4, 1), 0, (0, 1));
    next.runs = vec![run(0, 3, 1, "d")];
    out.push(("B6 next", next));
    out
}

/// The bytes of [`appendix_b`]'s patches, each sent as
/// `Mutation::UpdateCells` to widget 7.
const APPENDIX_B_BYTES: [&str; 15] = [
    // B1
    "1d2f0708010704030b000e00010003020201000101410000020001014200000000",
    // B2
    "1d2f07090108040303000e0000030000020268330000010002026834000002000202683500000100",
    // B2 then
    "1d2f070a0109040303000f0000000000",
    // B3
    "1d2f07090005020c000e040000000000ff00000000000100ffffffff0100000000ff000000000200ffffffff010105000000000300000000ff0101010000000000030000010141000001000101420000010401017800000201040000010100",
    // B4 n
    "1d2f070201010401000001000001000002016e00000000",
    // B4 m
    "1d2f07020101040100000100000100000202206d00000000",
    // B4 é
    "1d2f0702010104010000010000010000020365cc810201000000",
    // B4 界
    "1d2f07020101040100000100000100020203e7958c01000000",
    // B5 theme
    "1d2f071501140401320033050000000000ff00000000000100ffffffff0100000000ff000000000200ffffffff010105000000000300000000ff010101000000000400008000ff000000000000000000",
    // B5 scrolled
    "1d2f071601150401330034010400c00000ff00000000000001000002026e6f00040000",
    // B5 back
    "1d2f071701160401320034010400008000ff00000000000001000002026f6b00040000",
    // B5 grown
    "1d2f0718000402320034060000000000ff00000000000100ffffffff0100000000ff000000000200ffffffff010105000000000300000000ff010101000000000400008000ff00000000000500c00000ff00000000000002000002026f6b0004010002026e6f0005010100",
    // B6 rejected
    "1d2f070901080401000001000001000201016300000000",
    // B6 snapshot
    "1d2f0709000401000001040000000000ff00000000000100ffffffff0100000000ff000000000200ffffffff010105000000000300000000ff010101000000000001000003036162630000010100",
    // B6 next
    "1d2f070a01090401000001000001000301016400000000",
];

#[test]
fn every_appendix_b_patch_has_golden_bytes() {
    let vectors = appendix_b();
    assert_eq!(vectors.len(), APPENDIX_B_BYTES.len());
    for ((name, p), want) in vectors.into_iter().zip(APPENDIX_B_BYTES) {
        let message = Mutation::UpdateCells {
            id: WidgetId(7),
            patch: Box::new(p),
        };
        pin(name, &message, want);
    }
}

/// The snapshots of appendix B are snapshots: they carry the reserved
/// paints, a stated cursor and a stated selection, and no shift.
#[test]
fn appendix_b_snapshots_state_everything() {
    for (name, p) in appendix_b() {
        if p.is_snapshot() {
            let ids: Vec<u32> = p.paints.iter().map(|(id, _)| *id).collect();
            assert!(ids.starts_with(&[0, 1, 2, 3]), "{name}: reserved paints");
            assert_ne!(p.cursor, CursorPatch::Unchanged, "{name}: cursor");
            assert!(p.selection.is_some(), "{name}: selection");
            assert!(p.shift.is_none(), "{name}: no shift in a snapshot");
        }
    }
}

fn table_model() -> TableModel {
    let mut name = TableColumnSpec::new(ColumnId(1), "Name", 120.0);
    name.sortable = true;
    let mut model = TableModel::new(vec![name], 24.0);
    model.semantics = TableSemantics::Table;
    model.header = true;
    model.selection = TableSelection::Multiple;
    model.sort = Some(TableSort::new(ColumnId(1), SortDirection::Descending));
    model
}

fn date_time() -> DateTime {
    DateTime::new(
        Date::new(2026, 1, 15).unwrap(),
        Time::new(9, 30, 0).unwrap(),
    )
}

/// `value`'s bytes, after checking that they decode to it.
fn bytes<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: &T) -> Vec<u8> {
    let bytes = encode(value).unwrap();
    assert_eq!(&decode::<T>(&bytes).unwrap(), value, "round trip");
    bytes
}

/// One message of each family the backend protocol gained, encoded (and
/// checked to decode to itself).
fn backend_cases() -> Vec<(&'static str, Vec<u8>)> {
    let t = WidgetId(3);
    let row = RowRef::new(7, Some(RowId(8)));
    let cell = CellKey::new(t, RowId(8), ColumnId(1), 2);
    let mut cell_text = TableCell::text("Ada");
    cell_text.icon = Some(TableIcon::Symbol("person".into()));
    cell_text.hosted = Some(HostedCell::new(2, 40.0, 20.0, HostedPlacement::Trailing));
    let gradient = LinearGradient::new(
        (0.0, 0.0),
        (1.0, 0.0),
        vec![
            GradientStop::new(0.0, Rgba::rgb(255, 0, 0)),
            GradientStop::new(1.0, Rgba::rgb(0, 0, 255)),
        ],
    );
    let look = TableLook::new(
        white(),
        RowLook::new(white(), black(), SystemColor::SecondaryLabel),
    );
    let enc = |m: &Mutation| bytes(m);
    let ev = |e: &Event| bytes(e);
    let pr = |p: &Prop| bytes(p);
    vec![
        (
            "Prop::TableModel",
            pr(&Prop::TableModel(Box::new(table_model()))),
        ),
        (
            "Prop::TableLook",
            pr(&Prop::TableLook(Some(Box::new(look)))),
        ),
        ("Prop::TableActivates", pr(&Prop::TableActivates(true))),
        (
            "Create under TableCell",
            enc(&Mutation::Create {
                id: WidgetId(9),
                kind: WidgetKind::Switch,
                parent: NativeParent::TableCell(cell),
                props: Vec::new(),
                before: None,
            }),
        ),
        (
            "Mutation::EditRows",
            enc(&Mutation::EditRows {
                id: t,
                revision: 7,
                edit: RowEdit::Reset {
                    count: 11,
                    held: vec![(RowId(8), 5)],
                },
                anchor: AnchorRule::KeepRow(RowId(8)),
            }),
        ),
        (
            "Mutation::PutRows",
            enc(&Mutation::PutRows {
                id: t,
                rows: vec![TableRow::new(RowId(8), 5, 24.0, vec![cell_text])],
            }),
        ),
        (
            "Mutation::SelectRows",
            enc(&Mutation::SelectRows {
                id: t,
                ranges: vec![RowRange::new(2, 3).unwrap()],
                lead: Some(4),
            }),
        ),
        (
            "Mutation::RowLocated",
            enc(&Mutation::RowLocated {
                id: t,
                request: 1,
                revision: 7,
                row: Some(row),
            }),
        ),
        (
            "Event::RowsVisible",
            ev(&Event::RowsVisible {
                id: t,
                revision: 1,
                rows: RowRange::new(0, 10).unwrap(),
            }),
        ),
        (
            "Event::RowSelectIntent",
            ev(&Event::RowSelectIntent {
                id: t,
                intent: SelectIntent::Move {
                    step: RowStep::PageDown(9),
                    extend: true,
                },
            }),
        ),
        (
            "Event::RowsActivated",
            ev(&Event::RowsActivated {
                id: t,
                revision: 4,
                targets: ActivationTargets::Row(row),
            }),
        ),
        (
            "Event::LocateRow",
            ev(&Event::LocateRow {
                id: t,
                request: 1,
                query: RowQuery::Name {
                    text: "H".into(),
                    after: None,
                },
            }),
        ),
        (
            "Prop::DateLimits",
            pr(&Prop::DateLimits {
                min: Some(date_time()),
                max: None,
            }),
        ),
        (
            "Event::DateChanged",
            ev(&Event::DateChanged {
                id: t,
                value: date_time(),
            }),
        ),
        ("Prop::WellColor", pr(&Prop::WellColor(Rgba::rgb(1, 2, 3)))),
        (
            "Event::ColorChanged",
            ev(&Event::ColorChanged {
                id: t,
                color: Rgba::rgb(1, 2, 3),
                committed: true,
            }),
        ),
        ("Prop::Gradient", pr(&Prop::Gradient(Some(gradient)))),
        (
            "Prop::AccessibilityRange",
            pr(&Prop::AccessibilityRange(Some(Box::new(
                AccessibilityRange::new(0.5, 0.0, 1.0, 0.1).text("50%"),
            )))),
        ),
        (
            "Event::AccessibilityAdjusted",
            ev(&Event::AccessibilityAdjusted { id: t, value: 0.6 }),
        ),
        (
            "Prop::CellMetrics",
            pr(&Prop::CellMetrics(CellMetrics::new(8.0, 16.0, 12.0, 13.0))),
        ),
        ("Mutation::PasteCells", enc(&Mutation::PasteCells { id: t })),
        (
            "Event::CellComposition",
            ev(&Event::CellComposition {
                id: t,
                text: "にほ".into(),
                caret: 2,
            }),
        ),
        (
            "Event::CellSnapshotRequested",
            ev(&Event::CellSnapshotRequested {
                id: t,
                have: Some(7),
            }),
        ),
        (
            "Event::CellSelectRequested",
            ev(&Event::CellSelectRequested {
                id: t,
                start: TextPoint::new(10, 0),
                end: TextPoint::new(11, 4),
            }),
        ),
        (
            "Key::Insert",
            ev(&Event::KeyDown {
                id: t,
                key: Key::Insert,
                modifiers: Modifiers::SHIFT,
            }),
        ),
    ]
}

#[test]
fn version_16_backend_families_have_golden_bytes() {
    let want: [&str; 25] = [
        // Prop::TableModel
        "1d44010101044e616d650000f04200000000000001010100020000000000c04100000000010101",
        // Prop::TableLook
        "1d450100ffffffff00ffffffff00000000ff010100ffffffff00000000ff010100ffffffff00000000ff010100ffffffff00000000ff010100ffffffff00000000ff010100ffffffff00000000ff010100ffffffff00000000ff010100ffffffff0000000000ffffffff000000000000000000000000",
        // Prop::TableActivates
        "1d4601",
        // Create under TableCell
        "1d02090a04030801020000",
        // Mutation::EditRows
        "1d280307020b0108050108",
        // Mutation::PutRows
        "1d29030108050000c0410101034164610001010101010106706572736f6e00000102000020420000a04100000000",
        // Mutation::SelectRows
        "1d2c030102030104",
        // Mutation::RowLocated
        "1d2e03010701070108",
        // Event::RowsVisible
        "1d280301000a",
        // Event::RowSelectIntent
        "1d2b0301030901",
        // Event::RowsActivated
        "1d2c030400070108",
        // Event::LocateRow
        "1d2d030101014800",
        // Prop::DateLimits
        "1d4801d41f010f091e0000",
        // Event::DateChanged
        "1d3403d41f010f091e00",
        // Prop::WellColor
        "1d4b010203ff",
        // Event::ColorChanged
        "1d3503010203ff01",
        // Prop::Gradient
        "1d4e0100000000000000000000803f000000000200000000ff0000ff0000803f0000ffff",
        // Prop::AccessibilityRange
        "1d4f01000000000000e03f0000000000000000000000000000f03f9a9999999999b93f03353025",
        // Event::AccessibilityAdjusted
        "1d3603333333333333e33f",
        // Prop::CellMetrics
        "1d5000000041000080410000404100005041",
        // Mutation::PasteCells
        "1d3003",
        // Event::CellComposition
        "1d380306e381abe381bb02",
        // Event::CellSnapshotRequested
        "1d3b030107",
        // Event::CellSelectRequested
        "1d3c030a000b04",
        // Key::Insert
        "1d0f031001",
    ];
    let cases = backend_cases();
    assert_eq!(cases.len(), want.len());
    for ((name, bytes), want) in cases.iter().zip(want) {
        assert_eq!(hex(bytes), want, "{name}");
    }
}

/// The other row mutations decode to what was encoded.
#[test]
fn version_16_backend_families_round_trip() {
    let t = WidgetId(3);
    let values: Vec<Mutation> = vec![
        Mutation::EditRows {
            id: t,
            revision: 2,
            edit: RowEdit::Move {
                from: 1,
                count: 2,
                to: 5,
            },
            anchor: AnchorRule::StartIfAtStart,
        },
        Mutation::ScrollToRow {
            id: t,
            index: 400,
            align: RowAlign::Center,
        },
        Mutation::ReleaseRows {
            id: t,
            rows: vec![RowId(1), RowId(2)],
        },
        Mutation::ForgetRowHeights { id: t },
    ];
    for v in &values {
        bytes(v);
    }
}

/// One op and one event of each family the ops vocabulary gained.
#[test]
fn version_16_op_families_have_golden_bytes() {
    let mut new_contact = CommandSpec::new("contact.new", "New", CallbackId(1));
    // The macOS primary modifier on every host, so the bytes do not depend
    // on where the test runs.
    new_contact.shortcut = Some(Shortcut::primary_for('n', crate::theme::Platform::MacOS));
    let ops = vec![
        Op::ShowAlert {
            id: 1,
            window: Some(WindowId(1)),
            options: AlertOptions::new("Delete?")
                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
        },
        Op::SetCommands {
            commands: vec![new_contact],
            groups: vec![(
                CommandGroupSpec::File,
                vec![
                    MenuEntrySpec::Command("contact.new".into()),
                    MenuEntrySpec::Submenu {
                        title: "Recent".into(),
                        entries: Vec::new(),
                    },
                ],
            )],
            standard: StandardCommandsSpec::ALL,
        },
        Op::SetToolbar {
            window: WindowId(1),
            items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
                "contact.new".into(),
            ))],
        },
        Op::UpdateCells {
            id: NodeId(4),
            frame: CellFrame::new(vec![
                CellEdit::Scroll {
                    top: 0,
                    bottom: 24,
                    by: 3,
                },
                CellEdit::Put {
                    row: 23,
                    column: 0,
                    text: "$ ".into(),
                    style: CellStyle::new().foreground(Ansi::Green).bold(),
                },
                CellEdit::Cursor(Some(CellCursor::new(23, 2))),
            ]),
        },
        Op::AttachCell {
            cell: CellKey::new(WidgetId(3), RowId(8), ColumnId(1), 2),
            content: NodeId(5),
        },
        Op::CreateNode {
            id: NodeId(4),
            kind: NodeKind::CellGrid,
        },
    ];
    let events = vec![
        AppEvent::Alert {
            id: 1,
            button: Some(0),
            suppressed: false,
        },
        AppEvent::Command {
            id: "contact.new".into(),
            callback: CallbackId(1),
            window: Some(WindowId(1)),
            row_menu: None,
        },
        AppEvent::CallbacksRetired {
            callbacks: vec![CallbackId(1), CallbackId(2)],
        },
        AppEvent::Node {
            id: NodeId(2),
            seq: 0,
            subject: 0,
            kind: NodeEventKind::CellsWanted(vec![CellRequest::new(
                CellKey::new(WidgetId(3), RowId(8), ColumnId(1), 2),
                CallbackId(9),
            )]),
        },
        AppEvent::Node {
            id: NodeId(4),
            seq: 0,
            subject: 0,
            kind: NodeEventKind::CellInput(CellInput::Key {
                key: Key::ArrowUp,
                modifiers: Modifiers::NONE,
            }),
        },
        AppEvent::Rejected {
            error: OpError::UnknownCommand("contact.nope".into()),
            batch: None,
            op: 0,
            node: None,
            request: None,
            lost: 0,
            stale: Vec::new(),
            name: String::new(),
        },
    ];
    let want_ops = "1d060f010101000744656c6574653f00020644656c657465030643616e63656c0200000014010b636f6e746163742e6e6577034e6577000100016e08000100000001010102000b636f6e746163742e6e65770206526563656e7400010101160101000b636f6e746163742e6e6577001b04030200180600170002242001020001000000000000050117020000011c0308010205000415";
    let want_events = "1d060401010000070b636f6e746163742e6e657701010100080201020002000017010308010209000400001901090003130c636f6e746163742e6e6f706500000000000000";
    pin("ops", &ops, want_ops);
    pin("events", &events, want_events);
}

/// A message of version 15, which had none of these messages, is refused
/// by its version, in both directions.
#[test]
fn a_version_15_message_is_refused() {
    let refused = WireError::Version { found: 15 };
    let mut old = encode(&vec![Op::Focus { id: NodeId(1) }]).unwrap();
    old[0] = 15;
    assert_eq!(decode::<Vec<Op>>(&old), Err(refused.clone()));
    let mut old = encode(&Event::Clicked { id: WidgetId(5) }).unwrap();
    old[0] = 15;
    assert_eq!(decode::<Event>(&old), Err(refused.clone()));
    let mut old = encode(&Mutation::Destroy { id: WidgetId(5) }).unwrap();
    old[0] = 15;
    assert_eq!(decode::<Mutation>(&old), Err(refused));
    // A tag version 15 did not have is not one now either: the next
    // Mutation after PasteCells (48) is malformed.
    assert!(matches!(
        decode::<Mutation>(&[PROTOCOL_VERSION as u8, 49, 1]),
        Err(WireError::Malformed(_))
    ));
}

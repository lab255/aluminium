//! Version 16's payload goldens: every variant wave 6 added to `Prop`,
//! `Mutation`, `Event`, `Op`, `AppEvent` and `NodeEventKind`, with every
//! field set and **no two fields of a message equal**, pinned to its bytes.
//!
//! The tag tests pin only a variant's first byte, and the family goldens
//! one message per family; here a swapped field (`ShowFileDialog`'s `id`
//! and `window`, `RowMenuRequested`'s `x` and `y`) changes the bytes, so a
//! peer built from another field order fails a test. Numbers count up
//! through each message (11, 12, 13, ...; 1.5, 2.75, ...) so that every
//! field is told apart.
//!
//! [`every_wave6_variant_has_payload_bytes`] also checks that the samples
//! cover each enum's wave 6 variants, by their tags.

use super::super::{
    AppEvent, CallbackId, CellRequest, ColumnLayout, CommandGroupSpec, CommandRoleSpec,
    CommandSpec, DialogSpec, DismissalSpec, MenuEntrySpec, NodeEventKind, NodeId, NodeKind, Op,
    OpError, RowMenuChoice, StandardCommandsSpec, ToastActionSpec, ToastSpec, ToolbarItemRoleSpec,
    ToolbarItemSpec,
};
use super::tags::{
    index_app_event, index_event, index_mutation, index_node_event_kind, index_op, index_prop,
};
use super::{decode, encode};
use crate::protocol::*;
use std::collections::BTreeSet;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

const T: WidgetId = WidgetId(3);

fn rgba(r: u8) -> Rgba {
    Rgba::new(r, r + 1, r + 2, r + 3)
}

fn date_time(base: u8) -> DateTime {
    DateTime::new(
        Date::new(2000 + i32::from(base), base % 12 + 1, base % 28 + 1).unwrap(),
        Time::new(base % 24, base % 60 + 1, base % 60 + 2).unwrap(),
    )
}

fn row_look(base: u8) -> RowLook {
    RowLook::new(rgba(base), rgba(base + 10), rgba(base + 20))
}

fn table_model() -> TableModel {
    let mut name = TableColumnSpec::new(ColumnId(11), "Name", 120.5);
    name.min = 40.25;
    name.max = Some(300.75);
    name.align = TextAlign::End;
    name.resizable = false;
    name.sortable = true;
    let mut model = TableModel::new(vec![name], 24.5);
    model.semantics = TableSemantics::Table;
    model.header = true;
    model.reorderable_columns = false;
    model.selection = TableSelection::Multiple;
    model.activation = RowActivation::SingleClick;
    model.style = TableStyle::Sidebar;
    model.separators = RowSeparators::Alternating;
    model.row_gap = 2.25;
    model.sort = Some(TableSort::new(ColumnId(12), SortDirection::Descending));
    model
}

fn table_look() -> TableLook {
    let mut look = TableLook::new(rgba(10), row_look(20));
    look.header = row_look(30);
    look.hovered = row_look(40);
    look.selected = row_look(50);
    look.selected_unfocused = row_look(60);
    look.disabled = row_look(70);
    look.alternate = row_look(80);
    look.separator = rgba(90).into();
    look.separator_width = 1.5;
    look.border = rgba(100).into();
    look.border_width = 2.75;
    look.corner_radius = 6.5;
    look.row_radius = 4.25;
    look
}

fn table_row() -> TableRow {
    let mut cell = TableCell::text("Ada");
    cell.detail = "Engineer".into();
    cell.text_lines = 2;
    cell.detail_lines = 3;
    cell.truncation = Truncation::Middle;
    cell.detail_truncation = Truncation::End;
    cell.icon = Some(TableIcon::Symbol("person".into()));
    cell.digits = true;
    cell.tone = CellTone::Secondary;
    cell.hosted = Some(HostedCell::new(14, 40.5, 20.25, HostedPlacement::Fill));
    let mut row = TableRow::new(RowId(11), 12, 28.5, vec![cell]);
    row.enabled = false;
    row.label = "Ada Lovelace".into();
    row.help = "A row".into();
    row.identifier = "row.ada".into();
    row
}

fn cell_key() -> CellKey {
    CellKey::new(WidgetId(21), RowId(22), ColumnId(23), 24)
}

fn cell_patch() -> CellPatch {
    let mut paint = CellPaint::new(rgba(30));
    paint.background = Some(rgba(40).into());
    paint.bold = true;
    paint.italic = false;
    paint.underline = Underline::Curly;
    paint.strikethrough = true;
    let mut cursor = CellCursor::new(17, 18);
    cursor.shape = CursorShape::Bar;
    cursor.wide = true;
    cursor.blink = false;
    let mut patch = CellPatch::new(11, Some(12), (80, 24), 13);
    patch.history = CellHistory::new(14, 15);
    patch.paints = vec![(5, paint)];
    patch.shift = Some(CellShift::new(2, 20, -3));
    patch.runs = vec![CellRun::new(
        6,
        7,
        8,
        "界",
        RunShape::Cluster { occupied: 2 },
        5,
    )];
    patch.cursor = CursorPatch::At(cursor);
    patch.selection = Some(vec![CellSpan::new(9, 10, 16)]);
    patch
}

fn command() -> CommandSpec {
    let mut c = CommandSpec::new("contact.new", "New", CallbackId(31));
    c.icon = Some(Icon::Add);
    c.shortcut = Some(Shortcut::primary_for('n', crate::theme::Platform::MacOS));
    c.role = CommandRoleSpec::Destructive;
    c.enabled = false;
    c.checked = Some(true);
    c.help = "Add a contact".into();
    c.confirm = Some(AlertOptions::new("Sure?"));
    c
}

fn cell_style() -> CellStyle {
    let mut s = CellStyle::new()
        .foreground(CellColor::Indexed(201))
        .background(CellColor::Rgba(rgba(50)));
    s.bold = true;
    s.dim = false;
    s.italic = true;
    s.underline = Underline::Double;
    s.strikethrough = false;
    s.inverse = true;
    s.hidden = false;
    s
}

fn props() -> Vec<(&'static str, Prop)> {
    vec![
        (
            "Prop::TableModel",
            Prop::TableModel(Box::new(table_model())),
        ),
        (
            "Prop::TableLook",
            Prop::TableLook(Some(Box::new(table_look()))),
        ),
        ("Prop::TableActivates", Prop::TableActivates(true)),
        ("Prop::DateValue", Prop::DateValue(date_time(11))),
        (
            "Prop::DateLimits",
            Prop::DateLimits {
                min: Some(date_time(12)),
                max: Some(date_time(13)),
            },
        ),
        (
            "Prop::DateParts",
            Prop::DateParts(DateParts::TimeWithSeconds),
        ),
        ("Prop::DateStyle", Prop::DateStyle(DateStyle::Calendar)),
        ("Prop::WellColor", Prop::WellColor(rgba(11))),
        ("Prop::WellAlpha", Prop::WellAlpha(true)),
        ("Prop::WellUpdate", Prop::WellUpdate(ColorUpdate::OnCommit)),
        (
            "Prop::Gradient",
            Prop::Gradient(Some(LinearGradient::new(
                (0.125, 0.25),
                (0.75, 0.875),
                vec![
                    GradientStop::new(0.0, rgba(11)),
                    GradientStop::new(0.5, rgba(21)),
                ],
            ))),
        ),
        (
            "Prop::AccessibilityRange",
            Prop::AccessibilityRange(Some(Box::new(
                AccessibilityRange::new(0.5, 0.25, 1.5, 0.125).text("50%"),
            ))),
        ),
        (
            "Prop::CellMetrics",
            Prop::CellMetrics(CellMetrics::new(8.5, 16.25, 12.75, 13.5)),
        ),
        ("Prop::CellInput", Prop::CellInput(true)),
        ("Prop::OptionAsMeta", Prop::OptionAsMeta(true)),
    ]
}

fn mutations() -> Vec<(&'static str, Mutation)> {
    vec![
        (
            "Mutation::EditRows Splice",
            Mutation::EditRows {
                id: T,
                revision: 11,
                edit: RowEdit::Splice {
                    at: 12,
                    removed: 13,
                    inserted: 14,
                },
                anchor: AnchorRule::KeepOffset,
            },
        ),
        (
            "Mutation::EditRows Move",
            Mutation::EditRows {
                id: T,
                revision: 21,
                edit: RowEdit::Move {
                    from: 22,
                    count: 23,
                    to: 24,
                },
                anchor: AnchorRule::KeepRow(RowId(25)),
            },
        ),
        (
            "Mutation::EditRows Reset",
            Mutation::EditRows {
                id: T,
                revision: 31,
                edit: RowEdit::Reset {
                    count: 32,
                    held: vec![(RowId(33), 34), (RowId(35), 36)],
                },
                anchor: AnchorRule::StartIfAtStart,
            },
        ),
        (
            "Mutation::PutRows",
            Mutation::PutRows {
                id: T,
                rows: vec![table_row()],
            },
        ),
        (
            "Mutation::ReleaseRows",
            Mutation::ReleaseRows {
                id: T,
                rows: vec![RowId(11), RowId(12)],
            },
        ),
        (
            "Mutation::ForgetRowHeights",
            Mutation::ForgetRowHeights { id: T },
        ),
        (
            "Mutation::SelectRows",
            Mutation::SelectRows {
                id: T,
                ranges: vec![
                    RowRange::new(11, 12).unwrap(),
                    RowRange::new(30, 4).unwrap(),
                ],
                lead: Some(13),
            },
        ),
        (
            "Mutation::ScrollToRow",
            Mutation::ScrollToRow {
                id: T,
                index: 11,
                align: RowAlign::End,
            },
        ),
        (
            "Mutation::RowLocated",
            Mutation::RowLocated {
                id: T,
                request: 11,
                revision: 12,
                row: Some(RowRef::new(13, Some(RowId(14)))),
            },
        ),
        (
            "Mutation::UpdateCells",
            Mutation::UpdateCells {
                id: T,
                patch: Box::new(cell_patch()),
            },
        ),
        ("Mutation::PasteCells", Mutation::PasteCells { id: T }),
    ]
}

fn events() -> Vec<(&'static str, Event)> {
    vec![
        (
            "Event::RowsVisible",
            Event::RowsVisible {
                id: T,
                revision: 11,
                rows: RowRange::new(12, 13).unwrap(),
            },
        ),
        (
            "Event::RowWanted",
            Event::RowWanted {
                id: T,
                revision: 11,
                index: 12,
            },
        ),
        (
            "Event::RowSelectionChanged",
            Event::RowSelectionChanged {
                id: T,
                revision: 11,
                ranges: vec![RowRange::new(12, 13).unwrap()],
                lead: Some(RowRef::new(14, Some(RowId(15)))),
            },
        ),
        (
            "Event::RowSelectIntent",
            Event::RowSelectIntent {
                id: T,
                intent: SelectIntent::Move {
                    step: RowStep::PageUp(11),
                    extend: true,
                },
            },
        ),
        (
            "Event::RowsActivated",
            Event::RowsActivated {
                id: T,
                revision: 11,
                targets: ActivationTargets::Ranges(vec![
                    RowRange::new(12, 13).unwrap(),
                    RowRange::new(14, 15).unwrap(),
                ]),
            },
        ),
        (
            "Event::LocateRow",
            Event::LocateRow {
                id: T,
                request: 11,
                query: RowQuery::Identifier {
                    text: "row.ada".into(),
                    after: Some(RowId(12)),
                },
            },
        ),
        (
            "Event::RowMenuRequested",
            Event::RowMenuRequested {
                id: T,
                revision: 11,
                row: Some(RowRef::new(12, Some(RowId(13)))),
                x: 1.5,
                y: 2.75,
            },
        ),
        (
            "Event::RowHeld",
            Event::RowHeld {
                id: T,
                row: RowId(11),
                held: true,
            },
        ),
        (
            "Event::TableTypeSelect",
            Event::TableTypeSelect {
                id: T,
                text: "ad".into(),
            },
        ),
        (
            "Event::ColumnResized",
            Event::ColumnResized {
                id: T,
                column: ColumnId(11),
                width: 140.5,
            },
        ),
        (
            "Event::ColumnMoved",
            Event::ColumnMoved {
                id: T,
                column: ColumnId(11),
                to: 12,
            },
        ),
        (
            "Event::SortRequested",
            Event::SortRequested {
                id: T,
                column: ColumnId(11),
            },
        ),
        (
            "Event::DateChanged",
            Event::DateChanged {
                id: T,
                value: date_time(11),
            },
        ),
        (
            "Event::ColorChanged",
            Event::ColorChanged {
                id: T,
                color: rgba(11),
                committed: true,
            },
        ),
        (
            "Event::AccessibilityAdjusted",
            Event::AccessibilityAdjusted {
                id: T,
                value: 0.625,
            },
        ),
        (
            "Event::CellText",
            Event::CellText {
                id: T,
                text: "ls".into(),
            },
        ),
        (
            "Event::CellComposition",
            Event::CellComposition {
                id: T,
                text: "にほ".into(),
                caret: 11,
            },
        ),
        (
            "Event::CellPaste",
            Event::CellPaste {
                id: T,
                text: "echo".into(),
            },
        ),
        (
            "Event::CellScrolled",
            Event::CellScrolled { id: T, line: 11.5 },
        ),
        (
            "Event::CellSnapshotRequested",
            Event::CellSnapshotRequested {
                id: T,
                have: Some(11),
            },
        ),
        (
            "Event::CellSelectRequested",
            Event::CellSelectRequested {
                id: T,
                start: TextPoint::new(11, 12),
                end: TextPoint::new(13, 14),
            },
        ),
    ]
}

fn ops() -> Vec<(&'static str, Op)> {
    let options = FileDialogOptions {
        title: "Open".into(),
        allowed_extensions: vec!["txt".into()],
        default_filename: Some("a.txt".into()),
        multiple: true,
        directories: false,
        message: Some("why".into()),
        ..FileDialogOptions::default()
    };
    let mut dialog = DialogSpec::new(
        "Rename",
        vec![AlertButton::new("OK").role(ButtonRole::Default)],
    );
    dialog.dismissal = DismissalSpec::EscapeOnly;
    dialog.toolbar = ModalToolbar::Active;
    let mut toast = ToastSpec::new("saved", "Saved");
    toast.action = Some(ToastActionSpec::new("Undo", CallbackId(15)));
    toast.timeout_ms = 16;
    let mut search = ToolbarItemSpec::new(ToolbarItemRoleSpec::Search {
        id: "find".into(),
        placeholder: "Find".into(),
        text: "ada".into(),
    });
    search.placement = Some(ToolbarPlacement::Secondary);
    vec![
        (
            "Op::ShowAlert",
            Op::ShowAlert {
                id: 11,
                window: Some(WindowId(12)),
                options: AlertOptions::new("Delete?").message("For ever"),
            },
        ),
        (
            "Op::ShowFileDialog",
            Op::ShowFileDialog {
                id: 11,
                window: WindowId(12),
                kind: FileDialogKind::Save,
                options,
            },
        ),
        (
            "Op::ShowDialog",
            Op::ShowDialog {
                id: 11,
                window: WindowId(12),
                dialog,
                content: NodeId(13),
            },
        ),
        ("Op::CloseDialog", Op::CloseDialog { id: 11 }),
        (
            "Op::ShowToast",
            Op::ShowToast {
                window: WindowId(12),
                toast,
            },
        ),
        (
            "Op::SetCommands",
            Op::SetCommands {
                commands: vec![command()],
                groups: vec![(
                    CommandGroupSpec::Custom("Tools".into()),
                    vec![
                        MenuEntrySpec::Command("contact.new".into()),
                        MenuEntrySpec::Separator,
                        MenuEntrySpec::Submenu {
                            title: "Recent".into(),
                            entries: vec![MenuEntrySpec::Command("contact.open".into())],
                        },
                    ],
                )],
                standard: StandardCommandsSpec {
                    edit: true,
                    window: false,
                    quit: true,
                },
            },
        ),
        (
            "Op::SetCommandState",
            Op::SetCommandState {
                command: "contact.new".into(),
                enabled: true,
                checked: Some(false),
            },
        ),
        (
            "Op::SetToolbar",
            Op::SetToolbar {
                window: WindowId(12),
                items: vec![
                    search,
                    ToolbarItemSpec::new(ToolbarItemRoleSpec::Choice {
                        id: "view".into(),
                        options: vec![("List".into(), Some(Icon::Search)), ("Grid".into(), None)],
                        selected: 13,
                    }),
                    ToolbarItemSpec::new(ToolbarItemRoleSpec::FlexibleSpace),
                ],
            },
        ),
        (
            "Op::SetContextMenu",
            Op::SetContextMenu {
                id: NodeId(13),
                entries: vec![
                    MenuEntrySpec::Command("contact.new".into()),
                    MenuEntrySpec::Separator,
                ],
            },
        ),
        (
            "Op::SetWindowTitle",
            Op::SetWindowTitle {
                window: WindowId(12),
                title: "Contacts".into(),
            },
        ),
        (
            "Op::SetWindowAppearance",
            Op::SetWindowAppearance {
                window: WindowId(12),
                appearance: WindowAppearance::Dark,
            },
        ),
        (
            "Op::FocusWindow",
            Op::FocusWindow {
                window: WindowId(12),
            },
        ),
        (
            "Op::UpdateCells",
            Op::UpdateCells {
                id: NodeId(13),
                frame: CellFrame::new(vec![
                    CellEdit::Put {
                        row: 11,
                        column: 12,
                        text: "$ ".into(),
                        style: cell_style(),
                    },
                    CellEdit::Clear {
                        row: 13,
                        first: 14,
                        end: 15,
                    },
                    CellEdit::Scroll {
                        top: 16,
                        bottom: 17,
                        by: -18,
                    },
                    CellEdit::Wrapped {
                        row: 19,
                        wrapped: true,
                    },
                    CellEdit::Resize {
                        columns: 81,
                        rows: 25,
                    },
                    CellEdit::Cursor(Some(CellCursor::new(20, 21))),
                    CellEdit::ClearAll,
                    CellEdit::ClearHistory,
                    CellEdit::ReplaceHistory(vec![CellLine::new(
                        vec![("old".into(), CellStyle::new().foreground(Ansi::Magenta))],
                        true,
                    )]),
                    CellEdit::Title("vim".into()),
                    CellEdit::Echo,
                ]),
            },
        ),
        (
            "Op::AttachCell",
            Op::AttachCell {
                cell: cell_key(),
                content: NodeId(13),
            },
        ),
    ]
}

fn app_events() -> Vec<(&'static str, AppEvent)> {
    vec![
        (
            "AppEvent::Alert",
            AppEvent::Alert {
                id: 11,
                button: Some(12),
                suppressed: true,
            },
        ),
        (
            "AppEvent::FileDialog",
            AppEvent::FileDialog {
                id: 11,
                paths: vec!["/tmp/a.txt".into(), "/tmp/résumé.txt".into()],
            },
        ),
        (
            "AppEvent::Dialog",
            AppEvent::Dialog {
                id: 11,
                action: Some(12),
            },
        ),
        (
            "AppEvent::Command",
            AppEvent::Command {
                id: "contact.new".into(),
                callback: CallbackId(11),
                window: Some(WindowId(12)),
                row_menu: Some(RowMenuChoice::new(
                    NodeId(13),
                    14,
                    vec!["a".into(), "b".into()],
                )),
            },
        ),
        (
            "AppEvent::CallbacksRetired",
            AppEvent::CallbacksRetired {
                callbacks: vec![CallbackId(11), CallbackId(12)],
            },
        ),
        (
            "AppEvent::ToolbarSearch",
            AppEvent::ToolbarSearch {
                window: WindowId(12),
                item: "find".into(),
                text: "ada".into(),
            },
        ),
        (
            "AppEvent::ToolbarChoice",
            AppEvent::ToolbarChoice {
                window: WindowId(12),
                item: "view".into(),
                selected: 13,
            },
        ),
        (
            "AppEvent::ToastAction",
            AppEvent::ToastAction {
                window: WindowId(12),
                id: "saved".into(),
                callback: CallbackId(11),
            },
        ),
        (
            "AppEvent::Undeliverable",
            AppEvent::Undeliverable {
                event: "FileDialog".into(),
                error: "no".into(),
            },
        ),
    ]
}

fn node_events() -> Vec<(&'static str, NodeEventKind)> {
    let mut pointer =
        PointerEvent::new(T, PointerPhase::Down, 1.5, 2.75).button(Some(PointerButton::Secondary));
    pointer.modifiers = Modifiers::SHIFT;
    vec![
        ("NodeEventKind::Pointer", NodeEventKind::Pointer(pointer)),
        (
            "NodeEventKind::DateChanged",
            NodeEventKind::DateChanged(date_time(11)),
        ),
        (
            "NodeEventKind::ColorChanged",
            NodeEventKind::ColorChanged {
                color: rgba(11),
                committed: true,
            },
        ),
        (
            "NodeEventKind::SortRequested",
            NodeEventKind::SortRequested {
                column: "name".into(),
                direction: SortDirection::Descending,
            },
        ),
        (
            "NodeEventKind::ColumnsChanged",
            NodeEventKind::ColumnsChanged(vec![
                ColumnLayout::new("name", 120.5),
                ColumnLayout::new("mail", 200.25),
            ]),
        ),
        (
            "NodeEventKind::CellsWanted",
            NodeEventKind::CellsWanted(vec![CellRequest::new(cell_key(), CallbackId(31))]),
        ),
        (
            "NodeEventKind::CellsReleased",
            NodeEventKind::CellsReleased(vec![cell_key()]),
        ),
        (
            "NodeEventKind::CellInput Pointer",
            NodeEventKind::CellInput(CellInput::Pointer(CellPointer::new(
                CellPointerAction::Move {
                    held: Some(PointerButton::Primary),
                },
                11,
                12,
                Modifiers::SHIFT,
            ))),
        ),
        (
            "NodeEventKind::CellInput Key",
            NodeEventKind::CellInput(CellInput::Key {
                key: Key::Insert,
                modifiers: Modifiers::SHIFT,
            }),
        ),
        (
            "NodeEventKind::CellsResized",
            NodeEventKind::CellsResized {
                columns: 81,
                rows: 25,
            },
        ),
        ("NodeEventKind::CellsCleared", NodeEventKind::CellsCleared),
        (
            "NodeEventKind::AccessibilityAdjusted",
            NodeEventKind::AccessibilityAdjusted(0.75),
        ),
        (
            "NodeEventKind::RowMenuShown",
            NodeEventKind::RowMenuShown(vec!["a".into(), "b".into()]),
        ),
    ]
}

/// Every sample, encoded, after checking that its bytes decode to it.
fn encoded() -> Vec<(&'static str, String)> {
    fn one<T>(name: &'static str, value: &T) -> (&'static str, String)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let bytes = encode(value).unwrap();
        assert_eq!(&decode::<T>(&bytes).unwrap(), value, "{name}: round trip");
        (name, hex(&bytes))
    }
    let mut out = Vec::new();
    out.extend(props().iter().map(|(n, v)| one(n, v)));
    out.extend(mutations().iter().map(|(n, v)| one(n, v)));
    out.extend(events().iter().map(|(n, v)| one(n, v)));
    out.extend(ops().iter().map(|(n, v)| one(n, v)));
    out.extend(app_events().iter().map(|(n, v)| one(n, v)));
    out.extend(node_events().iter().map(|(n, v)| one(n, v)));
    out.push(one(
        "NodeKind::CellGrid",
        &Op::CreateNode {
            id: NodeId(11),
            kind: NodeKind::CellGrid,
        },
    ));
    out.extend(
        [
            OpError::UnknownCommand("contact.nope".into()),
            OpError::DuplicateRequest(11),
            OpError::WrongKind {
                id: NodeId(11),
                expected: NodeKind::CellGrid,
            },
            OpError::Unsupported("Op::ShowToast".into()),
        ]
        .into_iter()
        .map(|error| {
            one(
                "OpError",
                &AppEvent::Rejected {
                    error,
                    batch: None,
                    op: 0,
                    node: None,
                    request: None,
                    lost: 0,
                    stale: Vec::new(),
                    name: String::new(),
                },
            )
        }),
    );
    out
}

const GOLDEN: &[(&str, &str)] = &[
    (
        "Prop::TableModel",
        "1c4401010b044e616d650000f1420000214201006096430200010100020101020000c44100001040010c01",
    ),
    (
        "Prop::TableLook",
        "1c4501000a0b0c0d001e1f20210028292a2b00323334350014151617001e1f20210028292a2b0028292a2b0032333435003c3d3e3f0032333435003c3d3e3f0046474849003c3d3e3f0046474849005051525300464748490050515253005a5b5c5d0050515253005a5b5c5d0064656667005a5b5c5d0000c03f0064656667000030400000d04000008840",
    ),
    (
        "Prop::TableActivates",
        "1c4601",
    ),
    (
        "Prop::DateValue",
        "1c47b61f0c0c0b0c0d",
    ),
    (
        "Prop::DateLimits",
        "1c4801b81f010d0c0d0e01ba1f020e0d0e0f",
    ),
    (
        "Prop::DateParts",
        "1c4902",
    ),
    (
        "Prop::DateStyle",
        "1c4a01",
    ),
    (
        "Prop::WellColor",
        "1c4b0b0c0d0e",
    ),
    (
        "Prop::WellAlpha",
        "1c4c01",
    ),
    (
        "Prop::WellUpdate",
        "1c4d01",
    ),
    (
        "Prop::Gradient",
        "1c4e010000003e0000803e0000403f0000603f02000000000b0c0d0e0000003f15161718",
    ),
    (
        "Prop::AccessibilityRange",
        "1c4f01000000000000e03f000000000000d03f000000000000f83f000000000000c03f03353025",
    ),
    (
        "Prop::CellMetrics",
        "1c50000008410000824100004c4100005841",
    ),
    (
        "Prop::CellInput",
        "1c5101",
    ),
    (
        "Prop::OptionAsMeta",
        "1c5201",
    ),
    (
        "Mutation::EditRows Splice",
        "1c28030b000c0d0e02",
    ),
    (
        "Mutation::EditRows Move",
        "1c280315011617180119",
    ),
    (
        "Mutation::EditRows Reset",
        "1c28031f0220022122232404",
    ),
    (
        "Mutation::PutRows",
        "1c2903010b0c0000e44100010341646108456e67696e65657202030201010106706572736f6e0101010e000022420000a241010c416461204c6f76656c616365054120726f7707726f772e616461",
    ),
    (
        "Mutation::ReleaseRows",
        "1c2a03020b0c",
    ),
    (
        "Mutation::ForgetRowHeights",
        "1c2b03",
    ),
    (
        "Mutation::SelectRows",
        "1c2c03020b0c1e04010d",
    ),
    (
        "Mutation::ScrollToRow",
        "1c2d030b03",
    ),
    (
        "Mutation::RowLocated",
        "1c2e030b0c010d010e",
    ),
    (
        "Mutation::UpdateCells",
        "1c2f030b010c50180d0e0f0105001e1f2021010028292a2b01000301010214050106070803e7958c0202050211120101000101090a10",
    ),
    (
        "Mutation::PasteCells",
        "1c3003",
    ),
    (
        "Event::RowsVisible",
        "1c28030b0c0d",
    ),
    (
        "Event::RowWanted",
        "1c29030b0c",
    ),
    (
        "Event::RowSelectionChanged",
        "1c2a030b010c0d010e010f",
    ),
    (
        "Event::RowSelectIntent",
        "1c2b0301020b01",
    ),
    (
        "Event::RowsActivated",
        "1c2c030b01020c0d0e0f",
    ),
    (
        "Event::LocateRow",
        "1c2d030b0207726f772e616461010c",
    ),
    (
        "Event::RowMenuRequested",
        "1c2e030b010c010d0000c03f00003040",
    ),
    (
        "Event::RowHeld",
        "1c2f030b01",
    ),
    (
        "Event::TableTypeSelect",
        "1c3003026164",
    ),
    (
        "Event::ColumnResized",
        "1c31030b00800c43",
    ),
    (
        "Event::ColumnMoved",
        "1c32030b0c",
    ),
    (
        "Event::SortRequested",
        "1c33030b",
    ),
    (
        "Event::DateChanged",
        "1c3403b61f0c0c0b0c0d",
    ),
    (
        "Event::ColorChanged",
        "1c35030b0c0d0e01",
    ),
    (
        "Event::AccessibilityAdjusted",
        "1c3603000000000000e43f",
    ),
    (
        "Event::CellText",
        "1c3703026c73",
    ),
    (
        "Event::CellComposition",
        "1c380306e381abe381bb0b",
    ),
    (
        "Event::CellPaste",
        "1c3903046563686f",
    ),
    (
        "Event::CellScrolled",
        "1c3a030000000000002740",
    ),
    (
        "Event::CellSnapshotRequested",
        "1c3b03010b",
    ),
    (
        "Event::CellSelectRequested",
        "1c3c030b0c0d0e",
    ),
    (
        "Op::ShowAlert",
        "1c0f0b010c000744656c6574653f08466f72206576657200000000",
    ),
    (
        "Op::ShowFileDialog",
        "1c100b0c01044f70656e01037478740105612e7478740100000103776879",
    ),
    (
        "Op::ShowDialog",
        "1c110b0c0652656e616d6501024f4b0101010d",
    ),
    (
        "Op::CloseDialog",
        "1c120b",
    ),
    (
        "Op::ShowToast",
        "1c130c0573617665640553617665640104556e646f0f10",
    ),
    (
        "Op::SetCommands",
        "1c14010b636f6e746163742e6e6577034e657701000100016e08010001010d416464206120636f6e74616374010005537572653f00000000001f010605546f6f6c7303000b636f6e746163742e6e6577010206526563656e7401000c636f6e746163742e6f70656e010001",
    ),
    (
        "Op::SetCommandState",
        "1c150b636f6e746163742e6e6577010100",
    ),
    (
        "Op::SetToolbar",
        "1c160c03010466696e640446696e6403616461010204047669657702044c69737401060447726964000d000200",
    ),
    (
        "Op::SetContextMenu",
        "1c170d02000b636f6e746163742e6e657701",
    ),
    (
        "Op::SetWindowTitle",
        "1c180c08436f6e7461637473",
    ),
    (
        "Op::SetWindowAppearance",
        "1c190c02",
    ),
    (
        "Op::FocusWindow",
        "1c1a0c",
    ),
    (
        "Op::UpdateCells",
        "1c1b0d0b000b0c02242002c9033233343501000102000100010d0e0f02101123031301045119050114150000010607080101036f6c640105000000000000000001090376696d0a",
    ),
    (
        "Op::AttachCell",
        "1c1c151617180d",
    ),
    (
        "AppEvent::Alert",
        "1c040b010c01",
    ),
    (
        "AppEvent::FileDialog",
        "1c050b02000a2f746d702f612e74787400112f746d702f72c3a973756dc3a92e747874",
    ),
    (
        "AppEvent::Dialog",
        "1c060b010c",
    ),
    (
        "AppEvent::Command",
        "1c070b636f6e746163742e6e65770b010c010d0e0201610162",
    ),
    (
        "AppEvent::CallbacksRetired",
        "1c08020b0c",
    ),
    (
        "AppEvent::ToolbarSearch",
        "1c090c0466696e6403616461",
    ),
    (
        "AppEvent::ToolbarChoice",
        "1c0a0c04766965770d",
    ),
    (
        "AppEvent::ToastAction",
        "1c0b0c0573617665640b",
    ),
    (
        "AppEvent::Undeliverable",
        "1c0c0a46696c654469616c6f67026e6f",
    ),
    (
        "NodeEventKind::Pointer",
        "1c1203000000c03f0000304001010100",
    ),
    (
        "NodeEventKind::DateChanged",
        "1c13b61f0c0c0b0c0d",
    ),
    (
        "NodeEventKind::ColorChanged",
        "1c140b0c0d0e01",
    ),
    (
        "NodeEventKind::SortRequested",
        "1c15046e616d6501",
    ),
    (
        "NodeEventKind::ColumnsChanged",
        "1c1602046e616d650000f142046d61696c00404843",
    ),
    (
        "NodeEventKind::CellsWanted",
        "1c1701151617181f",
    ),
    (
        "NodeEventKind::CellsReleased",
        "1c180115161718",
    ),
    (
        "NodeEventKind::CellInput Pointer",
        "1c19030201000b0c01",
    ),
    (
        "NodeEventKind::CellInput Key",
        "1c19011001",
    ),
    (
        "NodeEventKind::CellsResized",
        "1c1a5119",
    ),
    ("NodeEventKind::CellsCleared", "1c1b"),
    ("NodeEventKind::AccessibilityAdjusted", "1c1c000000000000e83f"),
    ("NodeEventKind::RowMenuShown", "1c1d0201610162"),
    (
        "NodeKind::CellGrid",
        "1c000b15",
    ),
    (
        "OpError",
        "1c03130c636f6e746163742e6e6f706500000000000000",
    ),
    (
        "OpError",
        "1c03140b00000000000000",
    ),
    (
        "OpError",
        "1c03150b1500000000000000",
    ),
    (
        "OpError",
        "1c03160d4f703a3a53686f77546f61737400000000000000",
    ),
];

#[test]
fn every_wave6_variant_has_payload_bytes() {
    let actual = encoded();
    let mut wrong = Vec::new();
    for (i, (name, hex)) in actual.iter().enumerate() {
        match GOLDEN.get(i) {
            Some((want_name, want)) if want_name == name && want == hex => {}
            _ => wrong.push(*name),
        }
    }
    if !wrong.is_empty() || GOLDEN.len() != actual.len() {
        let table: String = actual
            .iter()
            .map(|(n, h)| format!("    (\"{n}\", \"{h}\"),\n"))
            .collect();
        panic!("payload bytes differ for {wrong:?}; the bytes now are:\n{table}");
    }
}

/// The samples cover every wave 6 variant of each enum: their tags are
/// exactly the run from the first wave 6 variant to the last.
#[test]
fn the_payload_samples_cover_every_wave6_variant() {
    fn covers(name: &str, tags: impl Iterator<Item = u8>, first: u8, last: u8) {
        let tags: BTreeSet<u8> = tags.collect();
        let want: BTreeSet<u8> = (first..=last).collect();
        assert_eq!(tags, want, "{name}: the payload samples' tags");
    }
    let prop_tag = |p: &Prop| index_prop(p);
    covers(
        "Prop",
        props().iter().map(|(_, p)| prop_tag(p)),
        prop_tag(&Prop::TableActivates(false)) - 2,
        prop_tag(&Prop::OptionAsMeta(false)),
    );
    covers(
        "Mutation",
        mutations().iter().map(|(_, m)| index_mutation(m)),
        index_mutation(&Mutation::ForgetRowHeights { id: T }) - 3,
        index_mutation(&Mutation::PasteCells { id: T }),
    );
    covers(
        "Event",
        events().iter().map(|(_, e)| index_event(e)),
        index_event(&Event::RowWanted {
            id: T,
            revision: 0,
            index: 0,
        }) - 1,
        index_event(&Event::CellSnapshotRequested { id: T, have: None }) + 1,
    );
    covers(
        "Op",
        ops().iter().map(|(_, o)| index_op(o)),
        index_op(&Op::CloseDialog { id: 0 }) - 3,
        index_op(&Op::FocusWindow {
            window: WindowId(1),
        }) + 2,
    );
    covers(
        "AppEvent",
        app_events().iter().map(|(_, e)| index_app_event(e)),
        index_app_event(&AppEvent::Dialog {
            id: 0,
            action: None,
        }) - 2,
        index_app_event(&AppEvent::Undeliverable {
            event: String::new(),
            error: String::new(),
        }),
    );
    covers(
        "NodeEventKind",
        node_events().iter().map(|(_, e)| index_node_event_kind(e)),
        index_node_event_kind(&NodeEventKind::DateChanged(date_time(1))) - 1,
        index_node_event_kind(&NodeEventKind::RowMenuShown(Vec::new())),
    );
}

/// The two field swaps the review probed, as tests: each swapped message
/// encodes differently from the original, so the goldens above catch it.
#[test]
fn a_swapped_field_changes_the_bytes() {
    let file = |id, window| Op::ShowFileDialog {
        id,
        window: WindowId(window),
        kind: FileDialogKind::Open,
        options: FileDialogOptions::default(),
    };
    assert_ne!(
        encode(&file(11, 12)).unwrap(),
        encode(&file(12, 11)).unwrap()
    );
    let menu = |x, y| Event::RowMenuRequested {
        id: T,
        revision: 1,
        row: None,
        x,
        y,
    };
    assert_ne!(
        encode(&menu(1.5, 2.75)).unwrap(),
        encode(&menu(2.75, 1.5)).unwrap()
    );
}

/// A file name that is not valid Unicode crosses intact, as its bytes
/// (Unix) or UTF-16 units (Windows), and those bytes are pinned.
#[test]
fn a_file_dialog_path_that_is_not_unicode_has_golden_bytes() {
    #[cfg(unix)]
    let (path, want) = {
        use std::os::unix::ffi::OsStrExt;
        (
            std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/sample-\xff.txt")),
            "1c050b02000a2f746d702f612e74787401112f746d702f73616d706c652dff2e747874",
        )
    };
    #[cfg(windows)]
    let (path, want) = {
        use std::os::windows::ffi::OsStringExt;
        (
            std::path::PathBuf::from(std::ffi::OsString::from_wide(&[
                0x43, 0x3a, 0x5c, 0xd800, 0x2e, 0x74,
            ])),
            "1c050b02000a2f746d702f612e7478740206433a5c80b0032e74",
        )
    };
    let event = AppEvent::FileDialog {
        id: 11,
        paths: vec!["/tmp/a.txt".into(), path],
    };
    let bytes = encode(&event).unwrap();
    assert_eq!(hex(&bytes), want, "{event:?}");
    assert_eq!(decode::<AppEvent>(&bytes).unwrap(), event);
}

/// The backend protocol's file-dialog paths cross as `NativePath` too
/// (version 16, coordinator's ruling): `Event::FileDialogCompleted` and
/// `Event::FileDialogFinished`'s `FileDialogResult`.
#[test]
fn backend_file_dialog_paths_have_golden_bytes() {
    let cases: Vec<(&str, Event, &str)> = vec![
        (
            "FileDialogCompleted",
            Event::FileDialogCompleted {
                id: 11,
                path: Some("/tmp/a.txt".into()),
            },
            "1c0c0b01000a2f746d702f612e747874",
        ),
        (
            "FileDialogCompleted cancelled",
            Event::FileDialogCompleted { id: 12, path: None },
            "1c0c0c00",
        ),
        (
            "FileDialogFinished",
            Event::FileDialogFinished(FileDialogResult::new(
                13,
                vec!["/tmp/a.txt".into(), "/tmp/résumé.txt".into()],
            )),
            "1c150d02000a2f746d702f612e74787400112f746d702f72c3a973756dc3a92e747874",
        ),
    ];
    for (name, event, want) in &cases {
        let bytes = encode(event).unwrap();
        assert_eq!(hex(&bytes), *want, "{name}");
        assert_eq!(&decode::<Event>(&bytes).unwrap(), event, "{name}");
    }
}

/// A backend's non-Unicode path survives the wire, on both events.
#[cfg(unix)]
#[test]
fn a_backend_path_that_is_not_unicode_has_golden_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let odd = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/sample-\xff.txt"));
    let completed = Event::FileDialogCompleted {
        id: 11,
        path: Some(odd.clone()),
    };
    let finished = Event::FileDialogFinished(FileDialogResult::new(12, vec![odd]));
    for (event, want) in [
        (completed, "1c0c0b0101112f746d702f73616d706c652dff2e747874"),
        (finished, "1c150c0101112f746d702f73616d706c652dff2e747874"),
    ] {
        let bytes = encode(&event).unwrap();
        assert_eq!(hex(&bytes), want, "{event:?}");
        assert_eq!(decode::<Event>(&bytes).unwrap(), event);
    }
}

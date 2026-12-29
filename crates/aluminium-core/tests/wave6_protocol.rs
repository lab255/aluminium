//! Wave 6's shared protocol before anything carries it out (W6-A1,
//! protocol version 16): every capability is off, the headless reference
//! refuses each new kind, prop and mutation by name, and the tree refuses
//! each new op with `OpError::Unsupported` naming it. W6-A2 turned the
//! refusals it owns into behaviour tests (renamed for what they now
//! check); what is still refused (a cell grid node, the shell ops in a
//! tree with no runtime, misdirected mutations) is checked here too.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::protocol::*;
use aluminium_core::tree::*;
use aluminium_core::{App, Column, Text, UiCore, Window};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// The nine wave 6 flags, by name.
fn wave6_flags(c: &Capabilities) -> [(&'static str, bool); 9] {
    [
        ("tables", c.tables),
        ("date_picker", c.date_picker),
        ("calendar", c.calendar),
        ("calendar_limits", c.calendar_limits),
        ("color_well", c.color_well),
        ("color_live", c.color_live),
        ("shape_gradients", c.shape_gradients),
        ("accessibility_range", c.accessibility_range),
        ("cell_grid", c.cell_grid),
    ]
}

#[test]
fn every_wave6_capability_is_off_by_default_and_headless_until_its_phase() {
    for (name, on) in wave6_flags(&Capabilities::default()) {
        assert!(!on, "Capabilities::default().{name}");
    }
    // Each flag comes on headless when its phase lands: `tables` with
    // the rows core (W6-C), `cell_grid` with the cell grid core (W6-D), and
    // the two primitives of the drawn colour picker with W6-K2.
    let landed = [
        "tables",
        "cell_grid",
        "shape_gradients",
        "accessibility_range",
    ];
    for (name, on) in wave6_flags(&headless_capabilities()) {
        assert_eq!(
            on,
            landed.contains(&name),
            "headless_capabilities().{name}: on only when its phase lands"
        );
    }
    let ui = HeadlessUi::new(App::new().window(Window::new("t", || Column::new().into())));
    for (name, on) in wave6_flags(&ui.core().capabilities()) {
        assert_eq!(on, landed.contains(&name), "the headless core's {name}");
    }
}

fn app() -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("t", || Column::new().into())))
}

/// An owner outside the tree that answers nothing: a widget it owns is
/// not in the core's document, as a rows core's are not (W6-A2).
struct Silent;

impl aluminium_core::runtime::WidgetOwner for Silent {
    fn event(&self, _event: Event) -> aluminium_core::runtime::OwnerReply {
        Default::default()
    }
}

/// A widget id the core will not use, owned by [`Silent`].
fn owned(ui: &HeadlessUi) -> WidgetId {
    let id = ui
        .core()
        .reserve_widget_id(NativeParent::Window(WindowId(1)));
    ui.core()
        .set_widget_owner(id, Some(std::rc::Rc::new(Silent)));
    id
}

/// The panic message of `f`, which must panic.
fn refusal(f: impl FnOnce()) -> String {
    let err = catch_unwind(AssertUnwindSafe(f)).expect_err("refused");
    err.downcast_ref::<String>()
        .cloned()
        .or_else(|| err.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Each new kind has its reference behaviour (W6-A2; it was refused by
/// name before): headless creates it, keeps its props, and reports what
/// the user does with it. Their capabilities stay off until their phases.
#[test]
fn headless_keeps_each_new_widget_kind() {
    let date = DateTime::new(
        Date::new(2026, 1, 15).unwrap(),
        Time::new(9, 30, 0).unwrap(),
    );
    let cases = [
        (WidgetKind::Table, Prop::TableActivates(true)),
        (WidgetKind::DatePicker, Prop::DateValue(date)),
        (WidgetKind::ColorWell, Prop::WellColor(Rgba::rgb(1, 2, 3))),
        (WidgetKind::CellGrid, Prop::CellInput(true)),
    ];
    for (kind, prop) in cases {
        let mut ui = app();
        let window = WindowId(1);
        let w = owned(&ui);
        ui.apply_mutations(vec![
            Mutation::Create {
                id: w,
                kind,
                parent: NativeParent::Window(window),
                props: vec![prop],
                before: None,
            },
            Mutation::SetFrame {
                id: w,
                frame: Rect::new(0.0, 0.0, 10.0, 10.0),
            },
        ]);
        assert_eq!(ui.widget(w).kind, kind);
        match kind {
            WidgetKind::Table => assert!(ui.table(w).activates),
            WidgetKind::DatePicker => assert_eq!(ui.widget(w).wave6.date, Some(date)),
            WidgetKind::ColorWell => assert_eq!(ui.widget(w).wave6.color, Some(Rgba::rgb(1, 2, 3))),
            _ => assert!(ui.grid(w).input),
        }
        ui.apply_mutations(vec![Mutation::Destroy { id: w }]);
        assert!(!ui.has_table(w));
    }
}

/// The new props have reference behaviour (W6-A2); a table or grid
/// mutation for a widget that is not one is a core bug, refused by name.
#[test]
fn headless_keeps_new_props_and_refuses_misdirected_mutations() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", || {
        Column::new().child(Text::new("x")).into()
    })));
    let id = *ui
        .native_children(NativeParent::Window(WindowId(1)))
        .first()
        .expect("a native widget");
    let gradient = LinearGradient::new(
        (0.0, 0.0),
        (1.0, 0.0),
        vec![
            GradientStop::new(0.0, Rgba::rgb(0, 0, 0)),
            GradientStop::new(1.0, Rgba::rgb(255, 255, 255)),
        ],
    );
    // A gradient applies to a shape only: on a label it is refused by
    // kind, by name.
    let message = refusal(|| {
        ui.apply_mutations(vec![Mutation::SetProp {
            id,
            prop: Prop::Gradient(Some(gradient.clone())),
        }])
    });
    assert!(message.contains("Gradient"), "{message}");

    let mut ui = app();
    let shape = owned(&ui);
    ui.apply_mutations(vec![
        Mutation::Create {
            id: shape,
            kind: WidgetKind::Shape,
            parent: NativeParent::Window(WindowId(1)),
            props: vec![Prop::Gradient(Some(gradient.clone()))],
            before: None,
        },
        Mutation::SetFrame {
            id: shape,
            frame: Rect::new(0.0, 0.0, 10.0, 10.0),
        },
    ]);
    assert_eq!(ui.widget(shape).wave6.gradient, Some(gradient));

    for mutation in [
        Mutation::EditRows {
            id: WidgetId(900),
            revision: 1,
            edit: RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            anchor: AnchorRule::KeepTop,
        },
        Mutation::UpdateCells {
            id: WidgetId(900),
            patch: Box::new(CellPatch::new(1, None, (4, 1), 0)),
        },
        Mutation::PasteCells { id: WidgetId(900) },
    ] {
        let mut ui = app();
        let message = refusal(|| ui.apply_mutations(vec![mutation.clone()]));
        assert!(
            message.contains("900")
                && (message.contains("not a table") || message.contains("not a cell grid")),
            "{mutation:?}: {message}"
        );
    }
}

/// Every new op, decoded and refused by name; ops after it in the batch
/// are not applied.
fn new_ops() -> Vec<Op> {
    vec![
        Op::ShowAlert {
            id: 1,
            window: None,
            options: AlertOptions::new("Hi"),
        },
        Op::ShowFileDialog {
            id: 2,
            window: WindowId(1),
            kind: FileDialogKind::Open,
            options: FileDialogOptions::default(),
        },
        Op::ShowDialog {
            id: 3,
            window: WindowId(1),
            dialog: DialogSpec::new("D", Vec::new()),
            content: NodeId(1),
        },
        Op::CloseDialog { id: 3 },
        Op::ShowToast {
            window: WindowId(1),
            toast: ToastSpec::new("t", "Saved"),
        },
        Op::SetCommands {
            commands: vec![CommandSpec::new("a", "A", CallbackId(1))],
            groups: Vec::new(),
            standard: StandardCommandsSpec::ALL,
        },
        Op::SetCommandState {
            command: "a".into(),
            enabled: false,
            checked: None,
        },
        Op::SetToolbar {
            window: WindowId(1),
            items: Vec::new(),
        },
        Op::SetContextMenu {
            id: NodeId(1),
            entries: vec![MenuEntrySpec::Separator],
        },
        Op::SetWindowTitle {
            window: WindowId(1),
            title: "T".into(),
        },
        Op::SetWindowAppearance {
            window: WindowId(1),
            appearance: WindowAppearance::Dark,
        },
        Op::FocusWindow {
            window: WindowId(1),
        },
        Op::Announce {
            window: Some(WindowId(1)),
            message: "Saved".into(),
            priority: AnnouncementPriority::Polite,
        },
        Op::UpdateCells {
            id: NodeId(1),
            frame: CellFrame::new(vec![CellEdit::ClearAll]),
        },
        Op::AttachCell {
            cell: CellKey::new(WidgetId(1), RowId(1), ColumnId(1), 1),
            content: NodeId(1),
        },
    ]
}

/// A tree with no runtime (W6-A2): the shell ops need the runtime's
/// components and are still refused by name, and ops after one are not
/// applied; the window and cell ops check their targets like any op.
#[test]
fn a_standalone_tree_refuses_the_shell_ops_by_name() {
    for op in new_ops() {
        let mut ui = Ui::new();
        let name = op.name();
        let expected = match &op {
            Op::SetWindowTitle { window, .. }
            | Op::SetWindowAppearance { window, .. }
            | Op::FocusWindow { window } => OpError::UnknownWindow(*window),
            Op::Announce { .. } => OpError::UnknownWindow(WindowId(1)),
            Op::UpdateCells { id, .. } => OpError::UnknownNode(*id),
            Op::AttachCell { content, .. } => OpError::UnknownNode(*content),
            _ => OpError::Unsupported(name.into()),
        };
        let after = Op::CreateNode {
            id: NodeId(50),
            kind: NodeKind::Label,
        };
        assert_eq!(ui.apply(&[op, after]), Err(expected), "{name}");
        // The op after it was not applied: its id is still free.
        assert_eq!(
            ui.apply(&[Op::CreateNode {
                id: NodeId(50),
                kind: NodeKind::Label
            }]),
            Ok(())
        );
    }
    // A cell grid is a composite of the runtime's since W6-D.
    let mut ui = Ui::new();
    assert_eq!(
        ui.apply(&[Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::CellGrid,
        }]),
        Err(OpError::NeedsRuntime(NodeId(1)))
    );
}

/// The runtime carries out each new op for an ops client with a window of
/// its own (W6-A2; `tests/wave6_ops.rs` tests each in depth). A cell grid
/// node takes `UpdateCells` (W6-D), and `UpdateCells` for a node that is
/// not one names the kind it needs.
#[test]
fn the_runtime_carries_out_each_new_op() {
    let core = UiCore::new(App::new());
    core.apply_ops(&[
        Op::CreateNode {
            id: NodeId(100),
            kind: NodeKind::Column,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Ops"),
            root: NodeId(100),
        },
    ])
    .unwrap();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    // Node 1, which the list names, is a label in the window; nodes 2 and
    // 3 are detached, for the dialog's content and the cell's.
    ui.core()
        .apply_ops(&[
            Op::CreateNode {
                id: NodeId(1),
                kind: NodeKind::Label,
            },
            Op::InsertChild {
                parent: NodeId(100),
                child: NodeId(1),
                before: None,
            },
            Op::CreateNode {
                id: NodeId(2),
                kind: NodeKind::Label,
            },
            Op::CreateNode {
                id: NodeId(3),
                kind: NodeKind::Label,
            },
        ])
        .unwrap();
    for op in new_ops() {
        let name = op.name();
        let op = match op {
            Op::ShowDialog {
                id, window, dialog, ..
            } => Op::ShowDialog {
                id,
                window,
                dialog,
                content: NodeId(2),
            },
            Op::AttachCell { cell, .. } => Op::AttachCell {
                cell,
                content: NodeId(3),
            },
            other => other,
        };
        let result = ui.core().apply_ops(&[op]);
        ui.flush();
        match name {
            "Op::UpdateCells" => assert_eq!(
                result,
                Err(OpError::WrongKind {
                    id: NodeId(1),
                    expected: NodeKind::CellGrid
                }),
                "{name}"
            ),
            _ => assert_eq!(result, Ok(()), "{name}"),
        }
    }
    assert_eq!(
        ui.core().apply_ops(&[
            Op::CreateNode {
                id: NodeId(1000),
                kind: NodeKind::CellGrid,
            },
            Op::UpdateCells {
                id: NodeId(1000),
                frame: CellFrame::new(vec![CellEdit::Put {
                    row: 0,
                    column: 0,
                    text: "ok".into(),
                    style: CellStyle::new(),
                }]),
            },
        ]),
        Ok(())
    );
}

#[test]
fn op_errors_of_version_16_read_well() {
    assert_eq!(
        OpError::UnknownCommand("x.y".into()).to_string(),
        "no command \"x.y\""
    );
    assert_eq!(
        OpError::DuplicateRequest(3).to_string(),
        "request 3 already exists or existed"
    );
    assert_eq!(
        OpError::WrongKind {
            id: NodeId(2),
            expected: NodeKind::CellGrid
        }
        .to_string(),
        "NodeId(2) is not a CellGrid"
    );
    assert_eq!(
        OpError::Unsupported("Op::ShowToast".into()).to_string(),
        "Op::ShowToast is not supported here"
    );
}

/// The shell's enums and their wire mirrors convert both ways, variant
/// for variant.
#[test]
fn shell_mirrors_round_trip() {
    use aluminium_core::components::shell::{CommandGroup, CommandRole};
    use aluminium_core::view::Dismissal;
    for g in [
        CommandGroup::App,
        CommandGroup::File,
        CommandGroup::Edit,
        CommandGroup::View,
        CommandGroup::Window,
        CommandGroup::Help,
        CommandGroup::Custom("Tools".into()),
    ] {
        assert_eq!(CommandGroup::from(CommandGroupSpec::from(g.clone())), g);
    }
    for r in [
        CommandRole::Normal,
        CommandRole::Destructive,
        CommandRole::About,
        CommandRole::Settings,
        CommandRole::Quit,
    ] {
        assert_eq!(CommandRole::from(CommandRoleSpec::from(r)), r);
    }
    for d in [
        Dismissal::OutsideOrEscape,
        Dismissal::EscapeOnly,
        Dismissal::Explicit,
    ] {
        assert_eq!(Dismissal::from(DismissalSpec::from(d)), d);
    }
}

/// One event that cannot be encoded is delivered as an `Undeliverable`
/// naming it; the rest of the batch is untouched, and a batch that encodes
/// is borrowed as it is.
#[test]
fn an_unencodable_event_is_replaced_not_dropped() {
    let events = vec![
        AppEvent::Timer { id: 1 },
        AppEvent::FileDialog {
            id: 2,
            paths: vec!["/x".into()],
        },
        AppEvent::Timer { id: 3 },
    ];
    let refuse_dialogs = |e: &AppEvent| match e {
        AppEvent::FileDialog { .. } => Err("cannot encode a path"),
        _ => Ok(()),
    };
    let out = AppEvent::deliverable(&events, refuse_dialogs);
    assert_eq!(
        out.as_ref(),
        [
            AppEvent::Timer { id: 1 },
            AppEvent::Undeliverable {
                event: "FileDialog".into(),
                error: "cannot encode a path".into(),
            },
            AppEvent::Timer { id: 3 },
        ]
    );
    let all = AppEvent::deliverable(&events, |_| Ok::<(), &str>(()));
    assert!(matches!(all, std::borrow::Cow::Borrowed(_)));
}

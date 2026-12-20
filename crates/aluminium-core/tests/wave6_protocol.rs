//! Wave 6's shared protocol before anything carries it out (W6-A1,
//! protocol version 16): every capability is off, the headless reference
//! refuses each new kind, prop and mutation by name, and the tree refuses
//! each new op with `OpError::Unsupported` naming it. W6-A2 and the widget
//! phases replace these refusals with behaviour.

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
fn every_wave6_capability_is_off_by_default_and_headless() {
    for (name, on) in wave6_flags(&Capabilities::default()) {
        assert!(!on, "Capabilities::default().{name}");
    }
    for (name, on) in wave6_flags(&headless_capabilities()) {
        assert!(
            !on,
            "headless_capabilities().{name}: on only when its phase lands"
        );
    }
    let ui = HeadlessUi::new(App::new().window(Window::new("t", || Column::new().into())));
    for (name, on) in wave6_flags(&ui.core().capabilities()) {
        assert!(!on, "the headless core's {name}");
    }
}

fn app() -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("t", || Column::new().into())))
}

/// The panic message of `f`, which must panic.
fn refusal(f: impl FnOnce()) -> String {
    let err = catch_unwind(AssertUnwindSafe(f)).expect_err("refused");
    err.downcast_ref::<String>()
        .cloned()
        .or_else(|| err.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

#[test]
fn headless_refuses_each_new_widget_kind_by_name() {
    for kind in [
        WidgetKind::Table,
        WidgetKind::DatePicker,
        WidgetKind::ColorWell,
        WidgetKind::CellGrid,
    ] {
        let mut ui = app();
        let window = WindowId(1);
        let message = refusal(|| {
            ui.apply_mutations(vec![
                Mutation::Create {
                    id: WidgetId(900),
                    kind,
                    parent: NativeParent::Window(window),
                    props: Vec::new(),
                    before: None,
                },
                Mutation::SetFrame {
                    id: WidgetId(900),
                    frame: Rect::new(0.0, 0.0, 10.0, 10.0),
                },
            ])
        });
        assert!(
            message.contains("no reference behaviour") && message.contains(&format!("{kind:?}")),
            "{kind:?}: {message}"
        );
    }
}

#[test]
fn headless_refuses_new_props_and_mutations_by_name() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", || {
        Column::new().child(Text::new("x")).into()
    })));
    let id = *ui
        .native_children(NativeParent::Window(WindowId(1)))
        .first()
        .expect("a native widget");
    let gradient = Prop::Gradient(Some(LinearGradient::new(
        (0.0, 0.0),
        (1.0, 0.0),
        vec![
            GradientStop::new(0.0, Rgba::rgb(0, 0, 0)),
            GradientStop::new(1.0, Rgba::rgb(255, 255, 255)),
        ],
    )));
    let message = refusal(|| ui.apply_mutations(vec![Mutation::SetProp { id, prop: gradient }]));
    assert!(message.contains("Gradient"), "{message}");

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
        let name = format!("{mutation:?}");
        let name = name.split([' ', '{']).next().unwrap().to_string();
        let message = refusal(|| ui.apply_mutations(vec![mutation]));
        assert!(
            message.contains("no reference behaviour") && message.contains(&name),
            "{name}: {message}"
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

#[test]
fn a_standalone_tree_refuses_each_new_op_by_name() {
    for op in new_ops() {
        let mut ui = Ui::new();
        let name = op.name();
        let after = Op::CreateNode {
            id: NodeId(50),
            kind: NodeKind::Label,
        };
        assert_eq!(
            ui.apply(&[op, after]),
            Err(OpError::Unsupported(name.into())),
            "{name}"
        );
        // The op after it was not applied: its id is still free.
        assert_eq!(
            ui.apply(&[Op::CreateNode {
                id: NodeId(50),
                kind: NodeKind::Label
            }]),
            Ok(())
        );
    }
    let mut ui = Ui::new();
    assert_eq!(
        ui.apply(&[Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::CellGrid,
        }]),
        Err(OpError::Unsupported("NodeKind::CellGrid".into()))
    );
}

#[test]
fn the_runtime_refuses_each_new_op_by_name() {
    let core = UiCore::new(App::new().window(Window::new("t", || Column::new().into())));
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let _ = &mut ui;
    for op in new_ops() {
        let name = op.name();
        assert_eq!(
            ui.core().apply_ops(&[op]),
            Err(OpError::Unsupported(name.into())),
            "{name}"
        );
    }
    assert_eq!(
        ui.core().apply_ops(&[Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::CellGrid,
        }]),
        Err(OpError::Unsupported("NodeKind::CellGrid".into()))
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

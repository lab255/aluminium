//! The ops of `WAVE6.md` §2.5 on the existing Rust components (W6-A2):
//! alerts, windows, commands and their menus, toolbars, context menus and
//! the hosted-cell ledger, driven as an ops client drives them, with the
//! answers read from the app events.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::protocol::*;
use aluminium_core::tree::*;
use aluminium_core::{App, UiCore};

const W: WindowId = WindowId(1);
const ROOT: NodeId = NodeId(1);

/// A client app with one window of its own, `W`, rooted at `ROOT`.
fn client_with(options: WindowOptions) -> HeadlessUi {
    let core = UiCore::new(App::new().name("Ops"));
    core.apply_ops(&[
        Op::CreateNode {
            id: ROOT,
            kind: NodeKind::Column,
        },
        Op::OpenWindow {
            window: W,
            options,
            root: ROOT,
        },
    ])
    .expect("the window opens");
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    events(&mut ui);
    ui
}

fn client() -> HeadlessUi {
    client_with(WindowOptions::new("Ops"))
}

fn ops(ui: &mut HeadlessUi, ops: Vec<Op>) {
    ui.core().apply_ops(&ops).expect("ops apply");
    ui.flush();
}

/// The app events since the last call, without window reports.
fn events(ui: &mut HeadlessUi) -> Vec<AppEvent> {
    ui.flush();
    ui.core()
        .take_app_events()
        .into_iter()
        .filter(|e| !matches!(e, AppEvent::Window { .. }))
        .collect()
}

fn retired(events: &[AppEvent]) -> Vec<CallbackId> {
    events
        .iter()
        .flat_map(|e| match e {
            AppEvent::CallbacksRetired { callbacks } => callbacks.clone(),
            _ => Vec::new(),
        })
        .collect()
}

fn invoked(events: &[AppEvent]) -> Vec<(String, CallbackId)> {
    events
        .iter()
        .filter_map(|e| match e {
            AppEvent::Command { id, callback, .. } => Some((id.clone(), *callback)),
            _ => None,
        })
        .collect()
}

// ---- alerts --------------------------------------------------------------

#[test]
fn an_alert_of_each_behavior_gets_one_answer() {
    for (n, behavior) in [
        AlertBehavior::Block,
        AlertBehavior::BlockApp,
        AlertBehavior::NonBlocking,
    ]
    .into_iter()
    .enumerate()
    {
        let mut ui = client();
        let mut options = AlertOptions::new("Sure?");
        options.buttons = vec![
            AlertButton::new("OK"),
            AlertButton::new("Cancel").role(ButtonRole::Cancel),
        ];
        options.behavior = behavior;
        let id = 10 + n as u64;
        ops(
            &mut ui,
            vec![Op::ShowAlert {
                id,
                window: Some(W),
                options,
            }],
        );
        let (shown, alert) = ui.only_alert();
        assert_eq!(alert.behavior, behavior);
        ui.complete_alert(shown, Some(0));
        assert_eq!(
            events(&mut ui),
            [AppEvent::Alert {
                id,
                button: Some(0),
                suppressed: false
            }],
            "{behavior:?}"
        );
        // Nothing more, however long it runs.
        ui.flush();
        assert_eq!(events(&mut ui), [], "{behavior:?}");
    }
}

#[test]
fn an_alert_whose_window_closes_is_answered_with_no_button_once() {
    let mut ui = client();
    ops(
        &mut ui,
        vec![Op::ShowAlert {
            id: 4,
            window: Some(W),
            options: AlertOptions::new("Hi"),
        }],
    );
    ops(&mut ui, vec![Op::CloseWindow { window: W }]);
    assert_eq!(
        events(&mut ui),
        [AppEvent::Alert {
            id: 4,
            button: None,
            suppressed: false
        }]
    );
}

#[test]
fn an_app_alert_and_a_reused_request_id() {
    let mut ui = client();
    ops(
        &mut ui,
        vec![Op::ShowAlert {
            id: 1,
            window: None,
            options: AlertOptions::new("App"),
        }],
    );
    assert_eq!(
        ui.core().apply_ops(&[Op::ShowAlert {
            id: 1,
            window: None,
            options: AlertOptions::new("Again"),
        }]),
        Err(OpError::DuplicateRequest(1))
    );
    let (shown, _) = ui.only_alert();
    ui.complete_alert(shown, None);
    assert_eq!(
        events(&mut ui),
        [AppEvent::Alert {
            id: 1,
            button: None,
            suppressed: false
        }]
    );
    // Answered ids stay used.
    assert_eq!(
        ui.core().apply_ops(&[Op::ShowAlert {
            id: 1,
            window: None,
            options: AlertOptions::new("Again"),
        }]),
        Err(OpError::DuplicateRequest(1))
    );
}

#[test]
fn an_alert_for_a_window_that_is_not_the_clients_is_refused() {
    let ui = client();
    assert_eq!(
        ui.core().apply_ops(&[Op::ShowAlert {
            id: 1,
            window: Some(WindowId(9)),
            options: AlertOptions::new("x"),
        }]),
        Err(OpError::UnknownWindow(WindowId(9)))
    );
}

// ---- windows -------------------------------------------------------------

#[test]
fn a_client_window_opens_with_autosave_and_activation() {
    let mut options = WindowOptions::new("Saved");
    options.autosave = "main".into();
    options.activation = WindowActivation::Never;
    let mut ui = client_with(options);
    assert_eq!(ui.windows[&W].autosave, "main");
    assert_eq!(ui.windows[&W].activation, WindowActivation::Never);
    ops(
        &mut ui,
        vec![
            Op::SetWindowTitle {
                window: W,
                title: "Renamed".into(),
            },
            Op::SetWindowAppearance {
                window: W,
                appearance: WindowAppearance::Dark,
            },
        ],
    );
    assert_eq!(ui.windows[&W].title, "Renamed");
    assert_eq!(ui.windows[&W].appearance, WindowAppearance::Dark);
    assert_eq!(
        ui.core().apply_ops(&[Op::FocusWindow { window: W }]),
        Ok(())
    );
}

// ---- commands, menus and toolbars ----------------------------------------

fn commands(callback: u64) -> Op {
    let mut save = CommandSpec::new("file.save", "Save", CallbackId(callback));
    save.help = "Save the note".into();
    Op::SetCommands {
        commands: vec![save, CommandSpec::new("file.new", "New", CallbackId(100))],
        groups: vec![(
            CommandGroupSpec::File,
            vec![
                MenuEntrySpec::Command("file.new".into()),
                MenuEntrySpec::Command("file.save".into()),
            ],
        )],
        standard: StandardCommandsSpec::ALL,
    }
}

#[test]
fn a_command_runs_from_a_toolbar_the_client_set() {
    let mut ui = client();
    ops(
        &mut ui,
        vec![
            commands(1),
            Op::SetToolbar {
                window: W,
                items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
                    "file.save".into(),
                ))],
            },
        ],
    );
    let item = ui.toolbar_item(W, "Save").expect("a Save item").id;
    ui.click_toolbar(W, item).expect("clicked");
    assert_eq!(
        invoked(&events(&mut ui)),
        [("file.save".to_string(), CallbackId(1))]
    );
}

#[test]
fn a_command_runs_from_the_menu_bar_with_its_window() {
    let mut ui = client();
    ops(&mut ui, vec![commands(1)]);
    ui.choose_menu_item(&["File", "Save"]).expect("chosen");
    assert_eq!(
        events(&mut ui),
        [AppEvent::Command {
            id: "file.save".into(),
            callback: CallbackId(1),
            window: Some(W),
        }]
    );
}

#[test]
fn a_command_replaced_and_disabled_while_its_menu_is_open_runs_then_retires() {
    let mut ui = client();
    ops(&mut ui, vec![commands(1)]);
    let open = ui.menu_item(&["File", "Save"]).expect("Save").id;
    ui.deliver(Event::MenuBarShown { item: open });
    assert_eq!(retired(&events(&mut ui)), []);

    // While the menu is open the client replaces the command and disables
    // the new one.
    ops(
        &mut ui,
        vec![
            commands(2),
            Op::SetCommandState {
                command: "file.save".into(),
                enabled: false,
                checked: None,
            },
        ],
    );
    assert!(!ui.menu_item(&["File", "Save"]).unwrap().enabled);
    assert_eq!(retired(&events(&mut ui)), [], "the open menu holds it");

    // The user chooses from the menu as it opened.
    ui.deliver(Event::MenuAction {
        item: open,
        window: Some(W),
    });
    let after = events(&mut ui);
    assert_eq!(invoked(&after), [("file.save".to_string(), CallbackId(1))]);
    assert_eq!(retired(&after), []);

    // The menu closes and the new bar is the one on screen: the old
    // callback is retired, once, after its invocation.
    let new = ui.menu_item(&["File", "Save"]).unwrap().id;
    ui.deliver(Event::MenuBarShown { item: new });
    let after = events(&mut ui);
    assert_eq!(retired(&after), [CallbackId(1)]);
    ui.deliver(Event::MenuBarShown { item: new });
    assert_eq!(retired(&events(&mut ui)), [], "retired once");
}

#[test]
fn a_replaced_command_on_a_bar_nobody_saw_retires_without_running() {
    let mut ui = client();
    ops(&mut ui, vec![commands(1)]);
    let shown = ui.menu_item(&["File", "New"]).unwrap().id;
    ui.deliver(Event::MenuBarShown { item: shown });
    ops(&mut ui, vec![commands(2)]);
    ops(&mut ui, vec![commands(3)]);
    let new = ui.menu_item(&["File", "Save"]).unwrap().id;
    ui.deliver(Event::MenuBarShown { item: new });
    let mut gone = retired(&events(&mut ui));
    gone.sort();
    assert_eq!(gone, [CallbackId(1), CallbackId(2)]);
}

#[test]
fn set_commands_refuses_what_it_cannot_build() {
    let ui = client();
    assert_eq!(
        ui.core().apply_ops(&[Op::SetCommands {
            commands: Vec::new(),
            groups: vec![(
                CommandGroupSpec::File,
                vec![MenuEntrySpec::Command("nope".into())]
            )],
            standard: StandardCommandsSpec::ALL,
        }]),
        Err(OpError::UnknownCommand("nope".into()))
    );
    assert_eq!(
        ui.core().apply_ops(&[Op::SetCommandState {
            command: "nope".into(),
            enabled: true,
            checked: None,
        }]),
        Err(OpError::UnknownCommand("nope".into()))
    );
    assert_eq!(
        ui.core().apply_ops(&[Op::SetToolbar {
            window: W,
            items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
                "nope".into()
            ))],
        }]),
        Err(OpError::UnknownCommand("nope".into()))
    );
}

#[test]
fn a_context_menu_closed_without_a_choice_retires_its_callbacks() {
    let mut ui = client();
    ops(
        &mut ui,
        vec![
            commands(1),
            Op::CreateNode {
                id: NodeId(2),
                kind: NodeKind::Button,
            },
            Op::SetProp {
                id: NodeId(2),
                prop: Prop::Text("Target".into()),
            },
            Op::InsertChild {
                parent: ROOT,
                child: NodeId(2),
                before: None,
            },
            Op::SetContextMenu {
                id: NodeId(2),
                entries: vec![MenuEntrySpec::Command("file.save".into())],
            },
        ],
    );
    let target = ui.find_by_text("Target").expect("the button");
    let shown = ui.menu_item(&["File", "Save"]).unwrap().id;
    ui.deliver(Event::MenuBarShown { item: shown });
    // Replace the command while the context menu is open, then close it.
    assert!(ui.request_context_menu(target, 1.0, 1.0));
    assert!(ui.context_menu_item(&["Save"]).is_some());
    ops(&mut ui, vec![commands(2)]);
    let new = ui.menu_item(&["File", "Save"]).unwrap().id;
    ui.deliver(Event::MenuBarShown { item: new });
    assert_eq!(
        retired(&events(&mut ui)),
        [],
        "the open context menu still holds callback 1"
    );
    ui.dismiss_context_menu();
    let after = events(&mut ui);
    assert_eq!(invoked(&after), []);
    assert_eq!(retired(&after), [CallbackId(1)]);
}

#[test]
fn a_context_menu_choice_runs_the_old_callback_then_retires_it() {
    let mut ui = client();
    ops(
        &mut ui,
        vec![
            commands(1),
            Op::CreateNode {
                id: NodeId(2),
                kind: NodeKind::Button,
            },
            Op::SetProp {
                id: NodeId(2),
                prop: Prop::Text("Target".into()),
            },
            Op::InsertChild {
                parent: ROOT,
                child: NodeId(2),
                before: None,
            },
            Op::SetContextMenu {
                id: NodeId(2),
                entries: vec![MenuEntrySpec::Command("file.save".into())],
            },
        ],
    );
    let target = ui.find_by_text("Target").unwrap();
    let shown = ui.menu_item(&["File", "Save"]).unwrap().id;
    ui.deliver(Event::MenuBarShown { item: shown });
    assert!(ui.request_context_menu(target, 1.0, 1.0));
    ops(
        &mut ui,
        vec![
            commands(2),
            Op::SetCommandState {
                command: "file.save".into(),
                enabled: false,
                checked: None,
            },
        ],
    );
    let new = ui.menu_item(&["File", "Save"]).unwrap().id;
    ui.deliver(Event::MenuBarShown { item: new });
    events(&mut ui);
    ui.choose_context_menu_item(&["Save"]).expect("chosen");
    let after = events(&mut ui);
    assert_eq!(invoked(&after), [("file.save".to_string(), CallbackId(1))]);
    assert_eq!(retired(&after), [CallbackId(1)]);
    let at = |e: &AppEvent| after.iter().position(|x| x == e).unwrap();
    assert!(
        at(&AppEvent::CallbacksRetired {
            callbacks: vec![CallbackId(1)]
        }) > after
            .iter()
            .position(|e| matches!(e, AppEvent::Command { .. }))
            .unwrap(),
        "retired after it ran: {after:?}"
    );
}

#[test]
fn a_toolbar_search_and_choice_report_to_the_client() {
    let mut ui = client();
    ops(
        &mut ui,
        vec![Op::SetToolbar {
            window: W,
            items: vec![
                ToolbarItemSpec::new(ToolbarItemRoleSpec::Search {
                    id: "find".into(),
                    placeholder: "Find".into(),
                    text: String::new(),
                }),
                ToolbarItemSpec::new(ToolbarItemRoleSpec::Choice {
                    id: "view".into(),
                    options: vec![("List".into(), None), ("Grid".into(), None)],
                    selected: 0,
                }),
            ],
        }],
    );
    let find = ui.windows[&W]
        .toolbar
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(
            |i| matches!(&i.kind, ToolbarItemKind::Search { placeholder } if placeholder == "Find"),
        )
        .expect("the search field")
        .id;
    ui.search_toolbar(W, find, "abc");
    let grid = ui.toolbar_item(W, "Grid").expect("Grid").id;
    ui.click_toolbar(W, grid).expect("clicked");
    let after = events(&mut ui);
    assert!(after.contains(&AppEvent::ToolbarSearch {
        window: W,
        item: "find".into(),
        text: "abc".into()
    }));
    assert!(after.contains(&AppEvent::ToolbarChoice {
        window: W,
        item: "view".into(),
        selected: 1
    }));
}

// ---- hosted cells ----------------------------------------------------------

fn key(row: u64, column: u32) -> CellKey {
    CellKey::new(WidgetId(50), RowId(row), ColumnId(column), 1)
}

fn wanted(events: &[AppEvent]) -> Vec<Vec<CellRequest>> {
    events
        .iter()
        .filter_map(|e| match e {
            AppEvent::Node {
                kind: NodeEventKind::CellsWanted(r),
                ..
            } => Some(r.clone()),
            _ => None,
        })
        .collect()
}

fn released(events: &[AppEvent]) -> Vec<Vec<CellKey>> {
    events
        .iter()
        .filter_map(|e| match e {
            AppEvent::Node {
                kind: NodeEventKind::CellsReleased(k),
                ..
            } => Some(k.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn hosted_cells_name_their_factory_release_once_and_retire_each_factory_after() {
    let mut ui = client();
    let (f1, f2) = (CallbackId(7), CallbackId(8));
    let table = NodeId(40);
    let core = ui.core().clone();
    // Three records: rows 1 and 3 use factory 7, row 2 uses factory 8.
    for f in [f1, f2, f1] {
        core.name_cell_factory(f, true);
    }
    core.want_cells(
        table,
        vec![
            CellRequest::new(key(1, 1), f1),
            CellRequest::new(key(2, 1), f2),
            CellRequest::new(key(3, 1), f1),
        ],
    );
    let after = events(&mut ui);
    assert_eq!(
        wanted(&after),
        [vec![
            CellRequest::new(key(1, 1), f1),
            CellRequest::new(key(2, 1), f2),
            CellRequest::new(key(3, 1), f1),
        ]],
        "each cell names its own factory"
    );

    // The client builds each; a late second attach is disposed.
    let mut next = 100;
    for k in [key(1, 1), key(2, 1), key(3, 1)] {
        next += 1;
        ops(
            &mut ui,
            vec![
                Op::CreateNode {
                    id: NodeId(next),
                    kind: NodeKind::Label,
                },
                Op::AttachCell {
                    cell: k,
                    content: NodeId(next),
                },
            ],
        );
        assert_eq!(core.attached_cell(k), Some(NodeId(next)));
    }
    ops(
        &mut ui,
        vec![
            Op::CreateNode {
                id: NodeId(200),
                kind: NodeKind::Label,
            },
            Op::AttachCell {
                cell: key(1, 1),
                content: NodeId(200),
            },
        ],
    );
    assert_eq!(core.attached_cell(key(1, 1)), Some(NodeId(101)));
    // Disposed: the node is gone.
    assert_eq!(
        ui.core().apply_ops(&[Op::InsertChild {
            parent: ROOT,
            child: NodeId(200),
            before: None,
        }]),
        Err(OpError::UnknownNode(NodeId(200)))
    );

    // A sort moves rows: the cells keep their keys, nothing is released
    // and nothing retired.
    assert_eq!(events(&mut ui), []);

    // Row 2 is removed and added back: one release for the old request,
    // a new request naming factory 8 again, and factory 8 survives while
    // its record names it.
    core.release_cells(vec![key(2, 1)]);
    core.want_cells(table, vec![CellRequest::new(key(2, 1), f2)]);
    let after = events(&mut ui);
    assert_eq!(released(&after), [vec![key(2, 1)]]);
    assert_eq!(wanted(&after), [vec![CellRequest::new(key(2, 1), f2)]]);
    assert_eq!(retired(&after), []);
    // A release of a key already released sends nothing.
    core.release_cells(vec![key(2, 1), key(2, 1)]);
    let after = events(&mut ui);
    assert_eq!(released(&after), [vec![key(2, 1)]], "one per request");
    core.release_cells(vec![key(2, 1)]);
    assert_eq!(released(&events(&mut ui)), Vec::<Vec<CellKey>>::new());
    // An attach for a dead key is disposed and is no error.
    ops(
        &mut ui,
        vec![
            Op::CreateNode {
                id: NodeId(300),
                kind: NodeKind::Label,
            },
            Op::AttachCell {
                cell: key(2, 1),
                content: NodeId(300),
            },
        ],
    );
    assert!(!core.cell_is_live(key(2, 1)));

    // The records go: factory 8, which no live cell uses any more, is
    // retired with its last record; factory 7 is still used by cells.
    for f in [f1, f2, f1] {
        core.name_cell_factory(f, false);
    }
    assert_eq!(retired(&events(&mut ui)), [f2]);
    // Then the table: one release for the rest, then factory 7's one
    // retirement, after it.
    core.release_table_cells(table);
    let after = events(&mut ui);
    let mut gone = released(&after);
    assert_eq!(gone.len(), 1, "{after:?}");
    gone[0].sort_by_key(|k| k.row.0);
    assert_eq!(gone[0], [key(1, 1), key(3, 1)]);
    assert_eq!(retired(&after), [f1]);
    let last_release = after
        .iter()
        .rposition(|e| {
            matches!(
                e,
                AppEvent::Node {
                    kind: NodeEventKind::CellsReleased(_),
                    ..
                }
            )
        })
        .unwrap();
    let first_retire = after
        .iter()
        .position(|e| matches!(e, AppEvent::CallbacksRetired { .. }))
        .unwrap();
    assert!(first_retire > last_release, "{after:?}");
    core.release_table_cells(table);
    assert_eq!(events(&mut ui), [], "nothing twice");
}

#[test]
fn update_cells_needs_a_cell_grid() {
    let mut ui = client();
    ops(
        &mut ui,
        vec![Op::CreateNode {
            id: NodeId(9),
            kind: NodeKind::Label,
        }],
    );
    assert_eq!(
        ui.core().apply_ops(&[Op::UpdateCells {
            id: NodeId(9),
            frame: CellFrame::new(vec![CellEdit::ClearAll]),
        }]),
        Err(OpError::WrongKind {
            id: NodeId(9),
            expected: NodeKind::CellGrid
        })
    );
    assert_eq!(
        ui.core().apply_ops(&[Op::UpdateCells {
            id: NodeId(99),
            frame: CellFrame::new(vec![CellEdit::ClearAll]),
        }]),
        Err(OpError::UnknownNode(NodeId(99)))
    );
}

#[test]
fn attach_cell_refuses_content_that_is_attached() {
    let ui = client();
    assert_eq!(
        ui.core().apply_ops(&[Op::AttachCell {
            cell: key(1, 1),
            content: ROOT,
        }]),
        Err(OpError::RootNotDetached(ROOT))
    );
}

// ---- dialogs and toasts ------------------------------------------------------

fn label(ui: &mut HeadlessUi, id: u64, text: &str) {
    ops(
        ui,
        vec![
            Op::CreateNode {
                id: NodeId(id),
                kind: NodeKind::Label,
            },
            Op::SetProp {
                id: NodeId(id),
                prop: Prop::Text(text.into()),
            },
        ],
    );
}

fn dialog(id: u64, content: u64) -> Op {
    Op::ShowDialog {
        id,
        window: W,
        dialog: DialogSpec::new(
            "Name the note",
            vec![
                AlertButton::new("Cancel").role(ButtonRole::Cancel),
                AlertButton::new("Rename").role(ButtonRole::Default),
            ],
        ),
        content: NodeId(content),
    }
}

#[test]
fn a_dialog_in_a_client_window_shows_its_content_and_answers_once() {
    let mut ui = client();
    label(&mut ui, 2, "Content");
    ops(&mut ui, vec![dialog(5, 2)]);
    assert!(ui.has_text("Content"), "{:?}", ui.texts());
    assert!(ui.has_text("Rename"));
    ui.click("Rename");
    assert_eq!(
        events(&mut ui),
        [AppEvent::Dialog {
            id: 5,
            action: Some(1)
        }]
    );
    assert!(!ui.has_text("Content"), "closed after its answer");
    // Closing it again answers nothing more.
    ops(&mut ui, vec![Op::CloseDialog { id: 5 }]);
    assert_eq!(events(&mut ui), []);
    // The content went with the dialog; the request id stays used.
    assert!(!ui.has_text("Content"));
    label(&mut ui, 3, "Other");
    assert_eq!(
        ui.core().apply_ops(&[dialog(5, 3)]),
        Err(OpError::DuplicateRequest(5))
    );
}

#[test]
fn a_dialog_the_client_closes_answers_with_no_action() {
    let mut ui = client();
    label(&mut ui, 2, "Content");
    ops(&mut ui, vec![dialog(6, 2)]);
    ops(&mut ui, vec![Op::CloseDialog { id: 6 }]);
    assert_eq!(
        events(&mut ui),
        [AppEvent::Dialog {
            id: 6,
            action: None
        }]
    );
    assert!(!ui.has_text("Content"));
}

#[test]
fn a_dialog_whose_window_closes_answers_with_no_action() {
    let mut ui = client();
    label(&mut ui, 2, "Content");
    ops(&mut ui, vec![dialog(7, 2)]);
    ops(&mut ui, vec![Op::CloseWindow { window: W }]);
    assert_eq!(
        events(&mut ui),
        [AppEvent::Dialog {
            id: 7,
            action: None
        }]
    );
}

#[test]
fn the_client_appends_before_the_overlay_layer() {
    let mut ui = client();
    label(&mut ui, 2, "Content");
    ops(&mut ui, vec![dialog(8, 2)]);
    label(&mut ui, 3, "Appended");
    ops(
        &mut ui,
        vec![Op::InsertChild {
            parent: ROOT,
            child: NodeId(3),
            before: None,
        }],
    );
    // The dialog stays on top: the appended label is before it in paint
    // order, under the dialog's scrim.
    let appended = ui.find_by_text("Appended").unwrap();
    let content = ui.find_by_text("Content").unwrap();
    assert_eq!((ui.window_of(appended), ui.window_of(content)), (W, W));
    let order = ui.a11y_tree();
    assert!(
        order.find("Appended").unwrap() < order.find("Content").unwrap(),
        "{order}"
    );
}

#[test]
fn a_toast_action_reports_and_its_callback_retires_after() {
    let mut ui = client();
    let mut toast = ToastSpec::new("saved", "Saved");
    toast.action = Some(ToastActionSpec::new("Undo", CallbackId(9)));
    ops(&mut ui, vec![Op::ShowToast { window: W, toast }]);
    assert!(ui.has_text("Saved"), "{:?}", ui.texts());
    ui.click("Undo");
    let after = events(&mut ui);
    assert_eq!(
        after.first(),
        Some(&AppEvent::ToastAction {
            window: W,
            id: "saved".into(),
            callback: CallbackId(9)
        }),
        "{after:?}"
    );
    let mut all = after;
    ui.advance_timers(60_000);
    all.extend(events(&mut ui));
    assert_eq!(retired(&all), [CallbackId(9)], "{all:?}");
}

#[test]
fn a_toast_that_times_out_retires_its_callback_unrun() {
    let mut ui = client();
    let mut toast = ToastSpec::new("saved", "Saved");
    toast.action = Some(ToastActionSpec::new("Undo", CallbackId(9)));
    toast.timeout_ms = 1_000;
    ops(&mut ui, vec![Op::ShowToast { window: W, toast }]);
    assert_eq!(events(&mut ui), []);
    ui.advance_timers(5_000);
    let after = events(&mut ui);
    assert!(!ui.has_text("Saved"));
    assert_eq!(
        after,
        [AppEvent::CallbacksRetired {
            callbacks: vec![CallbackId(9)]
        }]
    );
}

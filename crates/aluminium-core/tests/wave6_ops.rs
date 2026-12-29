//! The ops of `WAVE6.md` §2.5 on the existing Rust components (W6-A2):
//! alerts, windows, commands and their menus, toolbars, context menus and
//! the hosted-cell ledger, driven as an ops client drives them, with the
//! answers read from the app events.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::protocol::*;
use aluminium_core::tree::*;
use aluminium_core::{App, UiCore};
use std::cell::RefCell;
use std::rc::Rc;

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
fn an_alert_with_no_cancel_button_whose_window_closes_is_answered_with_none() {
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

/// An alert with a Cancel button, at 1.
fn show_alert(id: u64) -> Op {
    let mut options = AlertOptions::new("Sure?");
    options.buttons = vec![
        AlertButton::new("OK"),
        AlertButton::new("Cancel").role(ButtonRole::Cancel),
    ];
    Op::ShowAlert {
        id,
        window: Some(W),
        options,
    }
}

fn file_dialog(id: u64) -> Op {
    Op::ShowFileDialog {
        id,
        window: W,
        kind: FileDialogKind::Open,
        options: FileDialogOptions::default(),
    }
}

/// A client whose events go to a sink, as a binding's do.
fn client_with_sink() -> (HeadlessUi, Rc<RefCell<Vec<AppEvent>>>) {
    let ui = client();
    let heard = Rc::new(RefCell::new(Vec::new()));
    let sink = heard.clone();
    ui.core()
        .set_app_event_sink(move |events| sink.borrow_mut().extend(events));
    (ui, heard)
}

/// The answers among what the sink heard.
fn answers(heard: &RefCell<Vec<AppEvent>>) -> Vec<AppEvent> {
    heard
        .borrow()
        .iter()
        .filter(|e| matches!(e, AppEvent::Alert { .. } | AppEvent::FileDialog { .. }))
        .cloned()
        .collect()
}

#[test]
fn a_closing_window_cancels_its_alert_and_file_dialog_and_late_answers_are_dropped() {
    let cancelled = [
        AppEvent::Alert {
            id: 1,
            button: Some(1),
            suppressed: false,
        },
        AppEvent::FileDialog {
            id: 2,
            paths: Vec::new(),
        },
    ];
    // Another window stays open, so the app goes on; or this one is the
    // last, and the answers go with the final batch.
    for last in [false, true] {
        let (mut ui, heard) = client_with_sink();
        if !last {
            ops(
                &mut ui,
                vec![
                    Op::CreateNode {
                        id: NodeId(90),
                        kind: NodeKind::Column,
                    },
                    Op::OpenWindow {
                        window: WindowId(2),
                        options: WindowOptions::new("Other"),
                        root: NodeId(90),
                    },
                ],
            );
        }
        ops(&mut ui, vec![show_alert(1), file_dialog(2)]);
        let (alert, _) = ui.only_alert();
        let file = *ui.file_dialogs.keys().next().expect("a file dialog");
        // The user closes the window, and the client agrees.
        ui.request_close(W);
        ops(&mut ui, vec![Op::CloseWindow { window: W }]);
        let mut got = answers(&heard);
        got.sort_by_key(|e| matches!(e, AppEvent::FileDialog { .. }));
        assert_eq!(got, cancelled, "last window: {last}");
        assert_eq!(ui.is_quit(), last);
        // The panels were up as the window closed: their answers come late.
        ui.deliver(Event::AlertCompleted {
            id: alert,
            button: Some(0),
            suppressed: false,
        });
        ui.deliver(Event::FileDialogFinished(FileDialogResult::new(
            file,
            vec!["/late".into()],
        )));
        ui.flush();
        assert_eq!(answers(&heard).len(), 2, "one answer each: {heard:?}");
    }
}

#[test]
fn an_app_alert_still_up_when_the_app_quits_is_answered_in_the_final_batch() {
    let (mut ui, heard) = client_with_sink();
    ops(
        &mut ui,
        vec![Op::ShowAlert {
            id: 1,
            window: None,
            options: AlertOptions::new("App"),
        }],
    );
    ops(&mut ui, vec![Op::CloseWindow { window: W }]);
    assert!(ui.is_quit());
    assert_eq!(
        answers(&heard),
        [AppEvent::Alert {
            id: 1,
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

// ---- announcements (W6-AN) -----------------------------------------------

fn say(window: Option<WindowId>, message: &str, priority: AnnouncementPriority) -> Op {
    Op::Announce {
        window,
        message: message.into(),
        priority,
    }
}

/// A client's message is read out as Rust's `announce_with` has it read,
/// and nothing answers it. An empty one does nothing.
#[test]
fn a_client_announces_in_a_window_or_for_the_app() {
    use AnnouncementPriority::{Assertive, Polite};
    let mut ui = client();
    ops(
        &mut ui,
        vec![
            say(Some(W), "Saved", Polite),
            say(Some(W), "", Assertive),
            say(None, "Offline", Assertive),
        ],
    );
    assert_eq!(
        ui.chrome.announcements,
        [
            (Some(W), "Saved".to_string()),
            (None, "Offline".to_string())
        ]
    );
    assert_eq!(
        ui.chrome.assertive_announcements,
        [(None, "Offline".to_string())]
    );
    assert_eq!(events(&mut ui), []);
}

/// A window that is not open is refused, an empty message or not; what the
/// batch has after it is not applied.
#[test]
fn an_announcement_for_a_window_that_is_not_open_is_refused() {
    let mut ui = client();
    let polite = AnnouncementPriority::Polite;
    let gone = WindowId(9);
    for message in ["Saved", ""] {
        let batch = [say(Some(gone), message, polite), say(Some(W), "x", polite)];
        assert_eq!(
            ui.core().apply_ops(&batch),
            Err(OpError::UnknownWindow(gone)),
            "{message:?}"
        );
    }
    // Another window keeps the app from quitting.
    let root = NodeId(2);
    ops(
        &mut ui,
        vec![
            Op::CreateNode {
                id: root,
                kind: NodeKind::Column,
            },
            Op::OpenWindow {
                window: WindowId(2),
                options: WindowOptions::new("Other"),
                root,
            },
            Op::CloseWindow { window: W },
        ],
    );
    assert_eq!(
        ui.core().apply_ops(&[say(Some(W), "Closed", polite)]),
        Err(OpError::UnknownWindow(W))
    );
    ui.flush();
    assert!(ui.chrome.announcements.is_empty());
}

/// Before the app has started a message waits for it, and goes with its
/// window; a backend that cannot announce gets none.
#[test]
fn an_early_announcement_waits_and_one_without_the_capability_is_left_out() {
    let polite = AnnouncementPriority::Polite;
    let second = WindowId(2);
    for able in [true, false] {
        let mut caps = headless_capabilities();
        caps.announcements = able;
        let core = UiCore::new(App::new().name("Ops"));
        let open = |window, root| {
            [
                Op::CreateNode {
                    id: root,
                    kind: NodeKind::Column,
                },
                Op::OpenWindow {
                    window,
                    options: WindowOptions::new("Ops"),
                    root,
                },
            ]
        };
        core.apply_ops(&open(W, ROOT)).unwrap();
        core.apply_ops(&open(second, NodeId(2))).unwrap();
        core.apply_ops(&[
            say(Some(W), "Early", polite),
            say(Some(second), "Of a closed window", polite),
            Op::CloseWindow { window: second },
        ])
        .unwrap();
        let mut ui = HeadlessUi::from_core(core, caps);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        ops(&mut ui, vec![say(None, "Late", polite)]);
        let said: Vec<&str> = ui
            .chrome
            .announcements
            .iter()
            .map(|(_, text)| text.as_str())
            .collect();
        let expected: &[&str] = if able { &["Early", "Late"] } else { &[] };
        assert_eq!(said, expected);
    }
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
            row_menu: None,
        }]
    );
}

/// Replace the command and disable the new one, while a menu is open.
fn replace_and_disable(ui: &mut HeadlessUi) {
    ops(
        ui,
        vec![
            commands(2),
            Op::SetCommandState {
                command: "file.save".into(),
                enabled: false,
                checked: None,
            },
        ],
    );
}

#[test]
fn a_command_replaced_and_disabled_while_its_menu_is_open_runs_then_retires() {
    let mut ui = client();
    ops(&mut ui, vec![commands(1)]);
    ui.open_menu_bar();
    replace_and_disable(&mut ui);
    assert!(!ui.menu_item(&["File", "Save"]).unwrap().enabled);
    assert_eq!(retired(&events(&mut ui)), [], "the open menu holds it");

    // The user chooses from the menu as it opened, and it closes: the old
    // callback runs, then retires, with no other menu opened since.
    ui.choose_menu_item(&["File", "Save"])
        .expect("as it opened: enabled");
    let after = events(&mut ui);
    assert_eq!(
        after,
        [
            AppEvent::Command {
                id: "file.save".into(),
                callback: CallbackId(1),
                window: Some(W),
                row_menu: None,
            },
            AppEvent::CallbacksRetired {
                callbacks: vec![CallbackId(1)]
            },
        ]
    );
    ui.open_menu_bar();
    ui.close_menu_bar();
    assert_eq!(events(&mut ui), [], "retired once");
}

#[test]
fn a_replaced_menu_bar_closed_without_a_choice_retires_its_callbacks_at_once() {
    let mut ui = client();
    ops(&mut ui, vec![commands(1)]);
    ui.open_menu_bar();
    ops(&mut ui, vec![commands(2)]);
    ops(&mut ui, vec![commands(3)]);
    assert_eq!(
        retired(&events(&mut ui)),
        [CallbackId(2)],
        "a bar nobody saw goes at once; the open one stays"
    );
    // Escape. Nothing opens after it.
    ui.close_menu_bar();
    assert_eq!(
        events(&mut ui),
        [AppEvent::CallbacksRetired {
            callbacks: vec![CallbackId(1)]
        }]
    );
}

#[test]
fn a_replacement_with_no_menu_open_retires_the_old_callbacks_at_once() {
    let mut ui = client();
    ops(&mut ui, vec![commands(1)]);
    ui.open_menu_bar();
    ui.close_menu_bar();
    ops(&mut ui, vec![commands(2)]);
    assert_eq!(retired(&events(&mut ui)), [CallbackId(1)]);
}

/// The commands, a toolbar with Save, and a window, in the order `order`
/// says, applied before `init` or after it.
fn commands_and_toolbar(before_init: bool, commands_first: bool) -> HeadlessUi {
    let core = UiCore::new(App::new().name("Ops"));
    let mut batch = vec![
        Op::CreateNode {
            id: ROOT,
            kind: NodeKind::Column,
        },
        Op::OpenWindow {
            window: W,
            options: WindowOptions::new("Ops"),
            root: ROOT,
        },
    ];
    let empty = Op::SetToolbar {
        window: W,
        items: Vec::new(),
    };
    let toolbar = Op::SetToolbar {
        window: W,
        items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
            "file.save".into(),
        ))],
    };
    match commands_first {
        true => batch.extend([commands(1), toolbar]),
        // An empty toolbar before any command is known.
        false => batch.extend([empty, commands(1), toolbar]),
    }
    if before_init {
        core.apply_ops(&batch).expect("ops apply");
        batch.clear();
    }
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let first = ui.core().init();
    ui.apply_mutations(first);
    ops(&mut ui, batch);
    events(&mut ui);
    ui
}

#[test]
fn commands_and_a_toolbar_install_whenever_and_in_whatever_order_they_are_set() {
    for before_init in [true, false] {
        for commands_first in [true, false] {
            let case = format!("before init: {before_init}, commands first: {commands_first}");
            let mut ui = commands_and_toolbar(before_init, commands_first);
            ui.choose_menu_item(&["File", "Save"])
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(
                invoked(&events(&mut ui)),
                [("file.save".to_string(), CallbackId(1))],
                "{case}"
            );
            // Both follow a replacement.
            ops(&mut ui, vec![commands(2)]);
            assert_eq!(retired(&events(&mut ui)), [CallbackId(1)], "{case}");
            let item = ui.toolbar_item(W, "Save").expect("a Save item").id;
            ui.click_toolbar(W, item).expect("clicked");
            ui.choose_menu_item(&["File", "Save"]).expect("chosen");
            let twice = ("file.save".to_string(), CallbackId(2));
            assert_eq!(invoked(&events(&mut ui)), [twice.clone(), twice], "{case}");
        }
    }
}

#[test]
fn alerts_and_file_dialogs_asked_for_before_init_are_shown_at_init() {
    let core = UiCore::new(App::new().name("Ops"));
    core.apply_ops(&[
        Op::CreateNode {
            id: ROOT,
            kind: NodeKind::Column,
        },
        Op::OpenWindow {
            window: W,
            options: WindowOptions::new("Ops"),
            root: ROOT,
        },
        show_alert(1),
        file_dialog(2),
    ])
    .expect("ops apply");
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let first = ui.core().init();
    ui.apply_mutations(first);
    assert_eq!(events(&mut ui), [], "nothing answered yet");
    let (shown, _) = ui.only_alert();
    ui.complete_alert(shown, Some(0));
    let file = *ui.file_dialogs.keys().next().expect("a file dialog");
    ui.finish_file_dialog(file, vec!["/a".into()]);
    assert_eq!(
        events(&mut ui),
        [
            AppEvent::Alert {
                id: 1,
                button: Some(0),
                suppressed: false
            },
            AppEvent::FileDialog {
                id: 2,
                paths: vec!["/a".into()]
            },
        ]
    );
}

#[test]
fn a_command_that_becomes_a_toggle_shows_its_check() {
    let mut ui = commands_and_toolbar(false, true);
    let state = |checked| Op::SetCommandState {
        command: "file.save".into(),
        enabled: true,
        checked,
    };
    for checked in [Some(true), Some(false), None, Some(true)] {
        ops(&mut ui, vec![state(checked)]);
        assert_eq!(ui.menu_item(&["File", "Save"]).unwrap().checked, checked);
        assert_eq!(ui.toolbar_item(W, "Save").unwrap().checked, checked);
    }
    assert_eq!(retired(&events(&mut ui)), [], "the command is the same");
    ui.choose_menu_item(&["File", "Save"]).expect("chosen");
    assert_eq!(invoked(&events(&mut ui)).len(), 1);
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
    // Replace the command while the context menu is open, then close it.
    assert!(ui.request_context_menu(target, 1.0, 1.0));
    assert!(ui.context_menu_item(&["Save"]).is_some());
    ops(&mut ui, vec![commands(2)]);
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

/// A row's menu comes and goes with commands of its own, often while the
/// user types in the toolbar's search field: what shows none of them stays.
#[test]
fn commands_only_a_context_menu_shows_do_not_rebuild_the_toolbar() {
    let with_menu = |own: Option<u64>, save_enabled: bool| {
        let Op::SetCommands {
            mut commands,
            groups,
            standard,
        } = commands(1)
        else {
            unreachable!()
        };
        commands[0].enabled = save_enabled;
        if let Some(callback) = own {
            commands.push(CommandSpec::new("own", "Own", CallbackId(callback)));
        }
        Op::SetCommands {
            commands,
            groups,
            standard,
        }
    };
    let mut ui = client();
    let toolbar = Op::SetToolbar {
        window: W,
        items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
            "file.save".into(),
        ))],
    };
    ops(&mut ui, vec![with_menu(Some(7), true), toolbar]);
    let item = ui.toolbar_item(W, "Save").expect("Save").id;
    let menu = ui.menu_item(&["File", "Save"]).expect("Save").id;
    events(&mut ui);

    // Its callback changes, then it goes: each id retires, nothing else.
    ops(&mut ui, vec![with_menu(Some(8), true)]);
    assert_eq!(retired(&events(&mut ui)), [CallbackId(7)]);
    ops(&mut ui, vec![with_menu(None, false)]);
    assert_eq!(retired(&events(&mut ui)), [CallbackId(8)]);
    assert_eq!(ui.toolbar_item(W, "Save").expect("Save").id, item);
    assert_eq!(ui.menu_item(&["File", "Save"]).expect("Save").id, menu);
    // What was sent with it is what they show, and state still reaches them.
    assert!(!ui.toolbar_item(W, "Save").expect("Save").enabled);
    assert!(!ui.menu_item(&["File", "Save"]).expect("Save").enabled);
    ops(
        &mut ui,
        vec![Op::SetCommandState {
            command: "file.save".into(),
            enabled: true,
            checked: None,
        }],
    );
    ui.click_toolbar(W, item).expect("clicked");
    assert_eq!(
        invoked(&events(&mut ui)),
        [("file.save".to_string(), CallbackId(1))]
    );

    // A command they show, replaced: both follow.
    ops(&mut ui, vec![commands(2)]);
    assert_eq!(retired(&events(&mut ui)), [CallbackId(1)]);
    let item = ui.toolbar_item(W, "Save").expect("Save").id;
    ui.click_toolbar(W, item).expect("clicked");
    assert_eq!(
        invoked(&events(&mut ui)),
        [("file.save".to_string(), CallbackId(2))]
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

/// The least a rows core does with a sort: the rows of `order`, reversed
/// when the header is clicked, each kept (their cells are attached).
struct Sorter {
    table: WidgetId,
    order: RefCell<Vec<u64>>,
}

impl aluminium_core::runtime::WidgetOwner for Sorter {
    fn event(&self, event: Event) -> aluminium_core::runtime::OwnerReply {
        let Event::SortRequested { .. } = event else {
            return Vec::new().into();
        };
        let mut order = self.order.borrow_mut();
        order.reverse();
        let held = order.iter().zip(0..).map(|(r, i)| (RowId(*r), i));
        vec![Mutation::EditRows {
            id: self.table,
            revision: 2,
            edit: RowEdit::Reset {
                count: order.len() as u32,
                held: held.collect(),
            },
            anchor: AnchorRule::KeepTop,
        }]
        .into()
    }
}

#[test]
fn a_sort_moves_the_rows_and_neither_releases_nor_retires_their_cells() {
    let mut ui = client();
    let core = ui.core().clone();
    let table = core.reserve_widget_id(NativeParent::Window(W));
    core.set_widget_owner(
        table,
        Some(Rc::new(Sorter {
            table,
            order: RefCell::new(vec![1, 2, 3]),
        })),
    );
    let mut column = TableColumnSpec::new(ColumnId(1), "Name", 100.0);
    column.sortable = true;
    let mut model = TableModel::new(vec![column], 24.0);
    model.header = true;
    let rows = [1u64, 2, 3]
        .map(|r| TableRow::new(RowId(r), r as u32 - 1, 24.0, vec![TableCell::text("row")]));
    ui.apply_mutations(vec![
        Mutation::Create {
            id: table,
            kind: WidgetKind::Table,
            parent: NativeParent::Window(W),
            props: vec![Prop::TableModel(Box::new(model))],
            before: None,
        },
        Mutation::EditRows {
            id: table,
            revision: 1,
            edit: RowEdit::Reset {
                count: 3,
                held: Vec::new(),
            },
            anchor: AnchorRule::Start,
        },
        Mutation::PutRows {
            id: table,
            rows: rows.to_vec(),
        },
        Mutation::SetFrame {
            id: table,
            frame: Rect::new(0.0, 0.0, 300.0, 240.0),
        },
    ]);
    let cell = |row| CellKey::new(table, RowId(row), ColumnId(1), 1);
    let f = CallbackId(7);
    core.name_cell_factory(f, true);
    core.want_cells(
        NodeId(40),
        (1..=3).map(|r| CellRequest::new(cell(r), f)).collect(),
    );
    for row in 1..=3 {
        label(&mut ui, 100 + row, "Content");
        ops(&mut ui, vec![attach(cell(row), 100 + row)]);
    }
    events(&mut ui);
    assert_eq!(ui.table(table).index_of(RowId(1)), Some(0));

    ui.click_table_header(table, ColumnId(1));
    assert_eq!(ui.table(table).index_of(RowId(1)), Some(2), "sorted");
    assert_eq!(ui.table(table).index_of(RowId(3)), Some(0));
    // Nothing released, retired or asked for: the cells went with them.
    assert_eq!(events(&mut ui), []);
    for row in 1..=3 {
        assert_eq!(core.attached_cell(cell(row)), Some(NodeId(100 + row)));
        ops(
            &mut ui,
            vec![Op::SetProp {
                id: NodeId(100 + row),
                prop: Prop::Text("Still there".into()),
            }],
        );
    }
}

/// The client answers slowly: the content it built for a cell arrives
/// after the row was removed, added back and asked for anew.
#[test]
fn content_for_an_old_identity_never_fills_the_new_request() {
    let mut ui = client();
    let core = ui.core().clone();
    let f = CallbackId(7);
    let gone = |ui: &HeadlessUi, node| {
        ui.core().apply_ops(&[Op::SetProp {
            id: NodeId(node),
            prop: Prop::Text("Edited".into()),
        }]) == Err(OpError::UnknownNode(NodeId(node)))
    };
    let old = key(2, 1);
    // The key that comes back gets a new row id; a cell whose content is
    // built anew in the same row gets a new mount.
    let mut remounted = key(2, 1);
    remounted.mount = 2;
    let mut node = 100;
    for new in [key(9, 1), remounted] {
        core.want_cells(NodeId(40), vec![CellRequest::new(old, f)]);
        core.release_cells(vec![old]);
        core.want_cells(NodeId(40), vec![CellRequest::new(new, f)]);
        let after = events(&mut ui);
        assert_eq!(wanted(&after).len(), 2);
        assert_eq!(released(&after), [vec![old]]);
        // The late one: disposed, no error, and the new cell still waits.
        label(&mut ui, node, "Old");
        ops(&mut ui, vec![attach(old, node)]);
        assert_eq!(core.attached_cell(new), None);
        assert!(gone(&ui, node));
        // Then the one it asked for.
        label(&mut ui, node + 1, "New");
        ops(&mut ui, vec![attach(new, node + 1)]);
        assert_eq!(core.attached_cell(new), Some(NodeId(node + 1)));
        assert!(!gone(&ui, node + 1));
        // The old key's release, again, does not touch the new cell.
        core.release_cells(vec![old]);
        assert_eq!(events(&mut ui), []);
        assert!(core.cell_is_live(new));
        core.release_cells(vec![new]);
        assert_eq!(released(&events(&mut ui)), [vec![new]]);
        node += 2;
    }
}

/// A client whose node 40, inside node 41 in its window, stands for a
/// table.
fn client_with_table() -> HeadlessUi {
    let mut ui = client();
    ops(
        &mut ui,
        vec![
            Op::CreateNode {
                id: NodeId(40),
                kind: NodeKind::Column,
            },
            Op::CreateNode {
                id: NodeId(41),
                kind: NodeKind::Column,
            },
            Op::InsertChild {
                parent: NodeId(41),
                child: NodeId(40),
                before: None,
            },
            Op::InsertChild {
                parent: ROOT,
                child: NodeId(41),
                before: None,
            },
        ],
    );
    ui
}

fn attach(cell: CellKey, content: u64) -> Op {
    Op::AttachCell {
        cell,
        content: NodeId(content),
    }
}

#[test]
fn attaching_the_same_content_again_changes_nothing() {
    let mut ui = client_with_table();
    let core = ui.core().clone();
    let f = CallbackId(7);
    core.want_cells(
        NodeId(40),
        vec![
            CellRequest::new(key(1, 1), f),
            CellRequest::new(key(2, 1), f),
        ],
    );
    label(&mut ui, 100, "Content");
    ops(&mut ui, vec![attach(key(1, 1), 100)]);
    ops(
        &mut ui,
        vec![attach(key(1, 1), 100), attach(key(1, 1), 100)],
    );
    assert_eq!(core.attached_cell(key(1, 1)), Some(NodeId(100)));
    // Alive: the client can still write to it.
    ops(
        &mut ui,
        vec![Op::SetProp {
            id: NodeId(100),
            prop: Prop::Text("Edited".into()),
        }],
    );
    // One node cannot be the content of two cells.
    assert_eq!(
        core.apply_ops(&[attach(key(2, 1), 100)]),
        Err(OpError::RootNotDetached(NodeId(100)))
    );
    assert_eq!(released(&events(&mut ui)), Vec::<Vec<CellKey>>::new());
}

#[test]
fn closing_the_window_or_removing_the_table_releases_each_live_cell_once() {
    enum End {
        CloseWindow,
        RemoveTable,
        RemoveParent,
        Quit,
        /// In no window: no window's close releases them, only the end.
        QuitDetached,
    }
    for (name, end) in [
        ("close", End::CloseWindow),
        ("remove", End::RemoveTable),
        ("remove its parent", End::RemoveParent),
        ("quit", End::Quit),
        ("quit with the table in no window", End::QuitDetached),
    ] {
        let mut ui = client_with_table();
        let table = match end {
            End::QuitDetached => NodeId(42),
            _ => NodeId(40),
        };
        if table == NodeId(42) {
            let kind = NodeKind::Column;
            ops(&mut ui, vec![Op::CreateNode { id: table, kind }]);
        }
        let core = ui.core().clone();
        let f = CallbackId(7);
        core.name_cell_factory(f, true);
        core.want_cells(
            table,
            vec![
                CellRequest::new(key(1, 1), f),
                CellRequest::new(key(2, 1), f),
                CellRequest::new(key(3, 1), f),
            ],
        );
        core.release_cells(vec![key(2, 1)]);
        label(&mut ui, 100, "Content");
        ops(&mut ui, vec![attach(key(1, 1), 100)]);
        // Rows still name the factory when the app ends; when only the
        // table goes, its rows core lets go of it.
        if matches!(end, End::RemoveTable | End::RemoveParent) {
            core.name_cell_factory(f, false);
        }
        events(&mut ui);
        let heard = Rc::new(RefCell::new(Vec::new()));
        let sink = heard.clone();
        core.set_app_event_sink(move |events| sink.borrow_mut().extend(events));
        match end {
            End::CloseWindow => ops(&mut ui, vec![Op::CloseWindow { window: W }]),
            End::RemoveTable => ops(&mut ui, vec![Op::RemoveNode { id: NodeId(40) }]),
            End::RemoveParent => ops(&mut ui, vec![Op::RemoveNode { id: NodeId(41) }]),
            End::QuitDetached => ops(&mut ui, vec![Op::CloseWindow { window: W }]),
            End::Quit => {
                ui.request_quit();
                ops(&mut ui, vec![Op::CloseWindow { window: W }]);
            }
        }
        let heard = heard.borrow().clone();
        let mut gone: Vec<CellKey> = released(&heard).concat();
        gone.sort_by_key(|k| k.row.0);
        assert_eq!(gone, [key(1, 1), key(3, 1)], "{name}: {heard:?}");
        assert_eq!(retired(&heard), [f], "{name}");
        let release = heard
            .iter()
            .rposition(|e| !released(std::slice::from_ref(e)).is_empty());
        let retire = heard
            .iter()
            .position(|e| !retired(std::slice::from_ref(e)).is_empty());
        assert!(retire > release, "{name}: {heard:?}");
        assert!(!core.cell_is_live(key(1, 1)));
    }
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

/// The app ends with its commands, a toolbar, a context menu and a toast
/// up: whatever can invoke a callback goes, so each retires in the final
/// batch, after its last use and exactly once.
#[test]
fn the_final_batch_retires_every_callback_still_registered() {
    let (mut ui, heard) = client_with_sink();
    let mut toast = ToastSpec::new("saved", "Saved");
    toast.action = Some(ToastActionSpec::new("Undo", CallbackId(9)));
    // Enough of them that no map gives their order by chance.
    let mut many = commands(21);
    if let Op::SetCommands { commands, .. } = &mut many {
        for i in 22..30u64 {
            let id = format!("more.{i}");
            commands.push(CommandSpec::new(id, format!("More {i}"), CallbackId(i)));
        }
    }
    ops(
        &mut ui,
        vec![
            many,
            Op::SetToolbar {
                window: W,
                items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
                    "file.save".into(),
                ))],
            },
            Op::SetContextMenu {
                id: ROOT,
                entries: vec![MenuEntrySpec::Command("file.save".into())],
            },
            Op::ShowToast { window: W, toast },
        ],
    );
    ui.choose_menu_item(&["File", "Save"]).expect("chosen");
    let item = ui.toolbar_item(W, "Save").expect("a Save item").id;
    ui.click_toolbar(W, item).expect("clicked");
    assert_eq!(retired(&heard.borrow()), []);
    ops(&mut ui, vec![Op::CloseWindow { window: W }]);
    let heard = heard.borrow().clone();
    assert_eq!(invoked(&heard).len(), 2);
    // The toast's with its window, then the rest in the order of the ids,
    // whatever held each.
    let mut expected = vec![CallbackId(9)];
    expected.extend((21..30).map(CallbackId));
    expected.push(CallbackId(100));
    assert_eq!(retired(&heard), expected, "{heard:?}");
    let last_use = heard
        .iter()
        .rposition(|e| matches!(e, AppEvent::Command { .. }));
    let retire = heard
        .iter()
        .position(|e| !retired(std::slice::from_ref(e)).is_empty());
    assert!(retire > last_use, "{heard:?}");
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

// ---- pointer events ----------------------------------------------------------

/// The pointer phases node 60 reported since the last call.
fn phases(ui: &mut HeadlessUi) -> Vec<(PointerPhase, f32, f32)> {
    events(ui)
        .into_iter()
        .filter_map(|e| match e {
            AppEvent::Node {
                id: NodeId(60),
                kind: NodeEventKind::Pointer(p),
                ..
            } => Some((p.phase, p.x, p.y)),
            _ => None,
        })
        .collect()
}

/// A press at `(5, 6)` in the surface, a drag to `(9, 9)` and the release.
fn press_and_drag(ui: &mut HeadlessUi) -> Vec<(PointerPhase, f32, f32)> {
    let id = ui.only(WidgetKind::Surface);
    let f = ui.absolute_frame(id);
    ui.pointer_down(W, f.x + 5.0, f.y + 6.0, PointerButton::Primary);
    ui.pointer_move(W, f.x + 9.0, f.y + 9.0);
    ui.pointer_up(W, f.x + 9.0, f.y + 9.0, PointerButton::Primary);
    phases(ui)
}

#[test]
fn listening_for_the_pointer_on_a_mounted_surface_delivers_it() {
    let surface = NodeId(60);
    let mut ui = client();
    let mut style = aluminium_core::Style::default();
    style.width = aluminium_core::Dim::Px(80.0);
    style.height = aluminium_core::Dim::Px(40.0);
    ops(
        &mut ui,
        vec![
            Op::CreateNode {
                id: surface,
                kind: NodeKind::Surface,
            },
            Op::SetStyle { id: surface, style },
            Op::InsertChild {
                parent: ROOT,
                child: surface,
                before: None,
            },
        ],
    );
    assert_eq!(press_and_drag(&mut ui), [], "nobody listens");
    let listen = |events| Op::Listen {
        id: surface,
        events,
    };
    ops(&mut ui, vec![listen(EventMask::POINTER)]);
    use PointerPhase::{Down, Move, Up};
    let whole = [(Down, 5.0, 6.0), (Move, 9.0, 9.0), (Up, 9.0, 9.0)];
    assert_eq!(press_and_drag(&mut ui), whole);
    // A mask the client set itself stays: presses only.
    ops(
        &mut ui,
        vec![Op::SetProp {
            id: surface,
            prop: Prop::PointerEvents(PointerMask::PRESS),
        }],
    );
    assert_eq!(press_and_drag(&mut ui), [whole[0], whole[2]]);
    ops(&mut ui, vec![listen(EventMask::POINTER)]);
    assert_eq!(press_and_drag(&mut ui), [whole[0], whole[2]]);
    ops(&mut ui, vec![listen(EventMask::NONE)]);
    assert_eq!(press_and_drag(&mut ui), []);
}

#[test]
fn a_surface_nobody_listens_to_any_more_lets_the_pointer_through() {
    let mut ui = client();
    let surface = NodeId(60);
    ops(
        &mut ui,
        vec![
            Op::CreateNode {
                id: surface,
                kind: NodeKind::Surface,
            },
            Op::InsertChild {
                parent: ROOT,
                child: surface,
                before: None,
            },
            Op::Listen {
                id: surface,
                events: EventMask::POINTER,
            },
        ],
    );
    let id = ui.only(WidgetKind::Surface);
    let mask = |ui: &HeadlessUi| ui.widget(id).pointer_events;
    assert_eq!(mask(&ui), PointerMask::PRESS | PointerMask::DRAG);
    ops(
        &mut ui,
        vec![Op::Listen {
            id: surface,
            events: EventMask::NONE,
        }],
    );
    assert_eq!(mask(&ui), PointerMask::NONE);
}

/// A surface the client gives an accessible range reports the value an
/// assistive technology asks for, on a step of the range; its app's own
/// listener is the only one that hears it.
#[test]
fn a_range_adjusted_by_assistive_technology_is_told_to_its_node() {
    let mut ui = client();
    let surface = NodeId(60);
    let range = AccessibilityRange::new(0.5, 0.0, 1.0, 0.25);
    ops(
        &mut ui,
        vec![
            Op::CreateNode {
                id: surface,
                kind: NodeKind::Surface,
            },
            Op::SetProp {
                id: surface,
                prop: Prop::AccessibilityRole(AccessibilityRole::Slider),
            },
            Op::SetProp {
                id: surface,
                prop: Prop::AccessibilityRange(Some(Box::new(range))),
            },
            Op::InsertChild {
                parent: ROOT,
                child: surface,
                before: None,
            },
        ],
    );
    let id = ui.only(WidgetKind::Surface);
    ui.adjust_accessibility(id, 0.75);
    assert_eq!(events(&mut ui), [], "nobody listens");
    ops(
        &mut ui,
        vec![Op::Listen {
            id: surface,
            events: EventMask::VALUE,
        }],
    );
    ui.adjust_accessibility(id, 0.75);
    ui.adjust_accessibility(id, 7.0);
    let told: Vec<NodeEventKind> = events(&mut ui)
        .into_iter()
        .map(|e| match e {
            AppEvent::Node { id, kind, .. } if id == surface => kind,
            other => panic!("{other:?}"),
        })
        .collect();
    let adjusted = NodeEventKind::AccessibilityAdjusted;
    assert_eq!(told, [adjusted(0.75), adjusted(1.0)]);
}

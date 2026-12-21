//! The shell ops' reactive state (`runtime/shell_ops.rs`): what a replaced
//! command set leaves behind.

use crate::headless::{headless_capabilities, HeadlessUi};
use crate::reactive::live_counts;
use crate::runtime::UiCore;
use crate::tree::*;
use crate::App;

/// Replacing a command set, with its menu bar and a toolbar button
/// installed, disposes the old set: nothing grows (Astra round 1).
#[test]
fn replacing_a_command_set_leaves_no_reactive_state_behind() {
    let core = UiCore::new(App::new().name("Ops"));
    let window = crate::protocol::WindowId(1);
    core.apply_ops(&[
        Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::Column,
        },
        Op::OpenWindow {
            window,
            options: WindowOptions::new("Ops"),
            root: NodeId(1),
        },
    ])
    .unwrap();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let replace = |ui: &mut HeadlessUi, callback: u64| {
        let save = CommandSpec::new("file.save", "Save", CallbackId(callback));
        let new = CommandSpec::new("file.new", "New", CallbackId(callback + 1));
        ui.core()
            .apply_ops(&[Op::SetCommands {
                commands: vec![save, new],
                groups: vec![(
                    CommandGroupSpec::File,
                    vec![
                        MenuEntrySpec::Command("file.new".into()),
                        MenuEntrySpec::Command("file.save".into()),
                    ],
                )],
                standard: StandardCommandsSpec::ALL,
            }])
            .unwrap();
        ui.flush();
        ui.core().take_app_events()
    };
    replace(&mut ui, 1);
    ui.core()
        .apply_ops(&[Op::SetToolbar {
            window,
            items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
                "file.save".into(),
            ))],
        }])
        .unwrap();
    ui.flush();
    // Used as the user would, so the bar was on screen once.
    ui.choose_menu_item(&["File", "Save"]).unwrap();
    replace(&mut ui, 10);
    let warm = live_counts();
    for i in 0..100 {
        let events = replace(&mut ui, 100 + 10 * i);
        // The set before this one goes at once, callbacks and all.
        let retired = events.iter().any(|e| {
            matches!(e, AppEvent::CallbacksRetired { callbacks }
                if callbacks.contains(&CallbackId(if i == 0 { 10 } else { 90 + 10 * i })))
        });
        assert!(retired, "round {i}: {events:?}");
    }
    assert_eq!(live_counts(), warm, "(signals, effects, scopes)");
}

/// Whole lives of an ops client, commands, toolbar, toast and all, leave
/// nothing in the reactive runtime (Astra round 2).
#[test]
fn a_core_that_quit_and_dropped_leaves_no_reactive_state_behind() {
    let window = crate::protocol::WindowId(1);
    let life = |ending: usize| {
        let core = UiCore::new(App::new().name("Ops"));
        core.apply_ops(&[
            Op::CreateNode {
                id: NodeId(1),
                kind: NodeKind::Column,
            },
            Op::OpenWindow {
                window,
                options: WindowOptions::new("Ops"),
                root: NodeId(1),
            },
            Op::SetCommands {
                commands: vec![CommandSpec::new("file.save", "Save", CallbackId(1))],
                groups: vec![(
                    CommandGroupSpec::File,
                    vec![MenuEntrySpec::Command("file.save".into())],
                )],
                standard: StandardCommandsSpec::ALL,
            },
            Op::SetToolbar {
                window,
                items: vec![ToolbarItemSpec::new(ToolbarItemRoleSpec::Command(
                    "file.save".into(),
                ))],
            },
        ])
        .unwrap();
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        ui.flush();
        ui.choose_menu_item(&["File", "Save"]).unwrap();
        match ending {
            0 => {
                ui.core().apply_ops(&[Op::CloseWindow { window }]).unwrap();
                ui.flush();
            }
            1 => {
                ui.request_quit();
                ui.flush();
            }
            // Dropped without quitting.
            _ => {}
        }
    };
    let before = live_counts();
    for i in 0..12 {
        life(i % 3);
        assert_eq!(
            live_counts(),
            before,
            "life {i}: (signals, effects, scopes)"
        );
    }
}

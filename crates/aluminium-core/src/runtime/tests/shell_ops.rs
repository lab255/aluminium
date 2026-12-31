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

/// The platform's signals belong to their own core, also where another one
/// runs what makes them, and go with it, whether it started or not.
#[test]
fn a_cores_platform_signals_are_its_own_and_go_with_it() {
    use crate::protocol::Environment;
    use crate::reactive::signal;
    use crate::view::Text;
    use crate::{use_environment, Window};
    use std::cell::RefCell;
    use std::rc::Rc;
    let before = live_counts();
    for prepared in [false, true] {
        let second: Rc<RefCell<Option<UiCore>>> = Rc::default();
        let app = App::new().window(Window::new("first", || Text::new("first").into()));
        let made = second.clone();
        let first = HeadlessUi::new(app.on_start(move |_| {
            let window = Window::new("second", || {
                // Scoped to the window: proves that the core is whole.
                let own = signal(1);
                let environment = use_environment();
                Text::dynamic(move || format!("{} {}", own.get(), environment().reduce_motion))
                    .into()
            });
            let core = UiCore::new(App::new().window(window));
            core.set_capabilities(headless_capabilities());
            *made.borrow_mut() = Some(core);
        }));
        drop(first);
        let core = second.borrow_mut().take().expect("made at the start");
        if prepared {
            // Never started.
            drop(core);
        } else {
            let mut ui = HeadlessUi::from_core(core, headless_capabilities());
            let batch = ui.core().init();
            ui.apply_mutations(batch);
            ui.flush();
            assert!(ui.has_text("1 false"));
            ui.set_environment(Environment {
                reduce_motion: true,
                ..Default::default()
            });
            ui.flush();
            assert!(ui.has_text("1 true"), "it hears of the change");
        }
        drop(second);
        assert_eq!(live_counts(), before, "(signals, effects, scopes)");
    }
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

/// A window whose root is a composite: what the composite builds, and
/// builds again, leaves the window's overlay layer alone, and over it.
#[test]
fn a_window_that_is_a_composite_shows_dialogs_and_toasts() {
    use crate::tree::composite::{CompositeKind, Value};
    let window = crate::protocol::WindowId(1);
    let text = |id: u64, text: &str| {
        let kind = NodeKind::Label;
        let prop = crate::protocol::Prop::Text(text.into());
        let id = NodeId(id);
        [Op::CreateNode { id, kind }, Op::SetProp { id, prop }]
    };
    let set = |name: &str, value| Op::SetCompositeProp {
        id: NodeId(1),
        name: name.into(),
        value,
    };
    let page = CompositeKind::named("Page");
    let mut ops = vec![Op::CreateNode {
        id: NodeId(1),
        kind: NodeKind::Composite(page),
    }];
    ops.extend(text(2, "content"));
    ops.push(Op::InsertChild {
        parent: NodeId(1),
        child: NodeId(2),
        before: None,
    });
    ops.push(Op::OpenWindow {
        window,
        options: WindowOptions::new("Page"),
        root: NodeId(1),
    });
    let core = UiCore::new(App::new());
    core.apply_ops(&ops).unwrap();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui.flush();
    let bare = ui.absolute_frame(ui.find_by_text("content").unwrap());

    let mut ops = text(10, "asked").to_vec();
    let go_on = crate::protocol::AlertButton::new("Go on");
    let mut dialog = DialogSpec::new("Really?", vec![go_on]);
    dialog.toolbar = crate::protocol::ModalToolbar::Active;
    ops.push(Op::ShowDialog {
        id: 1,
        window,
        dialog,
        content: NodeId(10),
    });
    ops.push(Op::ShowToast {
        window,
        toast: ToastSpec::new("t", "Saved"),
    });
    ui.core().apply_ops(&ops).unwrap();
    ui.flush();
    let shown = ["content", "asked", "Go on", "Saved"];
    let all = |ui: &HeadlessUi| shown.iter().all(|t| ui.has_text(t));
    assert!(all(&ui));
    assert_eq!(
        ui.over_toolbar(window),
        Some(crate::protocol::ModalToolbar::Active)
    );
    assert_eq!(
        ui.absolute_frame(ui.find_by_text("content").unwrap()),
        bare,
        "the content is laid out as without them"
    );
    // Built again, from another tree too, and added to: both stay.
    for op in [
        set("scroll", Value::Text("Never".into())),
        set("gap", Value::Number(30.0)),
        set("scroll", Value::Text("Automatic".into())),
    ] {
        ui.core().apply_ops(&[op]).unwrap();
        ui.flush();
        assert!(all(&ui));
    }
    ui.click("Go on");
    let events = ui.core().take_app_events();
    let answer = AppEvent::Dialog {
        id: 1,
        action: Some(0),
    };
    assert!(events.contains(&answer), "{events:?}");
    ui.flush();
    assert!(!ui.has_text("asked") && ui.has_text("content"));
}

/// The app menu, About and Quit carry the app's name: `App::name`, or the
/// first window's title, as in a Rust app, whichever op comes first.
#[test]
fn the_first_window_names_a_clients_app() {
    let commands = || Op::SetCommands {
        commands: vec![CommandSpec::new("file.save", "Save", CallbackId(1))],
        groups: vec![(
            CommandGroupSpec::File,
            vec![MenuEntrySpec::Command("file.save".into())],
        )],
        standard: StandardCommandsSpec::ALL,
    };
    let open = |n: u32, title: &str| {
        [
            Op::CreateNode {
                id: NodeId(n.into()),
                kind: NodeKind::Column,
            },
            Op::OpenWindow {
                window: crate::protocol::WindowId(n),
                options: WindowOptions::new(title),
                root: NodeId(n.into()),
            },
        ]
    };
    let named = |ui: &HeadlessUi, name: &str| {
        let quit = ui.menu_item(&[name, &format!("Quit {name}")]);
        quit.is_some() && ui.menu_item(&[name, &format!("About {name}")]).is_some()
    };
    let start = |app: App, ops: &[Op]| {
        let core = UiCore::new(app);
        core.apply_ops(ops).unwrap();
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        ui
    };
    let windows = [open(1, "First"), open(2, "Second")].concat();

    let before = start(App::new(), &[vec![commands()], windows.clone()].concat());
    assert!(named(&before, "First"));
    let mut after = start(App::new(), &windows);
    after.core().apply_ops(&[commands()]).unwrap();
    after.flush();
    assert!(named(&after, "First"));
    // The menu bar is up before the first window opens.
    let mut late = start(App::new(), &[commands()]);
    late.core().apply_ops(&windows).unwrap();
    late.flush();
    assert!(named(&late, "First"));
    let own = start(
        App::new().name("Own"),
        &[vec![commands()], windows].concat(),
    );
    assert!(named(&own, "Own"));
}

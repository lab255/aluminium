//! The Notes menus sent by an ops client as `SetCommands` (`WAVE6.md`
//! §2.5, W6-A2 acceptance) give the same menu bar as the Rust app's
//! `Commands`: the same menus, items, order, shortcuts, roles and states.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod notes;

use aluminium::components::shell::CommandGroup;
use aluminium::headless::{headless_capabilities, HeadlessUi};
use aluminium::protocol::{NativeMenu, NativeMenuEntry, NativeMenuItem};
use aluminium::runtime::tree::{
    CallbackId, CommandGroupSpec, CommandSpec, MenuEntrySpec, Op, StandardCommandsSpec,
};
use aluminium::runtime::UiCore;
use aluminium::App;
use notes::Notes;

fn mount(core: UiCore) -> HeadlessUi {
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

/// A menu bar without its item ids, which each core allocates.
fn shape(menus: &[NativeMenu]) -> Vec<String> {
    fn item(i: &NativeMenuItem) -> String {
        format!(
            "{:?} {:?} enabled={} checked={:?} role={:?} action={}",
            i.title, i.shortcut, i.enabled, i.checked, i.role, i.action
        )
    }
    fn walk(menu: &NativeMenu, depth: usize, out: &mut Vec<String>) {
        out.push(format!(
            "{}menu {:?} {:?}",
            "  ".repeat(depth),
            menu.title,
            menu.role
        ));
        for entry in &menu.entries {
            match entry {
                NativeMenuEntry::Item(i) => {
                    out.push(format!("{}{}", "  ".repeat(depth + 1), item(i)))
                }
                NativeMenuEntry::Submenu(m) => walk(m, depth + 1, out),
                NativeMenuEntry::Separator => out.push(format!("{}---", "  ".repeat(depth + 1))),
                _ => out.push(format!("{}{entry:?}", "  ".repeat(depth + 1))),
            }
        }
    }
    let mut out = Vec::new();
    for menu in menus {
        walk(menu, 0, &mut out);
    }
    out
}

fn find<'a>(menus: &'a [NativeMenu], title: &str) -> Option<&'a NativeMenuItem> {
    fn go<'a>(entries: &'a [NativeMenuEntry], title: &str) -> Option<&'a NativeMenuItem> {
        entries.iter().find_map(|e| match e {
            // An app command, not a standard item of the same title (Edit's
            // Delete).
            NativeMenuEntry::Item(i) if i.title == title && i.role.is_none() => Some(i),
            NativeMenuEntry::Submenu(m) => go(&m.entries, title),
            _ => None,
        })
    }
    menus.iter().find_map(|m| go(&m.entries, title))
}

#[test]
fn the_notes_menus_sent_as_set_commands_match_the_rust_commands() {
    let state = Notes::new();
    let rust = mount(UiCore::new(notes::app_in(state.clone(), None)));
    let rust_bar = rust.menu_bar.clone().expect("the Rust menu bar");

    // What a client holding the same commands sends: each command's props,
    // with its current state, and the groups in the same order.
    let commands = notes::commands(&state);
    let specs: Vec<CommandSpec> = commands
        .iter()
        .enumerate()
        .map(|(n, c)| {
            let p = &c.props;
            let mut spec =
                CommandSpec::new(p.id.clone(), p.title.clone(), CallbackId(n as u64 + 1));
            spec.icon = p.icon;
            spec.shortcut = p.shortcut;
            spec.role = p.role.into();
            spec.help = p.help.clone().unwrap_or_default();
            let shown = find(&rust_bar, &p.title).expect("each command is in the bar");
            spec.enabled = shown.enabled;
            spec.checked = shown.checked;
            spec
        })
        .collect();
    let group = |g: CommandGroup, ids: &[&str]| {
        (
            CommandGroupSpec::from(g),
            ids.iter()
                .map(|id| MenuEntrySpec::Command((*id).into()))
                .collect::<Vec<_>>(),
        )
    };
    let ops = UiCore::new(App::new().name("Notes"));
    let mut client = mount(ops);
    client
        .core()
        .apply_ops(&[Op::SetCommands {
            commands: specs,
            groups: vec![
                group(CommandGroup::File, &[notes::NEW_NOTE, notes::NEW_FOLDER]),
                group(CommandGroup::Edit, &[notes::FIND]),
                group(
                    CommandGroup::Custom("Note".into()),
                    &[notes::DELETE, notes::MOVE, notes::SHARE],
                ),
                group(CommandGroup::View, &[notes::TOGGLE_SIDEBAR]),
            ],
            standard: StandardCommandsSpec::ALL,
        }])
        .expect("SetCommands applies");
    client.flush();
    let client_bar = client.menu_bar.clone().expect("the client's menu bar");

    // The Rust app adds its Settings… item from `App::settings`, which an
    // ops client has no op for yet; compare without it.
    let without_settings = |bar: &[NativeMenu]| {
        shape(bar)
            .into_iter()
            .filter(|l| !l.contains("\"Settings…\"") && !l.contains("\"Preferences…\""))
            .collect::<Vec<_>>()
    };
    let lines = without_settings(&rust_bar);
    assert!(
        lines.iter().any(|l| l.contains("\"Move to Folder…\"")) && lines.len() > 20,
        "{lines:#?}"
    );
    assert_eq!(without_settings(&client_bar), without_settings(&rust_bar));
}

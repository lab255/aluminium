//! Commands: every declared command is reachable on every idiom and
//! capability set; menus, toolbar items and buttons share its state; a
//! disabled command does nothing; a confirmation asks first.

use super::{mount, Caps, CAPS, PLATFORMS};
use crate::components::shell::{
    command_reachability, Alert, AlertAction, Command, CommandButton, CommandGroup, CommandMenu,
    CommandRole, Commands, Settings, SettingsPane, Toolbar, ToolbarItem,
};
use crate::inspect::{AlertResponse, BackendTestDriver};
use crate::protocol::{
    Icon, Key, MenuRole, Modifiers, NativeMenuEntry, Shortcut, ToolbarPlacement, WindowId,
};
use crate::reactive::{signal, Signal};
use crate::theme::Platform;
use crate::view::{Button, Column, Text};
use crate::{App, Window};

const W: WindowId = WindowId(1);

/// The contacts app of `DESIGN_SYSTEM.md` §7.1, reduced: commands in File,
/// Edit, View, a menu of its own and App, settings, and a toolbar showing
/// two of the commands.
fn contacts(log: Signal<Vec<&'static str>>, selected: Signal<bool>) -> App {
    App::new()
        .name("Contacts")
        .commands(move || {
            Commands::standard()
                .group(
                    CommandGroup::File,
                    [Command::new("contact.new", "New Contact")
                        .icon(Icon::Add)
                        .shortcut(Shortcut::primary('n'))
                        .on_invoke(move || log.update(|l| l.push("new")))],
                )
                .group(
                    CommandGroup::Edit,
                    [Command::new("contact.duplicate", "Duplicate")
                        .enabled(selected)
                        .on_invoke(move || log.update(|l| l.push("duplicate")))],
                )
                .group(
                    CommandGroup::View,
                    [Command::new("view.inspector", "Show Inspector")
                        .icon(Icon::Inspector)
                        .checked(false)],
                )
                .group(
                    CommandGroup::Custom("Contact".into()),
                    [Command::new("contact.delete", "Delete Contact")
                        .icon(Icon::Delete)
                        .role(CommandRole::Destructive)
                        .enabled(selected)
                        .confirm(
                            Alert::new("Delete this contact?")
                                .action(AlertAction::destructive("Delete"))
                                .action(AlertAction::cancel()),
                        )
                        .on_invoke(move || log.update(|l| l.push("delete")))],
                )
                .group(
                    CommandGroup::App,
                    [Command::new("app.about", "About Contacts").role(CommandRole::About)],
                )
        })
        .settings(|| {
            Settings::new().pane(SettingsPane::new("General", Icon::Settings, || {
                Text::new("general")
            }))
        })
        .window(
            Window::new("Contacts", move || {
                Column::new()
                    .child(Text::new("content"))
                    .child(Button::command("contact.duplicate"))
                    .into()
            })
            .size(800.0, 500.0)
            .toolbar(|| {
                Toolbar::new()
                    .item(ToolbarItem::command("contact.new").placement(ToolbarPlacement::Primary))
                    .item(ToolbarItem::command("contact.delete"))
                    .into()
            }),
        )
}

/// What [`contacts`] declares, as `command_reachability` takes it.
fn declared(platform: Platform) -> Vec<(String, String)> {
    let settings = match platform {
        Platform::MacOS => "Settings…",
        Platform::Windows => "Settings",
        _ => "Preferences",
    };
    [
        ("contact.new", "New Contact"),
        ("contact.duplicate", "Duplicate"),
        ("view.inspector", "Show Inspector"),
        ("contact.delete", "Delete Contact"),
        ("app.about", "About Contacts"),
        ("app.settings", settings),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

#[test]
fn every_declared_command_is_reachable_on_every_idiom_and_capability_set() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let mut ui = mount(contacts(signal(vec![]), signal(true)), platform, caps);
            let missing = command_reachability(&mut ui, W, &declared(platform));
            assert!(
                missing.is_empty(),
                "{name} {caps:?}: unreachable {missing:?}"
            );
        }
    }
}

#[test]
fn without_a_menu_bar_the_primary_menu_reaches_every_command() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let core = crate::runtime::UiCore::new(
                contacts(signal(vec![]), signal(true)).theme(super::theme(platform)),
            );
            core.set_metrics(super::On(platform));
            let mut c = caps.capabilities();
            c.menu_bar = false;
            let mut ui = crate::headless::HeadlessUi::from_core(core, c);
            let batch = ui.core().init();
            ui.apply_mutations(batch);
            assert!(ui.menu_bar.is_none(), "{name}");
            let missing = command_reachability(&mut ui, W, &declared(platform));
            assert!(
                missing.is_empty(),
                "{name} {caps:?}: unreachable {missing:?}"
            );
        }
    }
}

#[test]
fn reachability_reports_a_command_no_surface_shows() {
    let mut ui = mount(
        contacts(signal(vec![]), signal(true)),
        Platform::MacOS,
        Caps::Full,
    );
    let mut declared = declared(Platform::MacOS);
    declared.push(("ghost".into(), "Ghost".into()));
    assert_eq!(
        command_reachability(&mut ui, W, &declared),
        vec!["Ghost".to_string()]
    );
}

/// A plain button titled like a command is not the command: reachability
/// matches surfaces by command id, so `doc.save`, which no surface
/// shows, is reported though a "Save" button is on screen.
#[test]
fn reachability_matches_by_id_not_title() {
    let mut ui = mount(
        App::new()
            .commands(|| {
                Commands::new().group(
                    CommandGroup::Custom("Document".into()),
                    [Command::new("doc.save", "Save")],
                )
            })
            .window(Window::new("Doc", || {
                Column::new().child(Button::new("Save")).into()
            })),
        Platform::Windows,
        Caps::Full,
    );
    ui.menu_bar = None;
    let declared = vec![("doc.save".to_string(), "Save".to_string())];
    assert_eq!(
        command_reachability(&mut ui, W, &declared),
        vec!["Save".to_string()]
    );
}

/// Review round 2: a menu item, a toolbar item and a button count for
/// the command whose id they carry, whatever they are titled. A menu item
/// "Save" of another command does not reach `doc.save`; two toolbar
/// commands both titled "Reset" are both reached; a command button keeps
/// counting when the app binds its own focus handle.
#[test]
fn reachability_matches_every_surface_by_command_id() {
    let handle = crate::runtime::FocusHandle::new();
    let bound = handle.clone();
    let mut ui = mount(
        App::new()
            .commands(|| {
                Commands::new().group(
                    CommandGroup::File,
                    [
                        Command::new("file.save", "Save"),
                        Command::new("form.reset", "Reset"),
                        Command::new("view.reset", "Reset"),
                        Command::new("doc.export", "Export"),
                    ],
                )
            })
            .window(
                Window::new("Doc", move || {
                    Column::new()
                        .child(Button::command("doc.export").focus_handle(&bound))
                        .into()
                })
                .toolbar(|| {
                    Toolbar::new()
                        .item(ToolbarItem::command("form.reset"))
                        .item(ToolbarItem::command("view.reset"))
                        .into()
                }),
            ),
        Platform::Windows,
        Caps::Full,
    );
    let declared = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    // The menu bar has "Save" (file.save), not doc.save.
    assert_eq!(
        command_reachability(&mut ui, W, &declared(&[("doc.save", "Save")])),
        vec!["Save".to_string()]
    );
    ui.menu_bar = None;
    assert!(
        command_reachability(
            &mut ui,
            W,
            &declared(&[("form.reset", "Reset"), ("view.reset", "Reset")])
        )
        .is_empty(),
        "both toolbar commands"
    );
    assert!(handle.widget().is_some(), "the app's handle is bound");
    assert!(
        command_reachability(&mut ui, W, &declared(&[("doc.export", "Export")])).is_empty(),
        "the button, with the app's focus handle"
    );
}

/// Mounting and removing a command button leaves nothing behind for
/// reachability: one interned tag per command id, however many times.
#[test]
fn a_command_button_shown_again_and_again_holds_nothing_more() {
    let shown = signal(true);
    let mut ui = mount(
        App::new()
            .commands(|| {
                Commands::new().group(CommandGroup::File, [Command::new("doc.export", "Export")])
            })
            .window(Window::new("Doc", move || {
                crate::view::Dyn::new(move || {
                    if shown.get() {
                        Button::command("doc.export").into()
                    } else {
                        Text::new("none").into()
                    }
                })
                .into()
            })),
        Platform::MacOS,
        Caps::Full,
    );
    let tags = crate::components::shell::reachability::interned_tags();
    for _ in 0..20 {
        shown.set(false);
        ui.flush();
        shown.set(true);
        ui.flush();
    }
    assert_eq!(
        crate::components::shell::reachability::interned_tags(),
        tags,
        "no tag per mount"
    );
    ui.menu_bar = None;
    let declared = vec![("doc.export".to_string(), "Export".to_string())];
    assert!(command_reachability(&mut ui, W, &declared).is_empty());
    shown.set(false);
    ui.flush();
    assert_eq!(
        command_reachability(&mut ui, W, &declared),
        vec!["Export".to_string()],
        "gone with its button"
    );
}

#[test]
fn the_menu_bar_follows_the_idiom() {
    for (name, platform) in PLATFORMS {
        let ui = mount(contacts(signal(vec![]), signal(true)), platform, Caps::Full);
        let titles: Vec<String> = ui
            .menu_bar
            .as_ref()
            .unwrap()
            .iter()
            .map(|m| m.title.clone())
            .collect();
        let want: &[&str] = match platform {
            Platform::MacOS => &[
                "Contacts", "File", "Edit", "View", "Contact", "Window", "Help",
            ],
            _ => &["File", "Edit", "View", "Contact", "Help"],
        };
        assert_eq!(titles, want, "{name}");
        match platform {
            Platform::MacOS => {
                assert!(ui.menu_item(&["Contacts", "Settings…"]).is_some());
                assert!(ui.menu_item(&["Contacts", "Quit Contacts"]).is_some());
            }
            Platform::Windows => {
                assert!(ui.menu_item(&["File", "Settings"]).is_some());
                assert!(ui.menu_item(&["File", "Exit"]).is_some());
                assert!(ui.menu_item(&["Help", "About Contacts"]).is_some());
            }
            _ => {
                assert!(ui.menu_item(&["File", "Preferences"]).is_some());
                assert!(ui.menu_item(&["File", "Quit"]).is_some());
            }
        }
        let settings = match platform {
            Platform::MacOS => ui.menu_item(&["Contacts", "Settings…"]),
            Platform::Windows => ui.menu_item(&["File", "Settings"]),
            _ => ui.menu_item(&["File", "Preferences"]),
        };
        // The headless backend's keyboard is macOS' whatever idiom it
        // lays out for, and whatever the host.
        assert_eq!(
            settings.unwrap().shortcut,
            Some(Shortcut::primary_for(',', Platform::MacOS)),
            "{name}: the headless keyboard's ⌘, whatever the host"
        );
    }
}

#[test]
fn every_surface_shares_the_commands_state_and_a_disabled_command_does_nothing() {
    let log = signal(vec![]);
    let selected = signal(false);
    let mut ui = mount(contacts(log, selected), Platform::MacOS, Caps::Full);
    // Disabled: the menu item, the toolbar item and the button.
    assert!(!ui.menu_item(&["Edit", "Duplicate"]).unwrap().enabled);
    assert!(!ui.toolbar_item(W, "Delete Contact").unwrap().enabled);
    let button = ui.find_by_text("Duplicate").unwrap();
    assert!(!ui.widgets[&button].enabled);
    assert!(ui.choose_menu_item(&["Edit", "Duplicate"]).is_err());
    selected.set(true);
    ui.flush();
    assert!(ui.menu_item(&["Edit", "Duplicate"]).unwrap().enabled);
    assert!(ui.toolbar_item(W, "Delete Contact").unwrap().enabled);
    assert!(ui.widgets[&button].enabled);
    ui.click("Duplicate");
    ui.choose_menu_item(&["Edit", "Duplicate"]).unwrap();
    assert_eq!(log.get(), vec!["duplicate", "duplicate"]);
    // A shortcut invokes its command.
    ui.press_key(W, Key::Character('n'), Modifiers::PRIMARY);
    assert_eq!(log.get(), vec!["duplicate", "duplicate", "new"]);
    let new = ui.toolbar_item(W, "New Contact").unwrap();
    assert_eq!(new.icon, Some(Icon::Add));
    let id = new.id;
    ui.click_toolbar(W, id).unwrap();
    assert_eq!(log.get().len(), 4);
}

#[test]
fn a_confirmed_command_runs_only_when_the_user_confirms() {
    let log = signal(vec![]);
    let mut ui = mount(contacts(log, signal(true)), Platform::MacOS, Caps::Full);
    ui.respond_to_next_alert(AlertResponse::Key(Key::Escape))
        .unwrap();
    ui.choose_menu_item(&["Contact", "Delete Contact"]).unwrap();
    assert!(log.get().is_empty(), "cancelled");
    ui.choose_menu_item(&["Contact", "Delete Contact"]).unwrap();
    let (id, alert) = ui.only_alert();
    let delete = alert
        .buttons
        .iter()
        .position(|b| b.title == "Delete")
        .unwrap();
    ui.complete_alert(id, Some(delete));
    assert_eq!(log.get(), vec!["delete"]);
}

#[test]
fn a_command_menu_builds_a_context_menu_from_commands() {
    let log = signal(vec![]);
    let selected = signal(false);
    let mut app = contacts(log, selected);
    let first = app.windows.remove(0);
    let builder = first.builder.clone();
    let app = app.window(Window::new("Contacts", move || {
        Column::new()
            .child(
                crate::view::Surface::new()
                    .test_id("target")
                    .context_menu(|| {
                        CommandMenu::new()
                            .command("contact.new")
                            .separator()
                            .command("contact.duplicate")
                            .into()
                    }),
            )
            .child(builder())
            .into()
    }));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    let target = ui.find_by_test_id("target").unwrap();
    ui.request_context_menu(target, 1.0, 1.0);
    assert!(!ui.context_menu_item(&["Duplicate"]).unwrap().enabled);
    ui.choose_context_menu_item(&["New Contact"]).unwrap();
    assert_eq!(log.get(), vec!["new"]);
}

#[test]
fn a_toggle_command_shows_its_checked_state() {
    let on = signal(false);
    let app = App::new()
        .commands(move || {
            Commands::new().group(
                CommandGroup::View,
                [Command::new("v.side", "Sidebar")
                    .checked(on)
                    .on_invoke(move || on.update(|v| *v = !*v))],
            )
        })
        .window(
            Window::new("t", || Text::new("x").into())
                .toolbar(|| Toolbar::new().item(ToolbarItem::command("v.side")).into()),
        );
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    assert_eq!(
        ui.menu_item(&["View", "Sidebar"]).unwrap().checked,
        Some(false)
    );
    assert_eq!(ui.toolbar_item(W, "Sidebar").unwrap().checked, Some(false));
    ui.choose_menu_item(&["View", "Sidebar"]).unwrap();
    assert_eq!(
        ui.menu_item(&["View", "Sidebar"]).unwrap().checked,
        Some(true)
    );
    assert_eq!(ui.toolbar_item(W, "Sidebar").unwrap().checked, Some(true));
}

#[test]
fn a_confirmation_with_suppression_stops_asking_once_confirmed_with_the_box_checked() {
    let ran = signal(0u32);
    let suppressed = signal(false);
    let app = App::new()
        .commands(move || {
            Commands::new().command(
                CommandGroup::Edit,
                Command::new("note.erase", "Erase Note")
                    .role(CommandRole::Destructive)
                    .confirm(
                        Alert::new("Erase the note?")
                            .action(AlertAction::destructive("Erase"))
                            .action(AlertAction::cancel())
                            .suppression("Don't ask again", suppressed),
                    )
                    .on_invoke(move || ran.update(|n| *n += 1)),
            )
        })
        .window(Window::new("Notes", || Column::new().into()));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);

    // Checked, then cancelled: nothing runs and it asks again.
    ui.choose_menu_item(&["Edit", "Erase Note"]).unwrap();
    let (id, alert) = ui.only_alert();
    let alert = alert.clone();
    assert!(alert.suppression.is_some(), "asks, with the checkbox");
    ui.toggle_alert_suppression(id);
    ui.press_alert_key(id, Key::Escape);
    assert_eq!(ran.get(), 0);
    assert!(!suppressed.get(), "a cancelled alert keeps asking");

    // Checked, then confirmed: it runs, and stops asking.
    ui.choose_menu_item(&["Edit", "Erase Note"]).unwrap();
    let (id, alert) = ui.only_alert();
    let alert = alert.clone();
    assert!(!alert.suppression.unwrap().checked, "asks again, unchecked");
    ui.toggle_alert_suppression(id);
    let erase = alert.buttons.iter().position(|b| b.title == "Erase");
    ui.complete_alert(id, erase);
    assert_eq!(ran.get(), 1);
    assert!(suppressed.get());
    ui.choose_menu_item(&["Edit", "Erase Note"]).unwrap();
    assert!(ui.alerts.is_empty(), "no longer asks");
    assert_eq!(ran.get(), 2);
}

/// A menu reports a choice a moment after the user made it. The command
/// was enabled then, so it runs; chosen in any other way, or before it was
/// ever enabled, a disabled command does not.
#[test]
fn a_command_disabled_after_it_was_chosen_from_a_menu_still_runs() {
    let ran = signal(0u32);
    let enabled = signal(true);
    let app = App::new()
        .commands(move || {
            Commands::new().command(
                CommandGroup::Edit,
                Command::new("note.erase", "Erase Note")
                    .enabled(enabled)
                    .on_invoke(move || ran.update(|n| *n += 1)),
            )
        })
        .window(Window::new("Notes", || Column::new().into()));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    let item = ui.menu_item(&["Edit", "Erase Note"]).unwrap().id;
    enabled.set(false);
    ui.flush();
    ui.deliver(crate::protocol::Event::MenuAction { item, window: None });
    assert_eq!(ran.get(), 1, "enabled when the user chose it");
    assert!(ui.choose_menu_item(&["Edit", "Erase Note"]).is_err());
}

#[test]
fn a_command_disabled_while_its_confirmation_is_open_does_not_run() {
    let ran = signal(0u32);
    let enabled = signal(true);
    let app = App::new()
        .commands(move || {
            Commands::new().command(
                CommandGroup::Edit,
                Command::new("note.erase", "Erase Note")
                    .enabled(enabled)
                    .confirm(
                        Alert::new("Erase the note?")
                            .action(AlertAction::destructive("Erase"))
                            .action(AlertAction::cancel()),
                    )
                    .on_invoke(move || ran.update(|n| *n += 1)),
            )
        })
        .window(Window::new("Notes", || Column::new().into()));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    ui.choose_menu_item(&["Edit", "Erase Note"]).unwrap();
    let (id, alert) = ui.only_alert();
    let erase = alert
        .buttons
        .iter()
        .position(|b| b.title == "Erase")
        .unwrap();
    enabled.set(false);
    ui.flush();
    ui.complete_alert(id, Some(erase));
    assert_eq!(ran.get(), 0, "disabled before the user confirmed");
}

#[test]
fn a_composed_toolbar_keeps_command_state_and_placement() {
    use crate::protocol::ButtonStyle;
    let shown = signal(false);
    let make = move || {
        App::new()
            .commands(move || {
                Commands::new()
                    .command(
                        CommandGroup::View,
                        Command::new("view.inspector", "Inspector")
                            .checked(shown)
                            .on_invoke(move || shown.update(|v| *v = !*v)),
                    )
                    .command(
                        CommandGroup::File,
                        Command::new("file.back", "Back").on_invoke(|| {}),
                    )
                    .command(
                        CommandGroup::View,
                        Command::new("view.mode", "Mode").on_invoke(|| {}),
                    )
            })
            .window(
                Window::new("Doc", || Column::new().into())
                    .toolbar(|| {
                        Toolbar::new()
                            .item(ToolbarItem::command("view.inspector"))
                            .item(ToolbarItem::search("Search"))
                            .item(
                                ToolbarItem::command("view.mode")
                                    .placement(ToolbarPlacement::Principal),
                            )
                            .item(
                                ToolbarItem::command("file.back")
                                    .placement(ToolbarPlacement::Navigation),
                            )
                            .into()
                    })
                    .size(900.0, 400.0),
            )
    };
    let mut ui = mount(make(), Platform::MacOS, Caps::NoToolbars);
    let button = |ui: &crate::headless::HeadlessUi, title: &str| composed_item(ui, title);
    let inspector = button(&ui, "Inspector");
    assert_ne!(ui.widgets[&inspector].button_style, ButtonStyle::Prominent);
    assert!(!ui.widgets[&inspector].chrome.a11y_selected);
    shown.set(true);
    ui.flush();
    let inspector = button(&ui, "Inspector");
    assert_eq!(
        ui.widgets[&inspector].button_style,
        ButtonStyle::Prominent,
        "checked"
    );
    assert!(ui.widgets[&inspector].chrome.a11y_selected);

    let x = |ui: &crate::headless::HeadlessUi, title: &str| ui.absolute_frame(button(ui, title)).x;
    let search = ui.only(crate::protocol::WidgetKind::TextInput);
    let search_x = ui.absolute_frame(search).x;
    assert!(x(&ui, "Back") < x(&ui, "Mode"), "navigation leads");
    assert!(
        x(&ui, "Mode") < x(&ui, "Inspector"),
        "principal in the centre"
    );
    assert!(x(&ui, "Inspector") < search_x, "search last");
    // In the middle of the 900-point window: frames are whole points.
    let mode = ui.absolute_frame(button(&ui, "Mode"));
    let centre = mode.x + mode.width / 2.0;
    assert!((centre - 450.0).abs() <= 1.0, "centred: {centre}");

    // On Windows the main commands start the command bar, after the
    // navigation, and the principal item is still centred.
    let ui = mount(make(), Platform::Windows, Caps::NoToolbars);
    let (back, inspector, mode) = (
        ui.absolute_frame(button(&ui, "Back")),
        ui.absolute_frame(button(&ui, "Inspector")),
        ui.absolute_frame(button(&ui, "Mode")),
    );
    assert!(back.x < inspector.x, "navigation first");
    assert!(inspector.x < 450.0, "primary at the start: {}", inspector.x);
    assert!(inspector.x < mode.x, "before the centre");
    let centre = mode.x + mode.width / 2.0;
    assert!((centre - 450.0).abs() <= 1.0, "centred: {centre}");
}

/// The visible composed toolbar item titled `title`: a native button, or
/// a subtle item (a surface named by its title).
fn composed_item(ui: &crate::headless::HeadlessUi, title: &str) -> crate::protocol::WidgetId {
    let tag = crate::view::chrome::FALLBACK_TOOLBAR_ITEM;
    ui.widgets
        .iter()
        .find(|(id, w)| {
            !ui.is_hidden(**id)
                && ((w.text == title && w.kind == crate::protocol::WidgetKind::Button)
                    || (ui.core().polish_tag(**id) == Some(tag)
                        && w.a11y_label.as_deref() == Some(title)))
        })
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("no {title}"))
}

/// WS-10B2 batch 4: on the Windows idiom the composed toolbar (a backend
/// with no native toolbar, Win32 today) draws its title buttons subtle,
/// like a Fluent command bar: no border or fill at rest, the theme's
/// subtle fill under the pointer and a stronger one while pressed, the
/// label dimmed while disabled. macOS and GNOME keep bordered push
/// buttons there.
#[test]
fn the_windows_composed_toolbar_draws_subtle_buttons() {
    use crate::protocol::{ButtonStyle, PointerButton, WidgetKind};
    let make = || {
        App::new()
            .commands(|| {
                Commands::new()
                    .command(
                        CommandGroup::File,
                        Command::new("file.new", "New").on_invoke(|| {}),
                    )
                    .command(
                        CommandGroup::Edit,
                        Command::new("edit.delete", "Delete")
                            .enabled(false)
                            .on_invoke(|| {}),
                    )
            })
            .window(
                Window::new("Doc", || Column::new().into())
                    .toolbar(|| {
                        Toolbar::new()
                            .item(ToolbarItem::command("file.new"))
                            .item(ToolbarItem::command("edit.delete"))
                            .into()
                    })
                    .size(600.0, 400.0),
            )
    };
    let clear = |c: Option<crate::protocol::Rgba>| c.is_none_or(|c| c.a == 0);
    for (what, platform) in PLATFORMS {
        let mut ui = mount(make(), platform, Caps::NoToolbars);
        let new = composed_item(&ui, "New");
        if platform != Platform::Windows {
            let w = &ui.widgets[&new];
            assert_eq!(w.kind, WidgetKind::Button, "{what}: a push button");
            assert_eq!(w.button_style, ButtonStyle::Bordered, "{what}");
            continue;
        }
        let w = &ui.widgets[&new];
        assert_ne!(w.kind, WidgetKind::Button, "{what}: not a push button");
        assert!(clear(w.background), "{what}: no fill at rest");
        assert!(
            w.border_width == 0.0 || clear(w.border_color),
            "{what}: no border at rest"
        );
        assert!(ui.has_text("New"), "{what}: its title is drawn");
        ui.hover(new, true);
        ui.flush();
        let hover = ui.widgets[&new].background;
        assert!(!clear(hover), "{what}: a fill under the pointer");
        let f = ui.absolute_frame(new);
        let window = ui.window_of(new);
        let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
        ui.pointer_down(window, x, y, PointerButton::Primary);
        ui.flush();
        let pressed = ui.widgets[&new].background;
        assert!(!clear(pressed) && pressed != hover, "{what}: pressed");
        ui.pointer_up(window, x, y, PointerButton::Primary);
        ui.flush();
        assert_eq!(ui.widgets[&new].background, hover, "{what}: released");
        ui.hover(new, false);
        ui.flush();
        assert!(clear(ui.widgets[&new].background), "{what}: at rest again");
        // A disabled item: not enabled, its title dimmed.
        let delete = composed_item(&ui, "Delete");
        assert!(!ui.widgets[&delete].enabled, "{what}: disabled");
        let colour = |ui: &crate::headless::HeadlessUi, text: &str| {
            ui.widgets[&ui.find_by_text(text).expect(text)].text_color
        };
        assert_ne!(colour(&ui, "Delete"), colour(&ui, "New"), "{what}: dimmed");
    }
}

/// `app` mounted on a backend with `caps` but no menu bar.
fn mount_menu_less(app: App, platform: Platform, caps: Caps) -> crate::headless::HeadlessUi {
    let core = crate::runtime::UiCore::new(app.theme(super::theme(platform)));
    core.set_metrics(super::On(platform));
    let mut c = caps.capabilities();
    c.menu_bar = false;
    let mut ui = crate::headless::HeadlessUi::from_core(core, c);
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    assert!(ui.menu_bar.is_none());
    ui
}

/// [`contacts`] without its toolbar: nothing but the menu bar would show
/// most of its commands.
fn contacts_without_a_toolbar(log: Signal<Vec<&'static str>>) -> App {
    let mut app = contacts(log, signal(true));
    app.windows[0].toolbar = None;
    app
}

/// Review of #46, round 2: with no menu bar and no shell toolbar, the
/// window still gets the primary menu, which holds every command.
#[test]
fn without_a_menu_bar_or_a_toolbar_the_primary_menu_still_reaches_every_command() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let mut ui =
                mount_menu_less(contacts_without_a_toolbar(signal(vec![])), platform, caps);
            let missing = command_reachability(&mut ui, W, &declared(platform));
            assert!(
                missing.is_empty(),
                "{name} {caps:?}: unreachable {missing:?}"
            );
        }
    }
}

/// With a menu bar, a window without a toolbar gets none.
#[test]
fn with_a_menu_bar_a_window_without_a_toolbar_gets_none() {
    for (name, platform) in PLATFORMS {
        let ui = mount(
            contacts_without_a_toolbar(signal(vec![])),
            platform,
            Caps::Full,
        );
        assert!(
            ui.windows[&W].toolbar.is_none(),
            "{name}: no toolbar of the shell's"
        );
    }
}

/// Review of #46, round 2: with no menu bar, the commands' shortcuts
/// still work, Ctrl+, (⌘,) opening Settings among them, with or without
/// a toolbar; the keys that carry them are not in the accessibility tree.
#[test]
fn without_a_menu_bar_command_shortcuts_still_work() {
    for (name, platform) in PLATFORMS {
        for toolbar in [true, false] {
            let log = signal(vec![]);
            let app = if toolbar {
                contacts(log, signal(true))
            } else {
                contacts_without_a_toolbar(log)
            };
            let mut ui = mount_menu_less(app, platform, Caps::Full);
            ui.press_key(W, Key::Character('n'), Modifiers::PRIMARY);
            assert_eq!(log.get(), vec!["new"], "{name} toolbar {toolbar}");
            ui.press_key(W, Key::Character(','), Modifiers::PRIMARY);
            ui.flush();
            assert!(
                ui.widgets
                    .iter()
                    .any(|(id, w)| w.text == "general" && !ui.is_hidden(*id)),
                "{name} toolbar {toolbar}: Settings opened"
            );
            let keys: Vec<_> = ui
                .widgets
                .values()
                .filter(|w| w.key_equivalent.is_some())
                .collect();
            assert!(!keys.is_empty(), "{name}");
            for k in keys {
                assert!(k.a11y_hidden, "{name}: {:?} is not read", k.text);
                assert_eq!(
                    (k.frame.width, k.frame.height),
                    (0.0, 0.0),
                    "{name}: {:?} takes no space",
                    k.text
                );
            }
        }
    }
}

/// `confirm_with` builds the alert as the command is invoked, so it names
/// what it acts on; `None` runs the command without asking.
#[test]
fn a_confirmation_built_per_invocation_names_what_it_acts_on() {
    let ran = signal(Vec::<String>::new());
    let note = signal(Some("Groceries".to_string()));
    let app = App::new()
        .commands(move || {
            Commands::new().command(
                CommandGroup::Edit,
                Command::new("note.delete", "Delete Note")
                    .role(CommandRole::Destructive)
                    .confirm_with(move || {
                        // Untracked inside, but read here as plain state.
                        let title = note.get()?;
                        Some(
                            Alert::new(format!("Delete “{title}”?"))
                                .action(AlertAction::destructive("Delete"))
                                .action(AlertAction::cancel()),
                        )
                    })
                    .on_invoke(move || {
                        let title = note.get_untracked().unwrap_or_default();
                        ran.update(|r| r.push(title));
                    }),
            )
        })
        .window(Window::new("Notes", || Column::new().into()));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    ui.choose_menu_item(&["Edit", "Delete Note"]).unwrap();
    let (id, alert) = ui.only_alert();
    assert_eq!(alert.title, "Delete “Groceries”?");
    let delete = alert
        .buttons
        .iter()
        .position(|b| b.title == "Delete")
        .unwrap();
    ui.complete_alert(id, Some(delete));
    assert_eq!(ran.get(), vec!["Groceries".to_string()]);

    // Built again, for the note selected now.
    note.set(Some("Ideas".into()));
    ui.choose_menu_item(&["Edit", "Delete Note"]).unwrap();
    let (id, alert) = ui.only_alert();
    assert_eq!(alert.title, "Delete “Ideas”?");
    ui.complete_alert(id, None);
    assert_eq!(ran.get().len(), 1, "cancelled");

    // No alert: it runs without asking.
    note.set(None);
    ui.choose_menu_item(&["Edit", "Delete Note"]).unwrap();
    assert!(ui.alerts.is_empty(), "nothing asked");
    assert_eq!(ran.get().len(), 2);
}

/// A toolbar choice: a toggle per option, the selected one pressed,
/// picking one writes its index; in the centre unless placed.
#[test]
fn a_toolbar_choice_shows_and_writes_its_selection() {
    for caps in [Caps::Full, Caps::NoToolbars] {
        let mode = signal(0usize);
        let app = App::new().window(Window::new("Gallery", || Text::new("x").into()).toolbar(
            move || {
                Toolbar::new()
                    .item(
                        ToolbarItem::choice("view.mode", ["Grid", "List"], mode)
                            .icons([Icon::Grid, Icon::List]),
                    )
                    .into()
            },
        ));
        let mut ui = mount(app, Platform::MacOS, caps);
        if caps == Caps::Full {
            let grid = ui.toolbar_item(W, "Grid").unwrap().clone();
            let list = ui.toolbar_item(W, "List").unwrap().clone();
            assert_eq!((grid.checked, list.checked), (Some(true), Some(false)));
            assert_eq!(grid.placement, ToolbarPlacement::Principal);
            assert_eq!(list.icon, Some(Icon::List));
            ui.click_toolbar(W, list.id).unwrap();
            ui.flush();
            assert_eq!(mode.get(), 1);
            assert_eq!(ui.toolbar_item(W, "List").unwrap().checked, Some(true));
            assert_eq!(ui.toolbar_item(W, "Grid").unwrap().checked, Some(false));
        } else {
            // Composed: each option is its icon alone, named by its title,
            // the selected one marked selected.
            let segment = |ui: &crate::headless::HeadlessUi, title: &str| {
                ui.widgets
                    .iter()
                    .find(|(id, w)| w.a11y_label.as_deref() == Some(title) && !ui.is_hidden(**id))
                    .map(|(id, _)| *id)
                    .unwrap_or_else(|| panic!("no composed {title}"))
            };
            assert!(!ui.has_text("List"), "icons, not titles");
            let list = segment(&ui, "List");
            assert!(
                ui.widgets.values().any(|w| w.parent
                    == crate::protocol::NativeParent::SurfaceContent(list)
                    && w.kind == crate::protocol::WidgetKind::Shape),
                "the icon is inside"
            );
            assert!(ui.widgets[&segment(&ui, "Grid")].chrome.a11y_selected);
            ui.click_id(list);
            ui.flush();
            assert_eq!(mode.get(), 1, "the composed toolbar's toggle");
            assert!(ui.widgets[&segment(&ui, "List")].chrome.a11y_selected);
            assert!(!ui.widgets[&segment(&ui, "Grid")].chrome.a11y_selected);
        }
    }
}

/// A shell toolbar's search field is bound both ways and focused from a
/// Find command, natively and composed.
#[test]
fn a_toolbar_search_is_bound_both_ways_and_focused_by_find() {
    for caps in [Caps::Full, Caps::NoToolbars] {
        let query = signal(String::new());
        let find = crate::runtime::FocusHandle::new();
        let (focus, bound) = (find.clone(), find.clone());
        let app = App::new()
            .commands(move || {
                let find = focus.clone();
                Commands::new().command(
                    CommandGroup::Edit,
                    Command::new("edit.find", "Find")
                        .shortcut(Shortcut::primary('f'))
                        .on_invoke(move || find.focus()),
                )
            })
            .window(
                Window::new("Notes", || Text::new("x").into()).toolbar(move || {
                    Toolbar::new()
                        .item(
                            ToolbarItem::search("Search notes")
                                .bind(query)
                                .focus_handle(&bound),
                        )
                        .into()
                }),
            );
        let mut ui = mount(app, Platform::MacOS, caps);
        query.set("milk".into());
        ui.flush();
        ui.choose_menu_item(&["Edit", "Find"]).unwrap();
        ui.flush();
        if caps == Caps::Full {
            assert_eq!(ui.toolbar_search_text(W, "Search notes"), Some("milk"));
            assert!(
                ui.windows[&W].focused_toolbar_item.is_some(),
                "focused by Find"
            );
        } else {
            let field = ui
                .widgets
                .iter()
                .find(|(_, w)| w.placeholder == "Search notes")
                .map(|(id, _)| *id)
                .unwrap();
            assert_eq!(ui.widgets[&field].text, "milk");
            assert_eq!(ui.focused(), Some(field), "focused by Find");
        }
    }
}

/// Coordinator (WS-11C1's goldens): the shortcuts the core sends follow
/// the backend's platform, not the host's. The same app, with the standard
/// menu bar, its own `Shortcut::primary` command and a shortcut button,
/// sends identical mutations to a headless backend reporting macOS whether
/// the host is macOS, Linux or Windows, and the host's primary modifier
/// presses it everywhere.
#[test]
fn the_shortcuts_sent_follow_the_backend_platform_not_the_host() {
    use crate::runtime::with_host_platform;
    // What `Shortcut::primary` gives on `host`.
    let app = |host: Platform, log: Signal<Vec<&'static str>>| {
        App::new()
            .name("Notes")
            .commands(move || {
                Commands::standard().command(
                    CommandGroup::File,
                    Command::new("note.new", "New Note")
                        .shortcut(Shortcut::primary_for('n', host))
                        .on_invoke(move || log.update(|l| l.push("new"))),
                )
            })
            .window(Window::new("Notes", move || {
                Button::new("Save")
                    .shortcut(Shortcut::primary_for('s', host))
                    .on_click(move || log.update(|l| l.push("save")))
                    .into()
            }))
    };
    let run = |host: Platform| {
        with_host_platform(host, || {
            let log = signal(Vec::new());
            let core =
                crate::runtime::UiCore::new(app(host, log).theme(super::theme(Platform::MacOS)));
            core.set_metrics(super::On(Platform::MacOS));
            let mut ui = crate::headless::HeadlessUi::from_core(core, Caps::Full.capabilities());
            let batch = ui.core().init();
            let sent = format!("{batch:?}");
            ui.apply_mutations(batch);
            let primary = Modifiers::primary_for(host);
            ui.press_key(W, Key::Character('n'), primary);
            ui.press_key(W, Key::Character('s'), primary);
            (sent, log.get())
        })
    };
    let (mac, mac_log) = run(Platform::MacOS);
    let meta = format!("modifiers: {:?}", Modifiers::META);
    assert!(mac.contains(&meta), "⌘ shortcuts for a macOS backend");
    for host in [Platform::Linux, Platform::Windows] {
        let (sent, log) = run(host);
        assert_eq!(sent, mac, "{host:?} host: the same mutations");
        assert_eq!(
            log,
            vec!["new", "save"],
            "{host:?} host: its primary presses them"
        );
    }
    assert_eq!(mac_log, vec!["new", "save"]);
}

/// Review of #57 batch 2 (blocker): the keyboard is the backend's own,
/// whatever metrics it lays out with. A backend laying out with macOS'
/// metrics (as GTK's test driver does) sends a native backend's (the
/// host's, by default) or the keyboard it set: Ctrl+S, the platform's
/// Redo, never ⌘. A button built before the core (prebuilt) is resolved
/// as it mounts, so it follows the backend too.
#[test]
fn substituted_layout_metrics_keep_the_backends_keyboard() {
    use crate::runtime::with_host_platform;
    let sent = |host: Platform, keyboard: Option<Platform>, themed: bool| {
        with_host_platform(host, || {
            // Built on the host before any core exists.
            let save = std::cell::RefCell::new(Some(
                Button::new("Save").shortcut(Shortcut::primary_for('s', host)),
            ));
            let app = App::new()
                .name("Notes")
                .commands(Commands::standard)
                .window(Window::new("Notes", move || {
                    save.borrow_mut()
                        .take()
                        .map_or_else(|| Text::new("again").into(), Into::into)
                }))
                .theme(if themed {
                    // Names the themed tier: the button is a surface.
                    crate::theme::Theme::aluminium()
                } else {
                    super::theme(Platform::MacOS)
                });
            let core = crate::runtime::UiCore::new(app);
            core.set_metrics(super::On(Platform::MacOS));
            if let Some(keyboard) = keyboard {
                core.set_keyboard_platform(keyboard);
            }
            core.set_capabilities(Caps::Full.capabilities());
            format!("{:?}", core.init())
        })
    };
    // (host, the keyboard set, the keyboard expected)
    for (host, set, keyboard) in [
        (Platform::Linux, None, Platform::Linux),
        (Platform::Windows, None, Platform::Windows),
        (Platform::MacOS, Some(Platform::Windows), Platform::Windows),
        (Platform::MacOS, Some(Platform::Linux), Platform::Linux),
    ] {
        for themed in [false, true] {
            let batch = sent(host, set, themed);
            let case = format!("{host:?} host, keyboard {set:?}, themed {themed}");
            if themed {
                assert!(batch.contains("kind: Surface"), "{case}: a themed button");
            }
            let save = format!("KeyEquivalent({:?})", Shortcut::primary_for('s', keyboard));
            assert!(batch.contains(&save), "{case}: the button's {save}");
            let redo = format!("{:?}", MenuRole::Redo.shortcut_for(keyboard).unwrap());
            assert!(batch.contains(&redo), "{case}: Redo is {redo}");
            let meta = format!("modifiers: {:?}", Modifiers::META);
            assert!(!batch.contains(&meta), "{case}: no ⌘ shortcut");
        }
    }
}

/// A notes app with a "Move to Folder" submenu in File, as
/// `Commands::submenu` declares it.
fn notes(log: Signal<Vec<&'static str>>) -> App {
    App::new()
        .name("Notes")
        .commands(move || {
            Commands::standard()
                .group(
                    CommandGroup::File,
                    [Command::new("note.new", "New Note")
                        .on_invoke(move || log.update(|l| l.push("new")))],
                )
                .submenu(
                    CommandGroup::File,
                    "Move to Folder",
                    [
                        Command::new("note.move.inbox", "Inbox")
                            .on_invoke(move || log.update(|l| l.push("inbox"))),
                        Command::new("note.move.archive", "Archive")
                            .shortcut(Shortcut::primary('j'))
                            .on_invoke(move || log.update(|l| l.push("archive"))),
                    ],
                )
        })
        .window(Window::new("Notes", || {
            crate::view::Surface::new()
                .test_id("note")
                .context_menu(|| {
                    CommandMenu::new()
                        .command("note.new")
                        .submenu(
                            "Move to Folder",
                            CommandMenu::new()
                                .command("note.move.inbox")
                                .command("note.move.archive"),
                        )
                        .into()
                })
                .into()
        }))
}

fn notes_declared() -> Vec<(String, String)> {
    [
        ("note.new", "New Note"),
        ("note.move.inbox", "Inbox"),
        ("note.move.archive", "Archive"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

#[test]
fn a_commands_submenu_is_in_its_groups_menu_and_its_commands_work() {
    for (name, platform) in PLATFORMS {
        let log = signal(vec![]);
        let mut ui = mount(notes(log), platform, Caps::Full);
        let file = ui
            .menu_bar
            .as_ref()
            .unwrap()
            .iter()
            .find(|m| m.title == "File")
            .unwrap();
        let entries: Vec<String> = file
            .entries
            .iter()
            .map(|e| match e {
                NativeMenuEntry::Item(i) => i.title.clone(),
                NativeMenuEntry::Submenu(m) => format!("{} ▸", m.title),
                NativeMenuEntry::Separator => "—".into(),
            })
            .collect();
        assert_eq!(
            entries[..2],
            ["New Note".to_string(), "Move to Folder ▸".to_string()],
            "{name}: the submenu, after the group's commands, holds its own"
        );
        assert_eq!(
            ui.menu_item(&["File", "Move to Folder", "Archive"])
                .unwrap()
                .shortcut,
            Some(Shortcut::primary_for('j', Platform::MacOS)),
            "{name}: the headless keyboard's"
        );
        ui.choose_menu_item(&["File", "Move to Folder", "Inbox"])
            .unwrap();
        ui.press_key(W, Key::Character('j'), Modifiers::PRIMARY);
        assert_eq!(log.get(), vec!["inbox", "archive"], "{name}");
    }
}

#[test]
fn a_submenus_commands_are_reachable_and_their_shortcuts_work_without_a_menu_bar() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let mut ui = mount(notes(signal(vec![])), platform, caps);
            let missing = command_reachability(&mut ui, W, &notes_declared());
            assert!(
                missing.is_empty(),
                "{name} {caps:?}: unreachable {missing:?}"
            );
            let log = signal(vec![]);
            let mut ui = mount_menu_less(notes(log), platform, caps);
            let missing = command_reachability(&mut ui, W, &notes_declared());
            assert!(
                missing.is_empty(),
                "{name} {caps:?} menu-less: unreachable {missing:?}"
            );
            ui.press_key(W, Key::Character('j'), Modifiers::PRIMARY);
            assert_eq!(log.get(), vec!["archive"], "{name} {caps:?}");
        }
    }
}

#[test]
fn a_command_menu_submenu_holds_its_commands() {
    let log = signal(vec![]);
    let mut ui = mount(notes(log), Platform::MacOS, Caps::Full);
    let note = ui.find_by_test_id("note").unwrap();
    ui.request_context_menu(note, 1.0, 1.0);
    assert!(
        ui.context_menu_item(&["Archive"]).is_none(),
        "only in the submenu"
    );
    assert!(ui
        .context_menu_item(&["Move to Folder", "Archive"])
        .is_some());
    ui.choose_context_menu_item(&["Move to Folder", "Inbox"])
        .unwrap();
    assert_eq!(log.get(), vec!["inbox"]);
}

/// Review of #57 batch 2: a submenu in the App group stays a submenu in
/// the menu bar, wherever the idiom puts the App group (the app menu on
/// macOS, File elsewhere); only a primary menu or an overflow lists its
/// commands in its place.
#[test]
fn an_app_group_submenu_stays_a_submenu_in_the_menu_bar() {
    for (name, platform) in PLATFORMS {
        let chosen = signal(Vec::<&'static str>::new());
        let app = App::new()
            .name("Notes")
            .commands(move || {
                Commands::new().submenu(
                    CommandGroup::App,
                    "Accounts",
                    [Command::new("account.personal", "Personal")
                        .on_invoke(move || chosen.update(|c| c.push("personal")))],
                )
            })
            .window(Window::new("Notes", || Text::new("body").into()));
        let mut ui = mount(app, platform, Caps::Full);
        let menu = match platform {
            Platform::MacOS => "Notes",
            _ => "File",
        };
        assert!(
            ui.menu_item(&[menu, "Personal"]).is_none(),
            "{name}: not flattened into {menu}"
        );
        ui.choose_menu_item(&[menu, "Accounts", "Personal"])
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(chosen.get(), vec!["personal"], "{name}");
    }
}

/// Review of #57 batch 2: without a menu bar, a window whose toolbar is a
/// low-level `view::Toolbar` (not the shell's) still gets the primary
/// menu, so a command without a shortcut is reachable; the toolbar's own
/// item stays.
#[test]
fn without_a_menu_bar_a_low_level_toolbar_gets_the_primary_menu() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let ran = signal(0u32);
            let app = App::new()
                .commands(move || {
                    Commands::new().command(
                        CommandGroup::File,
                        Command::new("only", "Run").on_invoke(move || ran.update(|n| *n += 1)),
                    )
                })
                .window(Window::new("Raw", || Text::new("body").into()).toolbar(|| {
                    crate::view::Toolbar::new().item(crate::view::ToolbarItem::button("Direct"))
                }));
            let mut ui = mount_menu_less(app, platform, caps);
            let missing = command_reachability(&mut ui, W, &[("only".into(), "Run".into())]);
            assert!(
                missing.is_empty(),
                "{name} {caps:?}: unreachable {missing:?}"
            );
            if caps.capabilities().toolbars {
                assert!(ui.toolbar_item(W, "Direct").is_some(), "{name}");
            }
        }
    }
}

/// A command's icon and destructive role reach its menu item in every menu
/// made from it: the menu bar's or the primary menu's, as a role item too
/// (About), and a context menu's. Before wire 18 both were dropped.
#[test]
fn a_commands_icon_and_destructive_role_reach_its_menu_items() {
    use crate::protocol::{MenuItemStyle, NativeMenuItem};
    let app = || {
        App::new()
            .name("Contacts")
            .commands(|| {
                Commands::standard().group(
                    CommandGroup::App,
                    [
                        Command::new("app.about", "About Contacts")
                            .icon(Icon::Info)
                            .role(CommandRole::About),
                        Command::new("contact.delete", "Delete Contact")
                            .icon(Icon::Delete)
                            .role(CommandRole::Destructive),
                        Command::new("contact.plain", "Plain"),
                    ],
                )
            })
            .window(Window::new("Contacts", || {
                crate::view::Surface::new()
                    .test_id("surface")
                    .context_menu(|| {
                        CommandMenu::new()
                            .command("contact.plain")
                            .submenu("More", CommandMenu::new().command("contact.delete"))
                            .into()
                    })
                    .into()
            }))
    };
    let look = |item: &NativeMenuItem| (item.icon, item.style);
    let delete = (Some(Icon::Delete), MenuItemStyle::Destructive);
    let plain = (None, MenuItemStyle::Normal);
    for (name, platform) in PLATFORMS {
        let mut ui = mount(app(), platform, Caps::Full);
        let items: Vec<_> = ui
            .menu_bar
            .iter()
            .flatten()
            .flat_map(|menu| menu.items())
            .map(|item| (item.title.clone(), look(item)))
            .collect();
        for (title, want) in [
            ("About Contacts", (Some(Icon::Info), MenuItemStyle::Normal)),
            ("Delete Contact", delete),
            ("Plain", plain),
        ] {
            let shown = items.iter().find(|(t, _)| t == title);
            assert_eq!(shown.map(|(_, l)| *l), Some(want), "{name}: {title}");
        }
        let surface = ui.find_by_test_id("surface").expect("the surface");
        assert!(ui.request_context_menu(surface, 1.0, 1.0));
        let item = |path: &[&str]| look(ui.context_menu_item(path).expect("the item"));
        assert_eq!(item(&["Plain"]), plain, "{name}");
        assert_eq!(item(&["More", "Delete Contact"]), delete, "{name}");
    }
}

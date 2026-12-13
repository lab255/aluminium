//! Settings: a window on macOS, a page on Windows, a dialog on GNOME,
//! opened by the platform's shortcut and its menu entry, and never twice.

use super::{mount, tagged, Caps, CAPS, PLATFORMS};
use crate::components::shell::{
    tags, NavigationSplit, Settings, SettingsPane, Sidebar, SidebarItem, SidebarSection,
};
use crate::headless::HeadlessUi;
use crate::protocol::{Icon, Key, Modifiers, PointerButton, WindowId};
use crate::reactive::signal;
use crate::theme::{Platform, SettingsPresentation};
use crate::view::Text;
use crate::{App, Window};

const W: WindowId = WindowId(1);

fn settings() -> Settings {
    Settings::new()
        .pane(SettingsPane::new("General", Icon::Settings, || {
            Text::new("general pane")
        }))
        .pane(SettingsPane::new("Accounts", Icon::Share, || {
            Text::new("accounts pane")
        }))
}

/// An app whose window is a NavigationSplit (a page host) or plain text.
fn app(split: bool) -> App {
    App::new().name("Notes").settings(settings).window(
        Window::new("Notes", move || {
            if split {
                let current = signal(Some(0u8));
                NavigationSplit::new(
                    move || {
                        Sidebar::new(current).section(
                            SidebarSection::new("Notes")
                                .item(SidebarItem::new(0, "All"))
                                .item(SidebarItem::new(1, "Recent")),
                        )
                    },
                    || Text::new("note body"),
                )
                .into()
            } else {
                Text::new("note body").into()
            }
        })
        .size(900.0, 600.0),
    )
}

fn open_windows(ui: &HeadlessUi) -> Vec<WindowId> {
    let mut ids: Vec<_> = ui
        .windows
        .iter()
        .filter(|(_, w)| w.open)
        .map(|(id, _)| *id)
        .collect();
    ids.sort();
    ids
}

fn visible(ui: &HeadlessUi, text: &str) -> bool {
    ui.widgets
        .iter()
        .any(|(id, w)| w.text == text && !ui.is_hidden(*id))
}

fn shortcut(ui: &mut HeadlessUi) {
    ui.press_key(W, Key::Character(','), Modifiers::PRIMARY);
}

fn menu_path(platform: Platform) -> [&'static str; 2] {
    match platform {
        Platform::MacOS => ["Notes", "Settings…"],
        Platform::Windows => ["File", "Settings"],
        _ => ["File", "Preferences"],
    }
}

/// Assert the settings are shown as `platform`'s idiom presents them.
fn assert_presented(ui: &HeadlessUi, platform: Platform, caps: Caps, name: &str) {
    match platform {
        Platform::MacOS => {
            let windows = open_windows(ui);
            assert_eq!(windows.len(), 2, "{name}: a settings window");
            let settings = windows[1];
            assert_eq!(ui.windows[&settings].title, "General", "{name}");
            for pane in ["General", "Accounts"] {
                if caps.capabilities().toolbars {
                    assert!(ui.toolbar_item(settings, pane).is_some(), "{name}");
                } else {
                    assert!(visible(ui, pane), "{name}: a composed toolbar");
                }
            }
            assert!(visible(ui, "general pane"), "{name}");
        }
        Platform::Windows => {
            assert_eq!(open_windows(ui).len(), 1, "{name}: no second window");
            assert!(visible(ui, "general pane"), "{name}: a page");
            assert!(!visible(ui, "note body"), "{name}: in place of the content");
            assert!(tagged(ui, tags::DIALOG).is_empty(), "{name}");
        }
        _ => {
            assert_eq!(open_windows(ui).len(), 1, "{name}: no second window");
            assert_eq!(tagged(ui, tags::DIALOG).len(), 1, "{name}: a dialog");
            assert!(ui.has_text("Preferences"), "{name}: titled by the idiom");
            assert!(visible(ui, "general pane"), "{name}");
            assert!(visible(ui, "note body"), "{name}: over the content");
        }
    }
}

#[test]
fn settings_open_by_idiom_from_the_platform_shortcut_and_only_once() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let mut ui = mount(app(true), platform, caps);
            assert!(!visible(&ui, "general pane"));
            shortcut(&mut ui);
            assert_presented(&ui, platform, caps, &format!("{name} {caps:?}"));
            let widgets = ui.widgets.len();
            shortcut(&mut ui);
            assert_presented(&ui, platform, caps, &format!("{name} {caps:?} again"));
            assert_eq!(
                ui.widgets.len(),
                widgets,
                "{name} {caps:?}: not shown twice"
            );
        }
    }
}

#[test]
fn settings_open_from_the_platform_menu_entry() {
    for (name, platform) in PLATFORMS {
        let mut ui = mount(app(true), platform, Caps::Full);
        ui.choose_menu_item(&menu_path(platform))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_presented(&ui, platform, Caps::Full, name);
    }
}

#[test]
fn settings_panes_switch_from_the_window_toolbar() {
    let mut ui = mount(app(false), Platform::MacOS, Caps::Full);
    shortcut(&mut ui);
    let settings = open_windows(&ui)[1];
    assert_eq!(
        ui.toolbar_item(settings, "General").unwrap().checked,
        Some(true)
    );
    let accounts = ui.toolbar_item(settings, "Accounts").unwrap().id;
    ui.click_toolbar(settings, accounts).unwrap();
    assert_eq!(
        ui.windows[&settings].title, "Accounts",
        "titled by its pane"
    );
    assert!(visible(&ui, "accounts pane"));
    assert!(!visible(&ui, "general pane"));
    assert_eq!(
        ui.toolbar_item(settings, "Accounts").unwrap().checked,
        Some(true)
    );
    assert_eq!(
        ui.toolbar_item(settings, "General").unwrap().checked,
        Some(false)
    );
}

#[test]
fn a_settings_page_closes_when_a_destination_is_chosen() {
    let mut ui = mount(app(true), Platform::Windows, Caps::Full);
    shortcut(&mut ui);
    assert!(visible(&ui, "general pane"));
    let row = tagged(&ui, crate::components::content::tags::LIST_ROW)
        .into_iter()
        .find(|id| ui.widgets[id].a11y_label.as_deref() == Some("Recent"))
        .unwrap();
    let f = ui.absolute_frame(row);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let hit = ui.pointer_down_with(W, x, y, PointerButton::Primary, Modifiers::NONE, 1);
    assert_eq!(hit, Some(row), "the row takes the press");
    ui.pointer_up(W, x, y, PointerButton::Primary);
    assert!(!visible(&ui, "general pane"));
    assert!(visible(&ui, "note body"));
}

#[test]
fn without_a_page_host_a_page_idiom_opens_a_window() {
    let mut ui = mount(app(false), Platform::Windows, Caps::Full);
    shortcut(&mut ui);
    assert_eq!(open_windows(&ui).len(), 2);
}

/// Opening the settings builds them once, whatever the presentation,
/// and switching panes does not build them again.
#[test]
fn opening_the_settings_builds_them_once() {
    for (name, platform) in PLATFORMS {
        let builds = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = builds.clone();
        let app = App::new()
            .name("Notes")
            .settings(move || {
                counter.set(counter.get() + 1);
                settings()
            })
            .window(
                Window::new("Notes", || {
                    let current = signal(Some(0u8));
                    NavigationSplit::new(
                        move || {
                            Sidebar::new(current).section(
                                SidebarSection::new("Notes").item(SidebarItem::new(0, "All")),
                            )
                        },
                        || Text::new("note body"),
                    )
                    .into()
                })
                .size(900.0, 600.0),
            );
        let mut ui = mount(app, platform, Caps::Full);
        let before = builds.get();
        shortcut(&mut ui);
        assert!(visible(&ui, "general pane"), "{name}");
        if platform == Platform::MacOS {
            let window = open_windows(&ui)[1];
            let accounts = ui.toolbar_item(window, "Accounts").unwrap().id;
            ui.click_toolbar(window, accounts).unwrap();
        } else {
            let tabs = tagged(&ui, tags::TAB);
            assert_eq!(tabs.len(), 2, "{name}: a tab per pane");
            ui.click_id(tabs[1]);
        }
        assert!(visible(&ui, "accounts pane"), "{name}");
        assert_eq!(builds.get() - before, 1, "{name}: built once");
    }
}

#[test]
fn an_app_may_choose_its_settings_presentation() {
    let app = App::new()
        .settings(|| settings().presentation(SettingsPresentation::Dialog))
        .window(Window::new("Notes", || Text::new("note body").into()));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    shortcut(&mut ui);
    assert_eq!(open_windows(&ui).len(), 1);
    assert_eq!(tagged(&ui, tags::DIALOG).len(), 1);
}

#[test]
fn settings_as_the_only_scene_open_at_launch_and_once() {
    for (name, platform) in PLATFORMS {
        let app = App::new().name("Companion").settings_scene(settings);
        let mut ui = mount(app, platform, Caps::Full);
        assert_eq!(open_windows(&ui), vec![W], "{name}: the settings window");
        assert_eq!(ui.windows[&W].title, "General", "{name}");
        assert!(visible(&ui, "general pane"), "{name}");
        shortcut(&mut ui);
        assert_eq!(open_windows(&ui), vec![W], "{name}: not a second window");
        assert!(tagged(&ui, tags::DIALOG).is_empty(), "{name}: nor a dialog");
        let mut path = menu_path(platform);
        if platform == Platform::MacOS {
            path[0] = "Companion";
        }
        assert!(ui.menu_item(&path).is_some(), "{name}: in the menu");
    }
}

#[test]
fn a_settings_window_with_many_panes_has_a_sidebar_and_no_settings_entry_of_its_own() {
    let many = || {
        (0..9).fold(Settings::new(), |s, i| {
            s.pane(SettingsPane::new(
                format!("Pane {i}"),
                Icon::Settings,
                move || Text::new(format!("pane {i} body")),
            ))
        })
    };
    let app = App::new().settings_scene(many);
    let ui = mount(app, Platform::Windows, Caps::Full);
    assert!(visible(&ui, "Pane 8"), "a sidebar lists every pane");
    assert!(visible(&ui, "pane 0 body"));
    assert!(
        !visible(&ui, "Settings"),
        "no Settings button in the settings window"
    );
}

#[test]
fn a_settings_page_opens_in_the_window_it_was_asked_from() {
    let doc = |name: &'static str| {
        Window::new(name, move || {
            let current = signal(Some(0u8));
            NavigationSplit::new(
                move || {
                    Sidebar::new(current)
                        .section(SidebarSection::new("Notes").item(SidebarItem::new(0, "All")))
                },
                move || Text::new(format!("{name} body")),
            )
            .into()
        })
        .size(900.0, 600.0)
    };
    let app = App::new()
        .settings(settings)
        .window(doc("one"))
        .window(doc("two"));
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    shortcut(&mut ui);
    let pane_in = |ui: &HeadlessUi, window: WindowId| {
        ui.widgets.iter().any(|(id, w)| {
            w.text == "general pane" && !ui.is_hidden(*id) && ui.window_of(*id) == window
        })
    };
    assert!(pane_in(&ui, W), "the window asked from shows the page");
    assert!(
        !pane_in(&ui, WindowId(2)),
        "the other window keeps its document"
    );
    assert!(visible(&ui, "two body"));
    ui.press_key(WindowId(2), Key::Character(','), Modifiers::PRIMARY);
    assert!(pane_in(&ui, WindowId(2)));
}

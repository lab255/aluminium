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
                    // An icon item, named by the pane's title.
                    assert!(
                        ui.widgets
                            .iter()
                            .any(|(id, w)| w.a11y_label.as_deref() == Some(pane)
                                && !ui.is_hidden(*id)),
                        "{name}: a composed toolbar"
                    );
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

/// An app whose window shows a NavigationSplit; its settings have a
/// draft field and a counter, both on state the builder creates, in two
/// panes. `builds` counts the builder's runs.
fn stateful(
    builds: std::rc::Rc<std::cell::Cell<u32>>,
    open_from: crate::Signal<bool>,
    ask: crate::Signal<bool>,
) -> App {
    use crate::view::{Button, Column, TextInput};
    App::new()
        .name("Notes")
        .settings(move || {
            builds.set(builds.get() + 1);
            let draft = signal(String::new());
            let count = signal(0u32);
            Settings::new()
                .pane(SettingsPane::new("General", Icon::Settings, move || {
                    Column::new()
                        .child(TextInput::new().bind(draft).test_id("draft"))
                        .child(Button::new("Bump").on_click(move || count.update(|c| *c += 1)))
                        .child(Text::dynamic(move || format!("bumped {}", count.get())))
                }))
                .pane(SettingsPane::new("Advanced", Icon::Share, || {
                    Text::new("advanced pane")
                }))
        })
        .window(
            Window::new("Notes", move || {
                let current = signal(Some(0u8));
                NavigationSplit::new(
                    move || {
                        Sidebar::new(current)
                            .section(SidebarSection::new("Notes").item(SidebarItem::new(0, "All")))
                    },
                    move || {
                        // Settings asked for from a subtree that is then
                        // replaced.
                        crate::view::Dyn::new(move || {
                            if open_from.get() {
                                // Asked for from an effect of this subtree,
                                // in its scope.
                                crate::reactive::effect(move || {
                                    if ask.get() {
                                        crate::components::shell::open_settings();
                                    }
                                });
                                Column::new()
                                    .child(Button::new("Open settings").on_click(|| {
                                        crate::components::shell::open_settings();
                                    }))
                                    .child(Button::new("Ask").on_click(move || ask.set(true)))
                                    .into()
                            } else {
                                Text::new("replaced").into()
                            }
                        })
                    },
                )
                .into()
            })
            .size(900.0, 600.0),
        )
}

/// Review round 2: the settings outlive whatever asked for them. Opened
/// from a subtree that is then replaced, their builder's state is still
/// alive: the pane's button still counts.
#[test]
fn settings_own_their_builders_state() {
    for (name, platform) in PLATFORMS {
        let (open_from, ask) = (signal(true), signal(false));
        let mut ui = mount(
            stateful(std::rc::Rc::default(), open_from, ask),
            platform,
            Caps::Full,
        );
        ui.click("Ask");
        assert!(visible(&ui, "bumped 0"), "{name}: shown");
        open_from.set(false);
        ui.flush();
        assert!(
            visible(&ui, "replaced") || platform == Platform::Windows,
            "{name}"
        );
        ui.click("Bump");
        assert!(
            visible(&ui, "bumped 1"),
            "{name}: the builder's state lives"
        );
    }
}

/// Review round 2: asking again for settings that are shown changes
/// nothing: the builder does not run again, an edit in progress and the
/// pane shown stay.
#[test]
fn asking_again_for_shown_settings_keeps_the_draft_and_the_pane() {
    for (name, platform) in PLATFORMS {
        let builds = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut ui = mount(
            stateful(builds.clone(), signal(true), signal(false)),
            platform,
            Caps::Full,
        );
        shortcut(&mut ui);
        let window = open_windows(&ui).last().copied().unwrap_or(W);
        let draft = ui.find_by_test_id("draft").unwrap();
        ui.type_text(draft, "My unfinished preference");
        shortcut(&mut ui);
        if window != W {
            ui.press_key(window, Key::Character(','), Modifiers::PRIMARY);
        }
        let draft = ui.find_by_test_id("draft").unwrap();
        assert_eq!(
            ui.widgets[&draft].text, "My unfinished preference",
            "{name}: the draft stays"
        );
        assert_eq!(builds.get(), 1, "{name}: built once");
        // The pane shown stays too.
        match platform {
            Platform::MacOS => {
                let advanced = ui.toolbar_item(window, "Advanced").unwrap().id;
                ui.click_toolbar(window, advanced).unwrap();
            }
            _ => ui.click_id(tagged(&ui, tags::TAB)[1]),
        }
        assert!(visible(&ui, "advanced pane"), "{name}");
        shortcut(&mut ui);
        assert!(visible(&ui, "advanced pane"), "{name}: the pane stays");
        assert_eq!(builds.get(), 1, "{name}: still built once");
    }
}

/// Review round 2: a window's settings-page state goes with its last
/// page host: hosting and removing one again and again holds no more.
#[test]
fn a_page_hosts_state_goes_with_it() {
    let shown = signal(true);
    let mut ui = mount(
        App::new().name("Notes").settings(settings).window(
            Window::new("Notes", move || {
                crate::view::Dyn::new(move || {
                    if shown.get() {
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
                    } else {
                        Text::new("none").into()
                    }
                })
                .into()
            })
            .size(900.0, 600.0),
        ),
        Platform::Windows,
        Caps::Full,
    );
    let page = crate::components::shell::reachability::current_shell()
        .and_then(|s| s.settings.page_signal(W))
        .expect("a page signal while hosted");
    assert_eq!(page.try_get(), Some(false));
    shown.set(false);
    ui.flush();
    assert_eq!(page.try_get(), None, "disposed with its last host");
    for _ in 0..20 {
        shown.set(true);
        ui.flush();
        shown.set(false);
        ui.flush();
    }
    let shell = crate::components::shell::reachability::current_shell().unwrap();
    assert!(shell.settings.page_signal(W).is_none(), "no state left");
}

/// `open_settings()` from a button's click handler opens the settings: the
/// shell is found where no window's context is in scope.
#[test]
fn open_settings_works_from_a_click_handler() {
    for (name, platform) in PLATFORMS {
        let mut ui = mount(
            stateful(std::rc::Rc::default(), signal(true), signal(false)),
            platform,
            Caps::Full,
        );
        ui.click("Open settings");
        assert!(visible(&ui, "bumped 0"), "{name}: shown");
    }
}

// ---------------------------------------------------------------------------
// Pane navigation and size (WS-11C3 settings)

use crate::components::shell::SettingsNavigation;

fn sidebar_app(split: bool, navigation: SettingsNavigation) -> App {
    let mut app = app(split);
    app = app.settings(move || settings().navigation(navigation));
    app
}

/// Asked for, a sidebar lists the panes whatever their count: in the
/// settings window (no toolbar tabs) and on the settings page. GNOME's
/// dialog keeps its view switcher.
#[test]
fn settings_may_list_a_few_panes_in_a_sidebar() {
    for (name, platform) in PLATFORMS {
        let mut ui = mount(
            sidebar_app(true, SettingsNavigation::Sidebar),
            platform,
            Caps::Full,
        );
        shortcut(&mut ui);
        if platform == Platform::Linux {
            assert_eq!(tagged(&ui, tags::DIALOG).len(), 1, "{name}");
            assert!(visible(&ui, "general pane"), "{name}");
            continue;
        }
        let settings = *open_windows(&ui).last().unwrap();
        assert!(
            ui.windows[&settings]
                .toolbar
                .as_ref()
                .is_none_or(|t| t.items.is_empty()),
            "{name}: no toolbar tabs"
        );
        let row = ui
            .find_by_test_id("settings.pane.1")
            .expect("a sidebar row per pane");
        assert!(ui.find_by_test_id("settings.pane.0").is_some(), "{name}");
        assert!(visible(&ui, "general pane"), "{name}");
        // Rows are chosen by the pointer, as in a list.
        let f = ui.absolute_frame(row);
        let window = ui.window_of(row);
        let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
        ui.pointer_down(window, x, y, PointerButton::Primary);
        ui.pointer_up(window, x, y, PointerButton::Primary);
        assert!(visible(&ui, "accounts pane"), "{name}");
        assert!(!visible(&ui, "general pane"), "{name}");
        if platform == Platform::MacOS {
            assert_eq!(ui.windows[&settings].title, "Accounts", "{name}");
        } else {
            assert!(!visible(&ui, "note body"), "{name}: a page");
        }
    }
}

/// Tabs asked for keep toolbar tabs however many panes there are.
#[test]
fn settings_may_keep_toolbar_tabs_for_many_panes() {
    let many = || {
        (0..9)
            .fold(Settings::new(), |s, i| {
                s.pane(SettingsPane::new(
                    format!("Pane {i}"),
                    Icon::Settings,
                    move || Text::new(format!("pane {i} body")),
                ))
            })
            .navigation(SettingsNavigation::Tabs)
    };
    let ui = mount(App::new().settings_scene(many), Platform::MacOS, Caps::Full);
    let settings = open_windows(&ui)[0];
    assert!(ui.toolbar_item(settings, "Pane 8").is_some());
    assert!(
        ui.find_by_test_id("settings.pane.0").is_none(),
        "no sidebar"
    );
}

/// The app sizes its settings window; without, it opens at the form
/// window size.
#[test]
fn settings_size_and_min_size_size_the_settings_window() {
    let sized = crate::components::shell::settings::settings_window(
        std::rc::Rc::new(settings().size(720.0, 540.0).min_size(500.0, 400.0)),
        Platform::MacOS,
        None,
        None,
    );
    assert_eq!((sized.width, sized.height), (720.0, 540.0));
    assert_eq!((sized.min_width, sized.min_height), (500.0, 400.0));
    let default = crate::components::shell::settings::settings_window(
        std::rc::Rc::new(settings()),
        Platform::MacOS,
        None,
        None,
    );
    assert_eq!(
        (default.width, default.height),
        crate::components::shell::SETTINGS_WINDOW_SIZE
    );
    // And opened through the shell.
    let app = App::new().settings_scene(|| settings().size(720.0, 540.0));
    let ui = mount(app, Platform::MacOS, Caps::Full);
    let w = &ui.windows[&open_windows(&ui)[0]];
    assert_eq!((w.width, w.height), (720.0, 540.0));
}

/// On the Windows settings page, a window narrower than the compact width
/// has no room for the pane sidebar beside the pane: the sidebar gives
/// way to a pane picker above the pane, which keeps the window's width,
/// and widening brings the sidebar back on the chosen pane.
#[test]
fn a_narrow_settings_page_lists_its_panes_in_a_picker() {
    let app = App::new()
        .name("Notes")
        .settings(|| settings().navigation(SettingsNavigation::Sidebar))
        .window(
            Window::new("Notes", || {
                let current = signal(Some(0u8));
                NavigationSplit::new(
                    move || {
                        Sidebar::new(current)
                            .section(SidebarSection::new("Notes").item(SidebarItem::new(0, "All")))
                    },
                    || Text::new("note body"),
                )
                .into()
            })
            .size(320.0, 600.0),
        );
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    shortcut(&mut ui);
    let general = ui.find_by_text("general pane").expect("the pane");
    let f = ui.absolute_frame(general);
    assert!(
        f.x >= 0.0 && f.x + f.width <= 320.0 + 0.5,
        "the pane is in the window: {f:?}"
    );
    let row = ui
        .find_by_test_id("settings.pane.1")
        .expect("a sidebar row");
    assert!(ui.is_hidden(row), "no sidebar while compact");
    let picker = ui
        .find_by_test_id(crate::components::shell::settings::PANE_PICKER_TEST_ID)
        .expect("a pane picker");
    assert!(!ui.is_hidden(picker));
    let p = ui.absolute_frame(picker);
    assert!(p.x >= 0.0 && p.x + p.width <= 320.5, "{p:?}");
    assert!(
        f.y >= p.y + p.height && f.y + f.height <= 600.0,
        "the pane is under the picker, in the window: {p:?} {f:?}"
    );
    ui.select(picker, 1);
    assert!(visible(&ui, "accounts pane"));
    assert!(!visible(&ui, "general pane"));
    ui.resize(W, 900.0, 600.0);
    assert!(ui.is_hidden(picker), "the sidebar is back");
    assert!(!ui.is_hidden(row));
    assert!(visible(&ui, "accounts pane"), "on the chosen pane");
}

/// The labels of the list rows shown as selected, sorted.
fn selected_rows(ui: &HeadlessUi) -> Vec<String> {
    let mut rows: Vec<String> = ui
        .widgets
        .iter()
        .filter(|(id, w)| {
            w.chrome.a11y_selected
                && !ui.is_hidden(**id)
                && ui.core().polish_tag(**id) == Some(crate::components::content::tags::LIST_ROW)
        })
        .filter_map(|(_, w)| w.a11y_label.clone())
        .collect();
    rows.sort();
    rows
}

fn click(ui: &mut HeadlessUi, id: crate::protocol::WidgetId) {
    let f = ui.absolute_frame(id);
    let window = ui.window_of(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down(window, x, y, PointerButton::Primary);
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

fn row(ui: &HeadlessUi, label: &str) -> crate::protocol::WidgetId {
    tagged(ui, crate::components::content::tags::LIST_ROW)
        .into_iter()
        .find(|id| ui.widgets[id].a11y_label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("a {label} row"))
}

/// R5-W14: Windows' settings page is a destination of the navigation
/// pane: a Settings row at the pane's foot, selected while the page shows,
/// when no other row shows as selected; the page is titled in its content.
/// Choosing the destination that was selected before leaves the page.
#[test]
fn the_windows_settings_page_is_a_destination_of_the_pane() {
    let mut ui = mount(app(true), Platform::Windows, Caps::Full);
    assert_eq!(selected_rows(&ui), ["All"]);
    let entry = ui
        .find_by_test_id("sidebar.settings")
        .expect("a Settings row");
    assert_eq!(ui.widgets[&entry].a11y_label.as_deref(), Some("Settings"));
    click(&mut ui, entry);
    assert!(visible(&ui, "general pane"), "the page shows");
    assert_eq!(selected_rows(&ui), ["Settings"]);
    let title = ui
        .find_by_test_id("settings.page.title")
        .expect("the page's title");
    // Behind tabs, the page is titled by the current pane, as a pane
    // beside a sidebar is (review r1 minor; it read "Settings").
    assert_eq!(ui.widgets[&title].text, "General");
    assert!(!ui.is_hidden(title), "in the content");
    let accounts = tagged(&ui, tags::TAB)[1];
    click(&mut ui, accounts);
    assert_eq!(ui.widgets[&title].text, "Accounts", "follows the tab");
    let general = tagged(&ui, tags::TAB)[0];
    click(&mut ui, general);

    let all = row(&ui, "All");
    click(&mut ui, all);
    assert!(!visible(&ui, "general pane"), "the page is left");
    assert!(visible(&ui, "note body"));
    assert_eq!(selected_rows(&ui), ["All"]);
}

/// Other idioms keep the Settings button and their pane's selection.
#[test]
fn only_windows_makes_settings_a_destination_of_the_pane() {
    for (name, platform) in PLATFORMS {
        if platform == Platform::Windows {
            continue;
        }
        let ui = mount(app(true), platform, Caps::Full);
        assert!(ui.find_by_test_id("sidebar.settings").is_none(), "{name}");
        assert_eq!(selected_rows(&ui), ["All"], "{name}");
    }
}

/// R5-W14: beside a sidebar of panes, each pane is titled with its name.
#[test]
fn a_windows_settings_pane_is_titled_with_its_name() {
    let mut ui = mount(
        sidebar_app(true, SettingsNavigation::Sidebar),
        Platform::Windows,
        Caps::Full,
    );
    shortcut(&mut ui);
    let title = |ui: &HeadlessUi| {
        let id = ui
            .find_by_test_id("settings.pane.title")
            .expect("the pane's title");
        assert!(!ui.is_hidden(id));
        ui.widgets[&id].text.clone()
    };
    assert_eq!(title(&ui), "General");
    let pane = ui.find_by_test_id("settings.pane.1").unwrap();
    click(&mut ui, pane);
    assert_eq!(title(&ui), "Accounts");
    assert_eq!(selected_rows(&ui), ["Accounts", "Settings"]);
}

/// R5-W14: a view beside the split (Notes' status bar) can tell whether
/// the settings page shows.
#[test]
fn a_view_beside_the_split_knows_whether_the_settings_page_shows() {
    let app = App::new().name("Notes").settings(settings).window(
        Window::new("Notes", move || {
            let current = signal(Some(0u8));
            let shown = crate::components::shell::use_settings_page_shown();
            crate::view::Column::new()
                .grow()
                .child(NavigationSplit::new(
                    move || {
                        Sidebar::new(current)
                            .section(SidebarSection::untitled().item(SidebarItem::new(0, "All")))
                    },
                    || Text::new("note body"),
                ))
                .child(Text::dynamic(move || {
                    if shown() { "on the page" } else { "on a note" }.to_string()
                }))
                .into()
        })
        .size(900.0, 600.0),
    );
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    assert!(visible(&ui, "on a note"));
    shortcut(&mut ui);
    assert!(visible(&ui, "general pane"));
    assert!(visible(&ui, "on the page"));
    let all = row(&ui, "All");
    click(&mut ui, all);
    assert!(visible(&ui, "on a note"));
}

/// Two panes are two views, however alike: what was typed in one is not in
/// the other, nor is the focus.
#[test]
fn another_pane_shares_no_widget_with_the_one_before() {
    use crate::view::{Column, TextInput};
    let many = || {
        (0..9).fold(Settings::new(), |s, i| {
            let title = format!("Pane {i}");
            s.pane(SettingsPane::new(title, Icon::Settings, move || {
                let mut content = Column::new();
                if i == 1 {
                    content = content.child(Text::new("about this pane"));
                }
                content.child(TextInput::new().placeholder(format!("field {i}")))
            }))
        })
    };
    let app = App::new().settings_scene(many);
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    let field = |ui: &HeadlessUi, i: usize| {
        let name = format!("field {i}");
        let found = ui.widgets.iter().find(|(_, w)| w.placeholder == name);
        *found.expect("the pane's field").0
    };
    let first = field(&ui, 0);
    ui.focus(first);
    ui.type_text(first, "draft");
    for i in 1..3 {
        let pane = row(&ui, &format!("Pane {i}"));
        click(&mut ui, pane);
        let now = field(&ui, i);
        assert_eq!(ui.widget(now).text, "", "pane {i}");
        assert_ne!(now, first, "pane {i}");
    }
}

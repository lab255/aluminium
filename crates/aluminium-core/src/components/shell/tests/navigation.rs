//! NavigationSplit, Sidebar, Inspector and Tabs.

use super::{mount, mount_themed, tagged, Caps, CAPS, PLATFORMS};
use crate::components::shell::{
    tags, Inspector, NavigationSplit, Sidebar, SidebarItem, SidebarSection, Tab, Tabs,
};
use crate::headless::HeadlessUi;
use crate::protocol::{Icon, ToolbarPlacement, WidgetKind, WindowId};
use crate::reactive::{signal, Signal};
use crate::theme::Platform;
use crate::view::{self, Column, Dyn, Text, TextInput};
use crate::{App, Window};

const W: WindowId = WindowId(1);

fn mail(current: Signal<Option<&'static str>>, inspector: bool) -> App {
    App::new().window(
        Window::new("Mail", move || {
            let mut split = NavigationSplit::new(
                move || {
                    Sidebar::new(current)
                        .label("Mailboxes")
                        .section(
                            SidebarSection::new("Mail")
                                .item(SidebarItem::new("inbox", "Inbox").badge("3"))
                                .item(SidebarItem::new("sent", "Sent").badge("")),
                        )
                        .footer(SidebarItem::new("trash", "Trash"))
                },
                move || Dyn::new(move || Text::new(format!("Showing {:?}", current.get())).into()),
            );
            if inspector {
                split = split.inspector(Inspector::new(|| Text::new("Details")));
            }
            split.into()
        })
        .size(1200.0, 500.0),
    )
}

/// The visible widgets showing `text`.
fn visible(ui: &HeadlessUi, text: &str) -> usize {
    ui.widgets
        .iter()
        .filter(|(id, w)| w.text == text && !ui.is_hidden(**id))
        .count()
}

fn content_x(ui: &HeadlessUi) -> f32 {
    let id = ui
        .widgets
        .iter()
        .find(|(id, w)| w.text.starts_with("Showing") && !ui.is_hidden(**id))
        .map(|(id, _)| *id)
        .expect("content");
    ui.absolute_frame(id).x
}

#[test]
fn a_navigation_split_collapses_at_compact_width_keeps_its_selection_and_restores_the_divider() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let current = signal(Some("sent"));
            let mut ui = mount(mail(current, false), platform, caps);
            assert_eq!(visible(&ui, "Inbox"), 1, "{name} {caps:?}");
            if caps != Caps::NoToolbarsOrSplits {
                let split = ui.only(WidgetKind::SplitView);
                ui.drag_divider(split, 0, 300.0).unwrap();
            }
            let wide = content_x(&ui);
            assert!(wide > 150.0, "{name} {caps:?}: content at {wide}");

            ui.resize(W, 500.0, 500.0);
            assert_eq!(
                visible(&ui, "Inbox"),
                0,
                "{name} {caps:?}: sidebar collapsed"
            );
            assert!(content_x(&ui) < 50.0, "{name} {caps:?}");
            assert_eq!(tagged(&ui, tags::SIDEBAR_SHOW).len(), 1, "{name} {caps:?}");
            assert_eq!(current.get(), Some("sent"), "{name} {caps:?}");
            assert!(ui.has_text("Showing Some(\"sent\")"));

            ui.resize(W, 1200.0, 500.0);
            assert_eq!(visible(&ui, "Inbox"), 1, "{name} {caps:?}");
            assert!(
                tagged(&ui, tags::SIDEBAR_SHOW).is_empty(),
                "{name} {caps:?}"
            );
            assert_eq!(content_x(&ui), wide, "{name} {caps:?}: divider restored");
            assert_eq!(current.get(), Some("sent"));
        }
    }
}

#[test]
fn a_collapsed_sidebar_shows_over_the_content_until_a_destination_is_chosen() {
    let current = signal(Some("inbox"));
    let mut ui = mount(mail(current, false), Platform::Windows, Caps::Full);
    ui.resize(W, 500.0, 500.0);
    let show = tagged(&ui, tags::SIDEBAR_SHOW)[0];
    ui.click_id(show);
    assert_eq!(visible(&ui, "Inbox"), 1, "shown over the content");
    current.set(Some("sent"));
    ui.flush();
    assert_eq!(visible(&ui, "Inbox"), 0, "choosing a destination hides it");
    assert!(ui.has_text("Showing Some(\"sent\")"));
}

#[test]
fn an_inspector_hides_below_its_width_and_comes_back() {
    let mut ui = mount(mail(signal(None), true), Platform::MacOS, Caps::Full);
    assert_eq!(visible(&ui, "Details"), 1);
    ui.resize(W, 900.0, 500.0);
    assert_eq!(visible(&ui, "Details"), 0);
    assert_eq!(visible(&ui, "Inbox"), 1, "the sidebar stays");
    ui.resize(W, 1200.0, 500.0);
    assert_eq!(visible(&ui, "Details"), 1);
}

#[test]
fn sidebar_badges_show_their_text_and_hide_when_empty() {
    let ui = mount(mail(signal(None), false), Platform::MacOS, Caps::Full);
    let badges = tagged(&ui, tags::SIDEBAR_BADGE);
    assert_eq!(badges.len(), 1, "the empty badge is hidden");
    assert_eq!(visible(&ui, "3"), 1);
    assert_eq!(visible(&ui, "Trash"), 1, "the footer item");
}

#[test]
fn a_sidebar_count_is_plain_text_on_macos_and_a_pill_elsewhere() {
    // (background, the count's colour) per idiom, under the same tokens.
    let look = |platform| {
        let ui = mount(mail(signal(None), false), platform, Caps::Full);
        let badge = tagged(&ui, tags::SIDEBAR_BADGE)[0];
        let count = ui.find_by_text("3").expect("the count shows");
        let background = ui.widgets[&badge].background.filter(|c| c.a > 0);
        (background, ui.widgets[&count].text_color)
    };
    let (mac_background, mac_text) = look(Platform::MacOS);
    assert_eq!(mac_background, None, "a source list's count has no pill");
    for (name, platform) in PLATFORMS {
        if platform == Platform::MacOS {
            continue;
        }
        let (background, text) = look(platform);
        assert!(background.is_some(), "{name}: the count is a filled pill");
        assert_ne!(
            text, mac_text,
            "{name}: the count is drawn on the pill's colour"
        );
    }
}

#[test]
fn sidebar_sections_share_one_selection() {
    let current = signal(Some("inbox"));
    let ui = mount(mail(current, false), Platform::MacOS, Caps::Full);
    let selected = |ui: &HeadlessUi| -> Vec<String> {
        ui.widgets
            .iter()
            .filter(|(id, w)| {
                w.chrome.a11y_selected
                    && !ui.is_hidden(**id)
                    && ui.core().polish_tag(**id)
                        == Some(crate::components::content::tags::LIST_ROW)
            })
            .filter_map(|(_, w)| w.a11y_label.clone())
            .collect()
    };
    assert_eq!(selected(&ui), vec!["Inbox".to_string()]);
    let mut ui = ui;
    current.set(Some("trash"));
    ui.flush();
    assert_eq!(selected(&ui), vec!["Trash".to_string()]);
}

#[test]
fn tabs_keep_each_tabs_content_and_present_by_idiom() {
    for (name, platform) in PLATFORMS {
        let current = signal(0u8);
        let app = App::new().window(Window::new("t", move || {
            Tabs::new(current)
                .tab(Tab::new(0, "General", || TextInput::new().test_id("draft")))
                .tab(Tab::new(1, "Advanced", || Text::new("advanced")))
                .into()
        }));
        let mut ui = mount(app, platform, Caps::Full);
        let draft = ui.find_by_test_id("draft").unwrap();
        ui.type_text(draft, "unsaved");
        current.set(1);
        ui.flush();
        assert!(ui.is_hidden(draft), "{name}");
        assert_eq!(visible(&ui, "advanced"), 1);
        current.set(0);
        ui.flush();
        assert_eq!(
            ui.find_by_test_id("draft"),
            Some(draft),
            "{name}: same widget"
        );
        assert_eq!(ui.widgets[&draft].text, "unsaved", "{name}");
        let bar = tagged(&ui, tags::TAB).len();
        match platform {
            Platform::MacOS => assert_eq!(bar, 0, "{name}: a segmented control"),
            _ => {
                assert_eq!(bar, 2, "{name}: a tab bar");
                ui.click_id(tagged(&ui, tags::TAB)[1]);
                assert_eq!(current.get(), 1);
            }
        }
    }
}

#[test]
fn an_untitled_sidebar_section_is_named_by_the_sidebar() {
    let current = signal(Some(1u8));
    let app = App::new().window(Window::new("t", move || {
        Sidebar::new(current)
            .label("Pages")
            .section(SidebarSection::untitled().item(SidebarItem::new(1, "One")))
            .section(SidebarSection::new("More").item(SidebarItem::new(2, "Two")))
            .into()
    }));
    let ui = mount(app, Platform::MacOS, Caps::Full);
    let lists: Vec<Option<String>> = tagged(&ui, crate::components::content::tags::LIST)
        .into_iter()
        .map(|id| ui.widgets[&id].a11y_label.clone())
        .collect();
    assert_eq!(
        lists,
        vec![Some("Pages".to_string()), Some("More".to_string())]
    );
}

#[test]
fn a_segmented_tab_strip_has_an_accessible_name() {
    use crate::theme::{ControlStyle, ThemeScope};
    for (label, want, style) in [
        (None, "Tabs", ControlStyle::Auto),
        (Some("Sections"), "Sections", ControlStyle::Auto),
        (None, "Tabs", ControlStyle::Themed),
    ] {
        let current = signal(0u8);
        let app = App::new().window(Window::new("t", move || {
            let mut tabs = Tabs::new(current)
                .style(crate::components::shell::TabsStyle::Segmented)
                .tab(Tab::new(0, "One", || Text::new("one")))
                .tab(Tab::new(1, "Two", || Text::new("two")));
            if let Some(label) = label {
                tabs = tabs.label(label);
            }
            ThemeScope::control_style(style, tabs).into()
        }));
        let ui = mount(app, Platform::MacOS, Caps::Full);
        assert!(
            ui.widgets
                .values()
                .any(|w| w.a11y_label.as_deref() == Some(want)),
            "{want} {style:?}\n{}",
            ui.a11y_tree()
        );
    }
}

#[test]
fn a_collapsed_sidebar_shown_over_the_content_closes_with_its_split() {
    let current = signal(Some("inbox"));
    let split_shown = signal(true);
    let app = App::new().window(
        Window::new("Mail", move || {
            Dyn::new(move || {
                if split_shown.get() {
                    NavigationSplit::new(
                        move || {
                            Sidebar::new(current).section(
                                SidebarSection::new("Mail")
                                    .item(SidebarItem::new("inbox", "Inbox")),
                            )
                        },
                        || Text::new("body"),
                    )
                    .into()
                } else {
                    Text::new("elsewhere").into()
                }
            })
            .into()
        })
        .size(500.0, 500.0),
    );
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    ui.click_id(tagged(&ui, tags::SIDEBAR_SHOW)[0]);
    assert_eq!(visible(&ui, "Inbox"), 1, "shown over the content");
    split_shown.set(false);
    ui.flush();
    assert_eq!(visible(&ui, "Inbox"), 0, "closed with the split");
    assert!(ui.has_text("elsewhere"));
}

#[test]
fn an_inspector_keeps_its_width_and_the_content_takes_the_rest() {
    use crate::theme::WidthRange;
    for caps in CAPS {
        let app = App::new().window(
            Window::new("Mail", move || {
                NavigationSplit::new(
                    move || {
                        Sidebar::new(signal(None::<u8>))
                            .section(SidebarSection::new("Mail").item(SidebarItem::new(1, "Inbox")))
                    },
                    || Text::new("document"),
                )
                .inspector(
                    Inspector::new(|| Text::new("details"))
                        .width(WidthRange::new(200.0, 220.0, 300.0)),
                )
                .into()
            })
            .size(1400.0, 600.0),
        );
        let mut ui = mount(app, Platform::MacOS, caps);
        let frame = |ui: &HeadlessUi, text: &str| {
            let id = ui
                .widgets
                .iter()
                .find(|(id, w)| w.text == text && !ui.is_hidden(**id))
                .map(|(id, _)| *id)
                .unwrap_or_else(|| panic!("{text} not shown"));
            ui.absolute_frame(id)
        };
        let details = frame(&ui, "details");
        assert!(
            (details.x - (1400.0 - 220.0)).abs() <= 1.0,
            "{caps:?}: the inspector is 220 wide at the trailing edge: {details:?}"
        );
        let document = frame(&ui, "document");
        assert!(
            details.x - document.x > 800.0,
            "{caps:?}: the content takes the rest"
        );

        ui.resize(W, 900.0, 600.0);
        assert_eq!(visible(&ui, "details"), 0, "{caps:?}");
        let document = frame(&ui, "document");
        assert!(document.x < 300.0, "{caps:?}: {document:?}");
    }
}

#[test]
fn a_collapsed_sidebar_over_the_content_keeps_the_settings_entry() {
    use crate::components::shell::{Settings, SettingsPane};
    let app = App::new()
        .settings(|| {
            Settings::new().pane(SettingsPane::new(
                "General",
                crate::protocol::Icon::Settings,
                || Text::new("general pane"),
            ))
        })
        .window(
            Window::new("Mail", move || {
                NavigationSplit::new(
                    move || {
                        Sidebar::new(signal(Some(1u8)))
                            .section(SidebarSection::new("Mail").item(SidebarItem::new(1, "Inbox")))
                    },
                    || Text::new("document"),
                )
                .into()
            })
            .size(480.0, 500.0),
        );
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    ui.click_id(tagged(&ui, tags::SIDEBAR_SHOW)[0]);
    assert_eq!(
        visible(&ui, "Settings"),
        1,
        "the entry is over the content too"
    );
    // Windows' entry is a pane row (R5-W14), chosen by the pointer.
    let entry = ui.find_by_test_id("sidebar.settings").expect("the entry");
    let f = ui.absolute_frame(entry);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down(W, x, y, crate::protocol::PointerButton::Primary);
    ui.pointer_up(W, x, y, crate::protocol::PointerButton::Primary);
    assert_eq!(visible(&ui, "general pane"), 1);
    assert_eq!(
        visible(&ui, "Inbox"),
        0,
        "opening settings hides the overlay"
    );
}

#[test]
fn sidebar_rows_have_test_ids_from_their_keys_or_their_own() {
    #[derive(Clone, PartialEq, Eq, Hash)]
    enum Page {
        Archive,
    }
    let words = signal(Some("inbox"));
    let numbers = signal(Some(3u8));
    let pages = signal(None::<Page>);
    let app = App::new().window(Window::new("t", move || {
        crate::view::Column::new()
            .child(
                Sidebar::new(words)
                    .section(SidebarSection::new("Mail").item(SidebarItem::new("inbox", "Inbox")))
                    .footer(SidebarItem::new("trash", "Trash").test_id("bin")),
            )
            .child(
                Sidebar::new(numbers)
                    .section(SidebarSection::untitled().item(SidebarItem::new(3u8, "Three"))),
            )
            .child(
                Sidebar::new(pages).section(
                    SidebarSection::untitled()
                        .item(SidebarItem::new(Page::Archive, "Archive").test_id("nav.archive")),
                ),
            )
            .into()
    }));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    for (id, title) in [
        ("nav.inbox", "Inbox"),
        ("bin", "Trash"),
        ("nav.3", "Three"),
        ("nav.archive", "Archive"),
    ] {
        let row = ui
            .find_by_test_id(id)
            .unwrap_or_else(|| panic!("no row with test id {id}"));
        assert_eq!(ui.widgets[&row].a11y_label.as_deref(), Some(title));
    }
    assert!(ui.find_by_test_id("nav.trash").is_none(), "its own id wins");
    // The test id is the row: clicking it chooses the destination.
    let archive = ui.find_by_test_id("nav.archive").expect("archive");
    let f = ui.absolute_frame(archive);
    let window = ui.window_of(archive);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let button = crate::protocol::PointerButton::Primary;
    ui.pointer_down(window, x, y, button);
    ui.pointer_up(window, x, y, button);
    assert!(pages.get() == Some(Page::Archive));
}

/// [`mail`] with a shell toolbar.
fn mail_with_toolbar(current: Signal<Option<&'static str>>) -> App {
    use crate::components::shell::{Command, CommandGroup, Commands, Toolbar, ToolbarItem};
    let mut app = mail(current, false).commands(|| {
        Commands::new().command(CommandGroup::File, Command::new("mail.new", "New Message"))
    });
    let window = app
        .windows
        .remove(0)
        .toolbar(|| Toolbar::new().item(ToolbarItem::command("mail.new")).into());
    app.window(window)
}

/// The coordinator (WS-11C3 capture): the control that shows a collapsed
/// sidebar is the toolbar's leading item with the sidebar symbol, not a
/// text button above the content.
#[test]
fn a_collapsed_sidebar_is_shown_from_the_toolbars_sidebar_item() {
    for (name, platform) in PLATFORMS {
        let current = signal(Some("inbox"));
        let mut ui = mount(mail_with_toolbar(current), platform, Caps::Full);
        assert!(
            ui.toolbar_item(W, "Show Sidebar").is_none(),
            "{name}: not while the sidebar is in its pane"
        );
        ui.resize(W, 500.0, 500.0);
        let item = ui
            .toolbar_item(W, "Show Sidebar")
            .unwrap_or_else(|| panic!("{name}: a toolbar item"))
            .clone();
        assert_eq!(item.icon, Some(Icon::Sidebar), "{name}");
        assert_eq!(item.placement, ToolbarPlacement::Navigation, "{name}");
        assert!(
            tagged(&ui, tags::SIDEBAR_SHOW).is_empty(),
            "{name}: nothing above the content"
        );
        ui.click_toolbar(W, item.id).unwrap();
        ui.flush();
        assert_eq!(visible(&ui, "Inbox"), 1, "{name}: shown over the content");
        current.set(Some("sent"));
        ui.flush();
        assert_eq!(visible(&ui, "Inbox"), 0, "{name}: and hidden by a choice");
        ui.resize(W, 1200.0, 500.0);
        assert!(
            ui.toolbar_item(W, "Show Sidebar").is_none(),
            "{name}: gone once widened"
        );
    }
}

/// Without a toolbar, the control above the content is the sidebar symbol,
/// named for assistive technology, rather than a text button.
#[test]
fn without_a_toolbar_the_sidebar_control_is_the_sidebar_symbol() {
    let mut ui = mount(mail(signal(None), false), Platform::MacOS, Caps::Full);
    ui.resize(W, 500.0, 500.0);
    let show = tagged(&ui, tags::SIDEBAR_SHOW)[0];
    let w = &ui.widgets[&show];
    assert_ne!(w.kind, WidgetKind::Button, "not a text button");
    assert_eq!(w.a11y_label.as_deref(), Some("Show Sidebar"));
    assert!(
        !ui.widgets.values().any(|w| w.text == "Show Sidebar"),
        "no visible title"
    );
}

/// Where the toolbar is composed, the sidebar item is in it too.
#[test]
fn a_composed_toolbar_has_the_sidebar_item_while_collapsed() {
    let current = signal(Some("inbox"));
    let mut ui = mount(
        mail_with_toolbar(current),
        Platform::Linux,
        Caps::NoToolbars,
    );
    let shows = |ui: &HeadlessUi| {
        ui.widgets
            .iter()
            .filter(|(id, w)| {
                !ui.is_hidden(**id)
                    && (w.text == "Show Sidebar" || w.a11y_label.as_deref() == Some("Show Sidebar"))
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
    };
    assert!(shows(&ui).is_empty());
    ui.resize(W, 500.0, 500.0);
    let found = shows(&ui);
    assert_eq!(found.len(), 1, "one control: the toolbar's");
    assert!(tagged(&ui, tags::SIDEBAR_SHOW).is_empty());
    // The sidebar symbol alone, named "Show Sidebar" (review of #57).
    assert!(!ui.has_text("Show Sidebar"), "no title shown");
    assert!(
        ui.widgets.values().any(|w| w.parent
            == crate::protocol::NativeParent::SurfaceContent(found[0])
            && w.kind == WidgetKind::Shape),
        "the sidebar symbol"
    );
    ui.click_id(found[0]);
    assert_eq!(visible(&ui, "Inbox"), 1, "shown over the content");
}

/// A folder sidebar: a context menu per folder, and a "New Folder" action
/// at its foot.
fn folders(current: Signal<Option<&'static str>>, log: Signal<Vec<String>>) -> App {
    use crate::view::{Button, Menu, MenuItem};
    App::new().window(
        Window::new("Notes", move || {
            Sidebar::new(current)
                .section(
                    SidebarSection::new("Folders")
                        .item(SidebarItem::new("notes", "Notes"))
                        .item(SidebarItem::new("ideas", "Ideas")),
                )
                .footer(SidebarItem::new("trash", "Trash"))
                .context_menu(move |key| {
                    Menu::new("").item(MenuItem::new("Rename", move || {
                        log.update(|l| l.push(format!("rename {key}")))
                    }))
                })
                .footer_action(
                    Button::new("New Folder")
                        .on_click(move || log.update(|l| l.push("new".into()))),
                )
                .into()
        })
        .size(300.0, 500.0),
    )
}

/// The row titled `title` in a sidebar.
fn sidebar_row(ui: &HeadlessUi, title: &str) -> crate::protocol::WidgetId {
    tagged(ui, crate::components::content::tags::LIST_ROW)
        .into_iter()
        .find(|id| ui.widgets[id].a11y_label.as_deref() == Some(title))
        .unwrap_or_else(|| panic!("no row {title}"))
}

#[test]
fn a_sidebar_items_context_menu_acts_on_it_and_keeps_the_destination() {
    for (name, platform) in PLATFORMS {
        let current = signal(Some("notes"));
        let log = signal(Vec::<String>::new());
        let mut ui = mount(folders(current, log), platform, Caps::Full);
        for (title, key) in [("Ideas", "ideas"), ("Trash", "trash")] {
            let row = sidebar_row(&ui, title);
            assert!(ui.request_context_menu(row, 1.0, 1.0), "{name}: a menu");
            ui.choose_context_menu_item(&["Rename"]).unwrap();
            assert_eq!(
                log.get().last().cloned(),
                Some(format!("rename {key}")),
                "{name}"
            );
            assert_eq!(
                current.get(),
                Some("notes"),
                "{name}: the destination stays"
            );
        }
    }
}

#[test]
fn a_sidebars_footer_action_sits_at_its_foot() {
    for (name, platform) in PLATFORMS {
        let log = signal(Vec::<String>::new());
        let mut ui = mount(folders(signal(Some("notes")), log), platform, Caps::Full);
        let actions = tagged(&ui, tags::SIDEBAR_ACTIONS);
        assert_eq!(actions.len(), 1, "{name}");
        let trash = ui.absolute_frame(sidebar_row(&ui, "Trash"));
        let row = ui.absolute_frame(actions[0]);
        assert!(
            row.y >= trash.y + trash.height,
            "{name}: after the footer items"
        );
        ui.click("New Folder");
        assert_eq!(log.get(), vec!["new".to_string()], "{name}");
    }
}

/// Review of #57 batch 2: two splits mounted in tabs share the window's
/// one Show Sidebar item. It belongs to the split shown: after switching
/// to tab B it shows B's sidebar, and back on A, A's; neither split's
/// release clears the other's.
#[test]
fn the_toolbars_sidebar_item_shows_the_current_tabs_split() {
    let current = signal(0u8);
    let app = App::new().window(
        Window::new("Notes", move || {
            Tabs::new(current)
                .tab(Tab::new(0, "A", || {
                    NavigationSplit::new(|| Text::new("A sidebar"), || Text::new("A detail"))
                }))
                .tab(Tab::new(1, "B", || {
                    NavigationSplit::new(|| Text::new("B sidebar"), || Text::new("B detail"))
                }))
                .into()
        })
        .size(1200.0, 500.0)
        .toolbar(|| crate::components::shell::Toolbar::new().into()),
    );
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    ui.resize(W, 500.0, 500.0);
    let open = |ui: &mut HeadlessUi| {
        let item = ui.toolbar_item(W, "Show Sidebar").expect("the item").id;
        ui.click_toolbar(W, item).unwrap();
        ui.flush();
        (visible(ui, "A sidebar"), visible(ui, "B sidebar"))
    };
    current.set(1);
    ui.flush();
    assert_eq!(open(&mut ui), (0, 1), "tab B's sidebar");
    current.set(0);
    ui.flush();
    assert_eq!(open(&mut ui), (1, 0), "tab A's sidebar");
    ui.resize(W, 1200.0, 500.0);
    assert!(
        ui.toolbar_item(W, "Show Sidebar").is_none(),
        "wide: no item"
    );
}

/// Review of #57 batch 2: while a collapsed sidebar's overlay is open its
/// rows exist twice (the hidden pane's and the overlay's); a destination's
/// test id finds the one on screen, and the hidden pane's only while the
/// overlay is closed.
#[test]
fn a_compact_sidebars_test_ids_find_the_rows_on_screen() {
    let mut ui = mount(
        mail(signal(Some("inbox")), false),
        Platform::MacOS,
        Caps::Full,
    );
    ui.resize(W, 500.0, 500.0);
    assert!(
        ui.find_by_test_id("nav.sent").is_some(),
        "the hidden pane's"
    );
    ui.click_id(tagged(&ui, tags::SIDEBAR_SHOW)[0]);
    let id = ui.find_by_test_id("nav.sent").unwrap();
    assert!(!ui.is_hidden(id), "the overlay's row");
    let f = ui.absolute_frame(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let button = crate::protocol::PointerButton::Primary;
    ui.pointer_down(W, x, y, button);
    ui.pointer_up(W, x, y, button);
    assert!(ui.has_text("Showing Some(\"sent\")"), "the row chose it");
}

/// A press on what is no row there stays in the sidebar, which one beside it
/// closes.
#[test]
fn a_press_in_a_compact_sidebar_beside_its_rows_leaves_it_open() {
    let mut ui = mount(
        mail(signal(Some("inbox")), false),
        Platform::MacOS,
        Caps::Full,
    );
    ui.resize(W, 500.0, 500.0);
    ui.click_id(tagged(&ui, tags::SIDEBAR_SHOW)[0]);
    let row = ui.find_by_test_id("nav.sent").unwrap();
    let f = ui.absolute_frame(row);
    let button = crate::protocol::PointerButton::Primary;
    for (x, open) in [(1.0, true), (495.0, false)] {
        // Below the rows, above the footer.
        ui.pointer_down(W, x, f.y + f.height + 60.0, button);
        ui.pointer_up(W, x, f.y + f.height + 60.0, button);
        let row = ui.find_by_test_id("nav.sent").unwrap();
        assert_eq!(!ui.is_hidden(row), open, "pressed at {x}");
    }
}

// ---------------------------------------------------------------------------
// A detail pane (WS-11C2 notes: folders, notes, the note)

fn notes(current: Signal<Option<&'static str>>, shown: Signal<bool>, toolbar: bool) -> App {
    use crate::components::shell::{Command, CommandGroup, Commands, Toolbar, ToolbarItem};
    let mut window = Window::new("Notes", move || {
        NavigationSplit::new(
            move || {
                Sidebar::new(current)
                    .label("Folders")
                    .section(SidebarSection::untitled().item(SidebarItem::new("all", "All Notes")))
            },
            || Text::new("Note list"),
        )
        .detail(|| {
            Column::new()
                .child(Text::new("Note title"))
                .child(TextInput::new().test_id("note.body"))
        })
        .detail_shown(shown)
        .content_width(crate::theme::WidthRange::new(200.0, 260.0, 400.0))
        .into()
    })
    .size(1200.0, 500.0);
    let mut app = App::new();
    if toolbar {
        app = app.commands(|| {
            Commands::new().command(CommandGroup::File, Command::new("note.new", "New Note"))
        });
        window = window.toolbar(|| Toolbar::new().item(ToolbarItem::command("note.new")).into());
    }
    app.window(window)
}

fn text_id(ui: &HeadlessUi, text: &str) -> crate::protocol::WidgetId {
    ui.widgets
        .iter()
        .find(|(_, w)| w.text == text)
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("{text}"))
}

/// Wide: three panes, the content at its width and the detail taking the
/// rest. Compact: the content and the detail stack, `detail_shown`
/// choosing, with Back above the detail; neither is rebuilt.
#[test]
fn a_detail_is_a_third_pane_and_stacks_behind_back_at_compact_width() {
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let shown = signal(false);
            let mut ui = mount(notes(signal(Some("all")), shown, false), platform, caps);
            let body = ui.find_by_test_id("note.body").unwrap();
            ui.type_text(body, "unsaved");
            let list = text_id(&ui, "Note list");
            assert_eq!(visible(&ui, "All Notes"), 1, "{name} {caps:?}");
            assert!(
                !ui.is_hidden(list) && !ui.is_hidden(body),
                "{name} {caps:?}"
            );
            let (lf, bf) = (ui.absolute_frame(list), ui.absolute_frame(body));
            assert!(lf.x + 150.0 < bf.x, "{name} {caps:?}: side by side");
            let title = ui.absolute_frame(text_id(&ui, "Note title"));
            assert!(
                title.width > 600.0,
                "{name} {caps:?}: the detail takes the rest: {title:?}"
            );
            assert!(tagged(&ui, tags::DETAIL_BACK).is_empty(), "{name} {caps:?}");

            ui.resize(W, 500.0, 500.0);
            assert!(!ui.is_hidden(list), "{name} {caps:?}: the stack's root");
            assert!(ui.is_hidden(body), "{name} {caps:?}");
            assert!(ui.absolute_frame(list).x < 50.0, "{name} {caps:?}");
            assert_eq!(tagged(&ui, tags::SIDEBAR_SHOW).len(), 1, "{name} {caps:?}");

            shown.set(true);
            ui.flush();
            assert!(ui.is_hidden(list), "{name} {caps:?}");
            assert!(!ui.is_hidden(body), "{name} {caps:?}");
            let title = ui.absolute_frame(text_id(&ui, "Note title"));
            assert!(
                title.x < 50.0 && title.width > 400.0,
                "{name} {caps:?}: {title:?}"
            );
            assert!(
                tagged(&ui, tags::SIDEBAR_SHOW).is_empty(),
                "{name} {caps:?}: the sidebar is shown from the root"
            );
            let back = tagged(&ui, tags::DETAIL_BACK);
            assert_eq!(back.len(), 1, "{name} {caps:?}");
            assert_eq!(ui.widgets[&back[0]].a11y_label.as_deref(), Some("Back"));
            assert_eq!(ui.widgets[&body].text, "unsaved", "{name} {caps:?}");

            ui.click_id(back[0]);
            assert!(!shown.get(), "{name} {caps:?}: Back clears it");
            assert!(!ui.is_hidden(list) && ui.is_hidden(body), "{name} {caps:?}");

            shown.set(true);
            ui.resize(W, 1200.0, 500.0);
            assert!(
                !ui.is_hidden(list) && !ui.is_hidden(body),
                "{name} {caps:?}"
            );
            assert!(tagged(&ui, tags::DETAIL_BACK).is_empty(), "{name} {caps:?}");
            assert_eq!(
                ui.find_by_test_id("note.body"),
                Some(body),
                "{name} {caps:?}"
            );
            assert_eq!(ui.widgets[&body].text, "unsaved", "{name} {caps:?}");
        }
    }
}

/// The toolbar's Show Sidebar item belongs to the stack's root: it goes
/// while the detail is stacked over the content and comes back with Back.
#[test]
fn a_stacked_detail_releases_the_toolbars_sidebar_item() {
    for (name, platform) in PLATFORMS {
        let shown = signal(false);
        let mut ui = mount(
            notes(signal(Some("all")), shown, true),
            platform,
            Caps::Full,
        );
        ui.resize(W, 500.0, 500.0);
        assert!(ui.toolbar_item(W, "Show Sidebar").is_some(), "{name}");
        shown.set(true);
        ui.flush();
        assert!(ui.toolbar_item(W, "Show Sidebar").is_none(), "{name}");
        ui.click_id(tagged(&ui, tags::DETAIL_BACK)[0]);
        assert!(ui.toolbar_item(W, "Show Sidebar").is_some(), "{name}");
    }
}

/// A navigation split in a fixed-height block of a scrolling page (the
/// gallery's Navigation page): the content after the block starts below
/// it. The split holds scroll views, which relax the minimum height of
/// their ancestors so they can shrink to a window; the page's columns are
/// in a scroll view's content, which has no height to shrink to, so they
/// keep theirs. Relaxed, the page's stack shrank below the 220pt block and
/// the next heading overlapped it (headless: "Below" at 137, not 239).
#[test]
fn a_split_in_a_fixed_height_block_of_a_scrolling_page_keeps_its_block() {
    use crate::components::VStack;
    use crate::view::{Column, Scroll};
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let current = signal(Some("inbox"));
            let app = App::new().window(
                Window::new("Gallery", move || {
                    Scroll::new(
                        Column::new().child(
                            VStack::new()
                                .child(Text::new("Above"))
                                .child(Column::new().height(220.0).child(NavigationSplit::new(
                                    move || {
                                        Sidebar::new(current).section(
                                            SidebarSection::new("Mail")
                                                .item(SidebarItem::new("inbox", "Inbox")),
                                        )
                                    },
                                    || Text::new("body"),
                                )))
                                .child(Text::new("Below"))
                                .child(Column::new().height(900.0)),
                        ),
                    )
                    .into()
                })
                .size(600.0, 400.0),
            );
            let ui = mount(app, platform, caps);
            let frame = |t: &str| ui.absolute_frame(ui.find_by_text(t).expect(t));
            let (above, below) = (frame("Above"), frame("Below"));
            assert!(
                below.y >= above.y + above.height + 220.0,
                "{name} {caps:?}: \"Below\" at {} overlaps the 220pt block under \"Above\" ({above:?})",
                below.y
            );
        }
    }
}

/// A scroll view in another scroll view's content keeps the height of its
/// content: nothing above it is bounded, so nothing is relaxed to let it
/// shrink, and the text after it starts below it.
#[test]
fn a_scroll_view_in_a_scroll_views_content_keeps_its_height() {
    use crate::view::{Column, Scroll};
    for (name, platform) in PLATFORMS {
        let app = App::new().window(
            Window::new("Nested", move || {
                Scroll::new(
                    Column::new()
                        .child(Text::new("Top"))
                        .child(
                            Column::new().child(Scroll::new(
                                Column::new()
                                    .child(Column::new().height(150.0))
                                    .child(Text::new("Inner end")),
                            )),
                        )
                        .child(Text::new("After"))
                        .child(Column::new().height(900.0)),
                )
                .into()
            })
            .size(400.0, 300.0),
        );
        let ui = mount(app, platform, Caps::Full);
        let frame = |t: &str| ui.absolute_frame(ui.find_by_text(t).expect(t));
        let (inner_end, after) = (frame("Inner end"), frame("After"));
        assert!(
            after.y >= inner_end.y + inner_end.height,
            "{name}: \"After\" at {} overlaps the inner scroll view's content ending at {}",
            after.y,
            inner_end.y + inner_end.height
        );
    }
}

/// The controls that show a collapsed sidebar are at least the idiom's
/// minimum hit target (32 on Windows, 34 on GNOME), whether composed into
/// the toolbar or above the content: the 20-point symbol alone failed the
/// notes app's polish on Windows and GNOME.
#[test]
fn the_sidebar_controls_meet_the_idioms_hit_target() {
    for (name, platform) in PLATFORMS {
        let target = super::theme(platform).layout.min_hit_target;
        let check = |ui: &HeadlessUi, what: &str| {
            let found: Vec<_> = ui
                .widgets
                .iter()
                .filter(|(id, w)| {
                    !ui.is_hidden(**id) && w.a11y_label.as_deref() == Some("Show Sidebar")
                })
                .map(|(id, _)| *id)
                .collect();
            assert_eq!(found.len(), 1, "{name} {what}");
            let f = ui.absolute_frame(found[0]);
            assert!(
                f.width >= target && f.height >= target,
                "{name} {what}: {}x{} below {target}",
                f.width,
                f.height
            );
        };
        let mut ui = mount(mail(signal(None), false), platform, Caps::Full);
        ui.resize(W, 500.0, 500.0);
        check(&ui, "above the content");
        let mut ui = mount(
            mail_with_toolbar(signal(Some("inbox"))),
            platform,
            Caps::NoToolbars,
        );
        ui.resize(W, 500.0, 500.0);
        check(&ui, "in the composed toolbar");
        // A compact detail's Back too.
        let shown = signal(true);
        let mut ui = mount(
            notes(signal(Some("all")), shown, false),
            platform,
            Caps::Full,
        );
        ui.resize(W, 500.0, 500.0);
        let back = tagged(&ui, tags::DETAIL_BACK);
        assert_eq!(back.len(), 1, "{name}");
        let f = ui.absolute_frame(back[0]);
        assert!(
            f.width >= target && f.height >= target,
            "{name} Back: {}x{} below {target}",
            f.width,
            f.height
        );
    }
}

/// A macOS sidebar's plain count on the selected row takes the row's label
/// colour: secondary text on the selection fill read at 3.95:1 in dark
/// mode (the notes app's polish). Off the selection it is secondary again.
#[test]
fn a_plain_count_on_the_selected_row_reads_in_the_label_colour() {
    let current = signal(Some("inbox"));
    let mut ui = mount(mail(current, false), Platform::MacOS, Caps::Full);
    let colour = |ui: &HeadlessUi, text: &str| {
        let id = ui
            .widgets
            .iter()
            .find(|(id, w)| w.text == text && !ui.is_hidden(**id))
            .map(|(id, _)| *id)
            .unwrap_or_else(|| panic!("no {text}"));
        ui.widgets[&id].text_color
    };
    assert_eq!(colour(&ui, "3"), colour(&ui, "Inbox"), "selected");
    current.set(Some("sent"));
    ui.flush();
    assert_ne!(colour(&ui, "3"), colour(&ui, "Inbox"), "not selected");
}

/// On a selected macOS sidebar row, a kit's count takes the colour solved on
/// the fill the row draws: the selected label on the accent while the list
/// has focus, the label on the pressed wash while it has not. A preset's
/// does the same: its label on its own accent fill was 3.6:1 in light and
/// the reverse of the title beside it (W6-BF).
#[test]
fn a_selected_rows_count_reads_on_its_fill_in_a_kit() {
    use crate::components::content::tags::{LIST, LIST_ROW};
    use crate::protocol::{Appearance, ColorValue, Rgba};
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    use crate::theme::kit::DesignKit;
    use crate::theme::{ColorToken, Contrast, Theme};
    // The count's colour and the row's fill, unfocused then focused.
    let looks = |theme: Theme, appearance| {
        let app = mail(signal(Some("inbox")), false).theme(theme);
        let mut ui = mount_themed(app, Platform::MacOS, Caps::Full);
        ui.set_appearance(appearance);
        ui.flush();
        let look = |ui: &HeadlessUi| {
            let count = ui.find_by_text("3").expect("the count");
            let row = tagged(ui, LIST_ROW)
                .into_iter()
                .find(|id| ui.widgets[id].chrome.a11y_selected)
                .expect("the selected row");
            (
                ui.widgets[&count].text_color.expect("a colour"),
                ui.widgets[&row].background.expect("a fill"),
            )
        };
        let unfocused = look(&ui);
        let list = tagged(&ui, LIST)[0];
        ui.focus(list);
        ui.flush();
        (unfocused, look(&ui))
    };
    for kit in [
        DesignKit::aluminium(),
        DesignKit::fluent(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
    ] {
        for (contrast, min) in [(Contrast::Standard, 4.5), (Contrast::High, 7.0)] {
            let theme = kit.clone().contrast(contrast).build_for(Platform::MacOS);
            for appearance in [Appearance::Light, Appearance::Dark] {
                let color = |token| -> Rgba {
                    match theme.resolve(token, appearance) {
                        ColorValue::Rgba(c) => c,
                        other => panic!("{other:?}"),
                    }
                };
                let (unfocused, focused) = looks(theme.clone(), appearance);
                assert_eq!(focused.1, color(ColorToken::SelectedBackground));
                assert_eq!(focused.0, color(ColorToken::SelectedLabel));
                assert_eq!(unfocused.0, color(ColorToken::Label));
                for (text, fill) in [unfocused, focused] {
                    let fill = composite(fill, color(ColorToken::SidebarBackground));
                    let ratio = contrast_ratio(text, fill);
                    assert!(
                        ratio >= min,
                        "{} {contrast:?} {appearance:?}: {ratio:.2}:1",
                        kit.name
                    );
                }
            }
        }
    }
    let preset = Theme::macos().with_color(ColorToken::Label, Rgba::rgb(1, 2, 3));
    let (unfocused, focused) = looks(preset, Appearance::Light);
    assert_eq!(unfocused.0, Rgba::rgb(1, 2, 3));
    let on_accent = Theme::macos().resolve(ColorToken::SelectedLabel, Appearance::Light);
    assert_eq!(focused.0, on_accent.placeholder_rgba());
    assert!(contrast_ratio(focused.0, focused.1) >= 4.5, "{focused:?}");
}

/// Each pane's content can read the width it is shown at, which is the
/// width it is laid out at: beside the sidebar, after the divider moves,
/// in a narrower window, and while a pane is hidden.
#[test]
fn a_pane_knows_the_width_it_is_shown_at() {
    use crate::components::shell::use_pane_width;
    use crate::reactive::Memo;
    // A view as wide as its pane, saying how wide that is meant to be.
    fn pane(id: &'static str, slot: Signal<Option<Memo<f32>>>) -> Column {
        slot.set(Some(use_pane_width()));
        Column::new()
            .grow()
            .child(TextInput::new().width_percent(100.0).test_id(id))
    }
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            for detail in [false, true] {
                let current = signal(Some("inbox"));
                let shown = signal(false);
                let slots: [Signal<Option<Memo<f32>>>; 4] = std::array::from_fn(|_| signal(None));
                let ids = ["sidebar", "content", "detail", "inspector"];
                let app = App::new().window(
                    Window::new("Panes", move || {
                        let _ = current;
                        let mut split = NavigationSplit::new(
                            move || pane(ids[0], slots[0]),
                            move || pane(ids[1], slots[1]),
                        )
                        .inspector(Inspector::new(move || pane(ids[3], slots[3])));
                        if detail {
                            split = split
                                .detail(move || pane(ids[2], slots[2]))
                                .detail_shown(shown);
                        }
                        split.into()
                    })
                    .size(1400.0, 500.0),
                );
                let mut ui = mount(app, platform, caps);
                let check = |ui: &HeadlessUi, when: &str| {
                    for (i, id) in ids.into_iter().enumerate() {
                        let Some(width) = slots[i].get() else {
                            assert!(!detail && i == 2, "{id} was built");
                            continue;
                        };
                        let widget = ui.find_by_test_id(id).expect(id);
                        let want = match ui.is_hidden(widget) {
                            true => 0.0,
                            false => ui.absolute_frame(widget).width,
                        };
                        assert!(
                            (width.get() - want).abs() <= 1.0,
                            "{name} {caps:?} detail {detail} {when}: {id} reads {}, is {want}",
                            width.get()
                        );
                    }
                };
                check(&ui, "at open");
                if caps != Caps::NoToolbarsOrSplits {
                    let split = ui.only(WidgetKind::SplitView);
                    ui.drag_divider(split, 0, 300.0).unwrap();
                    check(&ui, "after a drag");
                }
                // The inspector hides, then the sidebar.
                ui.resize(W, 900.0, 500.0);
                check(&ui, "at a medium width");
                ui.resize(W, 500.0, 500.0);
                check(&ui, "at compact width");
                shown.set(true);
                ui.flush();
                check(&ui, "with the detail over the content");
                ui.resize(W, 1400.0, 500.0);
                check(&ui, "wide again");
            }
        }
    }
}

/// Outside a split it is the window's width, and a split inside a pane
/// shares that pane's.
#[test]
fn a_pane_width_is_of_the_innermost_split() {
    use crate::components::shell::use_pane_width;
    let read = signal(None);
    let app = App::new().window(
        Window::new("Nested", move || {
            let window = use_pane_width();
            assert_eq!(window.get(), 1400.0);
            NavigationSplit::new(
                || Text::new("outer"),
                move || {
                    NavigationSplit::new(
                        || Text::new("inner"),
                        move || {
                            read.set(Some(use_pane_width()));
                            TextInput::new().width_percent(100.0)
                        },
                    )
                },
            )
            .into()
        })
        .size(1400.0, 500.0),
    );
    let ui = mount(app, Platform::Windows, Caps::Full);
    let field = ui.absolute_frame(ui.only(WidgetKind::TextInput));
    assert_eq!(read.get().expect("built").get(), field.width);
}

/// Content that keeps its pane wider than its ideal: what the panes read
/// is what layout gave them, not the ideal widths.
#[test]
fn a_pane_kept_wide_by_its_content_knows_it() {
    use crate::components::shell::use_pane_width;
    for (name, platform) in PLATFORMS {
        for caps in CAPS {
            let read = [signal(None), signal(None)];
            let app = App::new().window(
                Window::new("t", move || {
                    NavigationSplit::new(
                        || Text::new("sidebar"),
                        move || {
                            read[0].set(Some(use_pane_width()));
                            TextInput::new().width_percent(100.0).test_id("list")
                        },
                    )
                    .detail(move || {
                        read[1].set(Some(use_pane_width()));
                        Column::new()
                            .min_width(400.0)
                            .child(TextInput::new().width_percent(100.0).test_id("detail"))
                    })
                    .into()
                })
                .size(800.0, 500.0),
            );
            let mut ui = mount(app, platform, caps);
            for width in [800.0, 760.0, 1200.0] {
                ui.resize(W, width, 500.0);
                for (read, id) in read.iter().zip(["list", "detail"]) {
                    let shown = ui.absolute_frame(ui.find_by_test_id(id).expect(id)).width;
                    let read = read.get().expect("built").get();
                    assert!(
                        (read - shown).abs() <= 1.0,
                        "{name} {caps:?} at {width}: {id} reads {read}, is {shown}"
                    );
                }
            }
        }
    }
}

/// The sidebar shown over the content at compact width is its own pane.
#[test]
fn a_sidebar_over_the_content_knows_its_own_width() {
    use crate::components::shell::use_pane_width;
    // Beside room to spare, and in a window narrower than the panel, which
    // is then narrower than it asks to be.
    for ((name, platform), window) in PLATFORMS.into_iter().flat_map(|p| [(p, 500.0), (p, 150.0)]) {
        let read = signal(None);
        let app = App::new().window(
            Window::new("t", move || {
                NavigationSplit::new(
                    move || {
                        read.set(Some(use_pane_width()));
                        TextInput::new().width_percent(100.0).test_id("sidebar")
                    },
                    || Text::new("content"),
                )
                .into()
            })
            .size(window, 500.0),
        );
        let mut ui = mount(app, platform, Caps::NoToolbarsOrSplits);
        ui.click_id(tagged(&ui, tags::SIDEBAR_SHOW)[0]);
        let shown = ui
            .widgets
            .iter()
            .filter(|(id, w)| w.kind == WidgetKind::TextInput && !ui.is_hidden(**id))
            .map(|(id, _)| ui.absolute_frame(*id).width)
            .next()
            .expect("the sidebar is shown");
        let read = read.get().expect("built").get();
        assert!(
            (read - shown).abs() <= 1.0,
            "{name} in {window}: {read}, is {shown}"
        );
        assert!(read <= window, "{name} in {window}: {read}");
    }
}

/// What reads a pane's width is settled in the batch that changes it: one
/// call leaves the view that fits, and a second has nothing to add.
#[test]
fn a_pane_width_settles_in_the_batch_that_changes_it() {
    use crate::components::shell::use_pane_width;
    let builds = signal(0u32);
    let app = App::new().window(
        Window::new("t", move || {
            NavigationSplit::new(
                || Text::new("sidebar"),
                move || {
                    let width = use_pane_width();
                    Dyn::new(move || {
                        builds.set_untracked(builds.get_untracked() + 1);
                        match width.get() < 700.0 {
                            true => Text::new("narrow").into(),
                            false => Text::new("wide").into(),
                        }
                    })
                },
            )
            .into()
        })
        .size(1000.0, 500.0),
    );
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    assert!(ui.has_text("wide"));
    let split = ui.only(WidgetKind::SplitView);
    ui.drag_divider(split, 0, 320.0).unwrap();
    assert!(ui.has_text("narrow"), "after the drag");
    let before = builds.get_untracked();
    ui.flush();
    assert_eq!(builds.get_untracked(), before, "nothing was left to settle");
}

/// Phase 5b-7: only settled frames leave the core. A resize lays the pane
/// out at the new width, the content reads it and changes, and the pane is
/// laid out again; the frames of the first pass are not the batch's. Each
/// widget gets at most one frame, its settled one.
#[test]
fn a_batch_that_settles_a_pane_width_sends_each_widget_its_settled_frame_only() {
    use crate::components::shell::use_pane_width;
    use crate::protocol::{Event, Mutation, Rect, WidgetId};
    use crate::view::{Row, Surface};
    let app = App::new().window(
        Window::new("t", move || {
            NavigationSplit::new(
                || Text::new("sidebar"),
                move || {
                    let width = use_pane_width();
                    Dyn::new(move || {
                        // Narrow panes give the side column less.
                        let side = if width.get() < 700.0 { 100.0 } else { 300.0 };
                        Row::new()
                            .child(Column::new().min_width(side).child(Text::new("side")))
                            .child(Surface::new().grow().test_id("probe"))
                            .into()
                    })
                },
            )
            .into()
        })
        .size(1100.0, 500.0),
    );
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    let probe = ui.find_by_test_id("probe").expect("probe");
    let batch = ui.core().handle_event(Event::WindowResized {
        window: WindowId(1),
        width: 800.0,
        height: 500.0,
    });
    let mut frames: std::collections::HashMap<WidgetId, Vec<Rect>> = Default::default();
    for m in &batch {
        if let Mutation::SetFrame { id, frame } = m {
            frames.entry(*id).or_default().push(*frame);
        }
    }
    ui.apply_mutations(batch);
    let probe = ui.find_by_test_id("probe").unwrap_or(probe);
    let twice: Vec<_> = frames.iter().filter(|(_, f)| f.len() > 1).collect();
    assert!(twice.is_empty(), "widgets framed more than once: {twice:?}");
    assert_eq!(
        frames.get(&probe).and_then(|f| f.last()),
        Some(&ui.widgets[&probe].frame),
        "the probe's one frame is its settled one"
    );
    // Nothing left: the next flush sends no frame.
    let again = ui.core().flush();
    assert!(!again.iter().any(|m| matches!(m, Mutation::SetFrame { .. })));
}

/// Content that changes its own pane's width by what it reads never
/// settles: the core lays it out a bounded number of times and stops, and
/// later calls that change nothing do not start again.
#[test]
fn a_pane_whose_content_changes_its_width_does_not_loop() {
    use crate::components::shell::use_pane_width;
    let reads = signal(0u32);
    let app = App::new().window(
        Window::new("t", move || {
            NavigationSplit::new(|| Text::new("sidebar"), || Text::new("list"))
                .detail(move || {
                    let width = use_pane_width();
                    Dyn::new(move || {
                        reads.set_untracked(reads.get_untracked() + 1);
                        // Wide asks for less, narrow for more.
                        let min = if width.get() > 450.0 { 100.0 } else { 500.0 };
                        Column::new()
                            .min_width(min)
                            .child(Text::new("detail"))
                            .into()
                    })
                })
                .into()
        })
        .size(800.0, 500.0),
    );
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    let after_mount = reads.get_untracked();
    assert!((3..=8).contains(&after_mount), "{after_mount} builds");
    for _ in 0..3 {
        ui.flush();
    }
    assert_eq!(
        reads.get_untracked(),
        after_mount,
        "an idle core stays idle"
    );
}

/// A tab bar is a named choice of one: a radio group of radio buttons, as
/// the segmented strip is, rather than buttons that do not say they are
/// alternatives.
#[test]
fn a_tab_bar_is_a_named_group_of_options() {
    use crate::protocol::AccessibilityRole;
    for (name, platform) in PLATFORMS {
        let current = signal(0u8);
        let app = App::new().window(Window::new("t", move || {
            Tabs::new(current)
                .style(crate::components::shell::TabsStyle::Bar)
                .label("Sections")
                .tab(Tab::new(0, "One", || Text::new("one")))
                .tab(Tab::new(1, "Two", || Text::new("two")))
                .into()
        }));
        let mut ui = mount(app, platform, Caps::Full);
        let tabs = tagged(&ui, tags::TAB);
        assert_eq!(tabs.len(), 2, "{name}");
        for (i, &tab) in tabs.iter().enumerate() {
            let widget = ui.widget(tab);
            assert_eq!(
                widget.a11y_role,
                Some(AccessibilityRole::RadioButton),
                "{name}"
            );
            assert!(widget.focusable, "{name}: the keyboard reaches it");
            assert_eq!(widget.chrome.a11y_selected, i == 0, "{name}");
        }
        let group = ui
            .widgets
            .iter()
            .find(|(_, w)| w.a11y_label.as_deref() == Some("Sections"))
            .map(|(id, _)| *id)
            .unwrap_or_else(|| panic!("{name}: the strip is named"));
        assert_eq!(
            ui.widget(group).a11y_role,
            Some(AccessibilityRole::RadioGroup),
            "{name}"
        );
        ui.click_id(tabs[1]);
        assert_eq!(current.get(), 1, "{name}");
        assert!(ui.widget(tabs[1]).chrome.a11y_selected, "{name}");
    }
}

/// R5-W5: Windows' navigation pane keeps the accent pill on its selected
/// item while the pane has no focus (it seldom has), and starts a section
/// header at the items' icon edge.
#[test]
fn the_windows_pane_marks_its_selection_and_aligns_its_headers() {
    use crate::components::content::tags as content;
    use crate::theme::ColorToken as T;
    let current = signal(Some("inbox"));
    let theme = crate::theme::Theme::fluent()
        .with_color(T::Accent, crate::protocol::Rgba::rgb(1, 2, 3))
        .with_layout(crate::theme::LayoutMetrics::for_platform(Platform::Windows))
        .with_idiom(crate::theme::Idiom::for_platform(Platform::Windows));
    let mut ui = mount_themed(
        mail(current, false).theme(theme),
        Platform::Windows,
        Caps::Full,
    );
    ui.flush();
    let rows = tagged(&ui, content::LIST_ROW);
    let pills = tagged(&ui, content::ROW_INDICATOR);
    assert_eq!(pills.len(), rows.len());
    let inbox = rows
        .iter()
        .copied()
        .find(|r| ui.widgets[r].a11y_label.as_deref() == Some("Inbox"))
        .expect("the Inbox row");
    let f = ui.absolute_frame(inbox);
    let pill = pills
        .iter()
        .copied()
        .find(|p| {
            let p = ui.absolute_frame(*p);
            p.y >= f.y && p.y < f.y + f.height
        })
        .expect("Inbox's pill");
    assert_eq!(
        ui.widgets[&pill].background,
        Some(crate::protocol::Rgba::rgb(1, 2, 3)),
        "the accent, without the focus"
    );
    // The header's text starts where the rows' icons (or, without one,
    // their titles' insets) start.
    let header = tagged(&ui, tags::SIDEBAR_HEADER)[0];
    let header_x = ui.absolute_frame(header).x;
    let title = ui
        .widgets
        .iter()
        .find(|(id, w)| w.kind == WidgetKind::Label && w.text == "Inbox" && !ui.is_hidden(**id))
        .map(|(id, _)| *id)
        .expect("the Inbox title");
    let title_x = ui.absolute_frame(title).x;
    assert_eq!(
        header_x, title_x,
        "header at the rows' leading content edge"
    );
}

/// The header stays where it was on the other platforms.
#[test]
fn other_panes_keep_their_header_inset() {
    for platform in [Platform::MacOS, Platform::Linux] {
        let current = signal(Some("inbox"));
        let ui = mount(mail(current, false), platform, Caps::Full);
        let header = tagged(&ui, tags::SIDEBAR_HEADER)[0];
        assert_eq!(ui.absolute_frame(header).x, 4.0, "{platform:?}");
    }
}

/// R5-W14: Fluent's tab bar is a selector bar: no tile behind the current
/// tab, an accent underline under it, and none under the others.
#[test]
fn fluent_tabs_underline_the_current_tab() {
    use crate::theme::ColorToken as T;
    let accent = crate::protocol::Rgba::rgb(1, 2, 3);
    let theme = crate::theme::Theme::fluent()
        .with_color(T::Accent, accent)
        .with_layout(crate::theme::LayoutMetrics::for_platform(Platform::Windows))
        .with_idiom(crate::theme::Idiom::for_platform(Platform::Windows));
    let current = signal(0u8);
    let app = App::new().window(Window::new("t", move || {
        Tabs::new(current)
            .style(crate::components::shell::TabsStyle::Bar)
            .tab(Tab::new(0, "One", || Text::new("one")))
            .tab(Tab::new(1, "Two", || Text::new("two")))
            .into()
    }));
    let mut ui = mount_themed(app.theme(theme), Platform::Windows, Caps::Full);
    let lines = |ui: &HeadlessUi| -> Vec<Option<crate::protocol::Rgba>> {
        tagged(ui, tags::TAB_INDICATOR)
            .into_iter()
            .map(|id| ui.widgets[&id].background.filter(|c| c.a > 0))
            .collect()
    };
    assert_eq!(lines(&ui), [Some(accent), None]);
    let tabs = tagged(&ui, tags::TAB);
    for &tab in &tabs {
        assert!(
            ui.widgets[&tab].background.is_none_or(|c| c.a == 0),
            "no tile"
        );
        let line = tagged(&ui, tags::TAB_INDICATOR)[0];
        let (t, l) = (ui.absolute_frame(tab), ui.absolute_frame(line));
        assert!(l.height > 0.0 && l.width < t.width, "a short line: {l:?}");
    }
    ui.click_id(tabs[1]);
    assert_eq!(lines(&ui), [None, Some(accent)]);
}

/// Other presets keep their tab bar without an underline.
#[test]
fn other_tab_bars_have_no_underline() {
    for (name, platform) in PLATFORMS {
        let current = signal(0u8);
        let app = App::new().window(Window::new("t", move || {
            Tabs::new(current)
                .style(crate::components::shell::TabsStyle::Bar)
                .tab(Tab::new(0, "One", || Text::new("one")))
                .tab(Tab::new(1, "Two", || Text::new("two")))
                .into()
        }));
        let ui = mount(app, platform, Caps::Full);
        assert!(tagged(&ui, tags::TAB_INDICATOR).is_empty(), "{name}");
    }
}

/// A split with an inspector nested in the content pane of another whose
/// sidebar is `outer` wide, in a window `width` wide (above the
/// inspector's 1000-point threshold).
fn nested_inspector(width: f32, outer: f32) -> App {
    use crate::components::shell::Inspector;
    App::new().window(
        Window::new("Nested", move || {
            NavigationSplit::new(
                || Text::new("outer"),
                move || {
                    NavigationSplit::new(
                        || Text::new("inner"),
                        || TextInput::new().width_percent(100.0).test_id("content"),
                    )
                    .inspector(Inspector::new(|| {
                        Text::new("inspector").test_id("inspector")
                    }))
                },
            )
            .sidebar_width(crate::theme::WidthRange::new(outer, outer, outer))
            .into()
        })
        .size(width, 500.0),
    )
}

/// R5-W13: where a split is too narrow for its sidebar, content and
/// inspector, the inspector hides, deciding on the width the split's panes
/// are actually given, so nothing passes the window's far edge: a shown
/// inspector ends inside the window and the content beside it keeps 240
/// points; with no room even for the content, it yields rather than
/// overflowing (review round 1, finding 1).
#[test]
fn a_nested_inspector_hides_before_the_content_is_cut() {
    for (name, platform) in PLATFORMS {
        let frame = |ui: &HeadlessUi, id: &str| ui.absolute_frame(ui.find_by_test_id(id).unwrap());
        let check = |window: f32, outer: f32| {
            let ui = mount(nested_inspector(window, outer), platform, Caps::Full);
            let what = format!("{name}, window {window}, outer sidebar {outer}");
            let content = frame(&ui, "content");
            assert!(
                content.x + content.width <= window + 0.5,
                "{what}: the content ends at {}",
                content.x + content.width
            );
            let shown = visible(&ui, "inspector") == 1;
            if shown {
                let inspector = frame(&ui, "inspector");
                assert!(
                    inspector.x + inspector.width <= window + 0.5,
                    "{what}: the inspector ends at {}",
                    inspector.x + inspector.width
                );
                assert!(content.width >= 240.0, "{what}: {}", content.width);
            }
            shown
        };
        // 599 points beside the outer sidebar: no room for an inspector.
        assert!(!check(1100.0, 500.0), "{name}: hidden");
        // The review's fixture: 779 points beside the outer sidebar.
        check(1100.0, 320.0);
        // Wide enough for all three at their ideal widths.
        assert!(check(2400.0, 320.0), "{name}: room for it");
        // Every width in between keeps the far edge.
        for window in (700..2400).step_by(50) {
            check(window as f32, 320.0);
        }
        // No room even for the content: it yields.
        check(200.0, 320.0);
    }
}

/// R5-W13: without native split views (Win32) a divider line stands
/// between the sidebar and the content, as the native divider does; a
/// collapsed sidebar takes it away.
#[test]
fn a_drawn_split_has_a_divider_between_its_panes() {
    let dividers = |ui: &HeadlessUi| -> Vec<crate::protocol::WidgetId> {
        ui.widgets
            .iter()
            .filter(|(id, w)| w.kind == WidgetKind::Divider && !ui.is_hidden(**id))
            .map(|(id, _)| *id)
            .collect()
    };
    let app = |width: f32| {
        App::new().window(
            Window::new("t", move || {
                NavigationSplit::new(|| Text::new("sidebar"), || Text::new("content")).into()
            })
            .size(width, 500.0),
        )
    };
    let ui = mount(app(900.0), Platform::Windows, Caps::NoToolbarsOrSplits);
    let lines = dividers(&ui);
    assert_eq!(lines.len(), 1, "one divider");
    let line = ui.absolute_frame(lines[0]);
    let sidebar = ui.absolute_frame(ui.find_by_text("sidebar").unwrap());
    let content = ui.absolute_frame(ui.find_by_text("content").unwrap());
    assert!(sidebar.x < line.x && line.x < content.x, "{line:?}");
    assert!(line.height > 400.0, "the pane's height: {line:?}");
    // A native split draws its own.
    let ui = mount(app(900.0), Platform::Windows, Caps::Full);
    assert!(dividers(&ui).is_empty());
    // Collapsed: no pane before the content, no divider.
    let ui = mount(app(500.0), Platform::Windows, Caps::NoToolbarsOrSplits);
    assert!(dividers(&ui).is_empty());
}

/// A drawn split puts a divider between every two panes that show, also
/// around a collapsed pane between them (review round 1: with the middle
/// of three collapsed, the outer two touched).
#[test]
fn a_drawn_divider_stands_between_the_panes_around_a_collapsed_one() {
    use crate::view::{Pane, SplitView};
    let app = App::new().window(
        Window::new("t", || {
            SplitView::new()
                .pane(Pane::new(Text::new("one")).size(200.0))
                .pane(Pane::new(Text::new("two")).size(200.0).collapsed())
                .pane(Pane::new(Text::new("three")))
                .into()
        })
        .size(900.0, 500.0),
    );
    let ui = mount(app, Platform::Windows, Caps::NoToolbarsOrSplits);
    let lines: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(id, w)| w.kind == WidgetKind::Divider && !ui.is_hidden(**id))
        .map(|(id, _)| ui.absolute_frame(*id))
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let one = ui.absolute_frame(ui.find_by_text("one").unwrap());
    let three = ui.absolute_frame(ui.find_by_text("three").unwrap());
    assert!(one.x < lines[0].x && lines[0].x < three.x, "{lines:?}");
}

/// The last pane keeps its minimum beside the others, and yields it when
/// it is the only pane showing, so a window narrower than that minimum is
/// not overflowed (review round 1, finding 1).
#[test]
fn the_last_pane_yields_its_minimum_when_it_shows_alone() {
    use crate::view::{Pane, SplitView};
    let app = |width: f32| {
        App::new().window(
            Window::new("t", || {
                SplitView::new()
                    .pane(Pane::new(Text::new("side")).size(200.0).collapsible())
                    .pane(
                        Pane::new(TextInput::new().width_percent(100.0).test_id("last"))
                            .limits(400.0, f32::INFINITY),
                    )
                    .collapse_below(600.0)
                    .into()
            })
            .size(width, 500.0),
        )
    };
    for caps in [Caps::Full, Caps::NoToolbarsOrSplits] {
        let ui = mount(app(300.0), Platform::Windows, caps);
        let last = ui.absolute_frame(ui.find_by_test_id("last").unwrap());
        assert!(last.x + last.width <= 300.5, "{last:?}");
        let ui = mount(app(800.0), Platform::Windows, caps);
        let last = ui.absolute_frame(ui.find_by_test_id("last").unwrap());
        assert!(last.width >= 400.0, "beside the side pane: {last:?}");
    }
}

/// Windows' Settings entry, a pane row (R5-W14), opens the page as the
/// button it replaced did: Enter or Space while its list has the focus,
/// and its default accessibility action (UIA Invoke, a click on the
/// clickable row), not only a pointer press (review r1 #5).
#[test]
fn the_settings_entry_opens_settings_from_the_keyboard_and_its_default_action() {
    use crate::components::shell::{Settings, SettingsPane};
    use crate::protocol::{AccessibilityRole, Key, Modifiers};
    let app = || {
        App::new()
            .settings(|| {
                Settings::new().pane(SettingsPane::new(
                    "General",
                    crate::protocol::Icon::Settings,
                    || Text::new("general pane"),
                ))
            })
            .window(
                Window::new("Mail", move || {
                    NavigationSplit::new(
                        move || {
                            Sidebar::new(signal(Some(1u8))).section(
                                SidebarSection::new("Mail").item(SidebarItem::new(1, "Inbox")),
                            )
                        },
                        || Text::new("document"),
                    )
                    .into()
                })
                .size(900.0, 500.0),
            )
    };
    for key in [Key::Enter, Key::Character(' ')] {
        let mut ui = mount(app(), Platform::Windows, Caps::Full);
        assert_eq!(visible(&ui, "general pane"), 0);
        let list = *ui
            .widgets
            .iter()
            .find(|(_, w)| {
                w.a11y_role == Some(AccessibilityRole::List)
                    && w.a11y_label.as_deref() == Some("Settings")
            })
            .expect("the entry's list")
            .0;
        ui.focus(list);
        ui.key_down(list, key, Modifiers::NONE);
        assert_eq!(visible(&ui, "general pane"), 1, "{key:?} opens settings");
    }
    let mut ui = mount(app(), Platform::Windows, Caps::Full);
    let entry = ui.find_by_test_id("sidebar.settings").expect("the entry");
    ui.click_id(entry);
    assert_eq!(
        visible(&ui, "general pane"),
        1,
        "the default action opens settings"
    );
}

/// A tab bar follows a kit switched at run time (the theme playground's):
/// Fluent's underline appears and goes with the kit (review r1 minor).
#[test]
fn a_tab_bar_follows_a_live_kit_switch() {
    use crate::theme::ThemeScope;
    let theme = signal(crate::theme::Theme::aluminium());
    let current = signal(0u8);
    let app = App::new().window(Window::new("t", move || {
        ThemeScope::new(
            theme,
            Tabs::new(current)
                .style(crate::components::shell::TabsStyle::Bar)
                .tab(Tab::new(0, "One", || Text::new("one")))
                .tab(Tab::new(1, "Two", || Text::new("two"))),
        )
        .into()
    }));
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    assert!(tagged(&ui, tags::TAB_INDICATOR).is_empty());
    theme.set(crate::theme::Theme::fluent());
    ui.flush();
    assert_eq!(
        tagged(&ui, tags::TAB_INDICATOR).len(),
        2,
        "Fluent's underline"
    );
    assert_eq!(tagged(&ui, tags::TAB).len(), 2);
    theme.set(crate::theme::Theme::aluminium());
    ui.flush();
    assert!(tagged(&ui, tags::TAB_INDICATOR).is_empty());
}

/// Left and Right (and Up and Down) move along a tab bar, selecting and
/// focusing the tab they reach, and wrap at the ends, as a radio group
/// and WinUI's SelectorBar do (review r1 minor).
#[test]
fn arrow_keys_move_along_a_tab_bar() {
    use crate::protocol::{Key, Modifiers};
    let current = signal(0u8);
    let app = move || {
        App::new().window(Window::new("t", move || {
            Tabs::new(current)
                .style(crate::components::shell::TabsStyle::Bar)
                .tab(Tab::new(0, "One", || Text::new("one")))
                .tab(Tab::new(1, "Two", || Text::new("two")))
                .tab(Tab::new(2, "Three", || Text::new("three")))
                .into()
        }))
    };
    for (platform, caps) in [
        (Platform::Windows, Caps::Full),
        (Platform::Linux, Caps::Full),
    ] {
        current.set(0);
        let mut ui = mount(app(), platform, caps);
        let tabs = tagged(&ui, tags::TAB);
        ui.focus(tabs[0]);
        ui.key_down(tabs[0], Key::ArrowRight, Modifiers::NONE);
        assert_eq!(current.get(), 1, "{platform:?}");
        assert_eq!(ui.focused(), Some(tabs[1]), "{platform:?}");
        ui.key_down(tabs[1], Key::ArrowDown, Modifiers::NONE);
        assert_eq!(current.get(), 2);
        ui.key_down(tabs[2], Key::ArrowRight, Modifiers::NONE);
        assert_eq!(current.get(), 0, "wraps");
        ui.key_down(tabs[0], Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(current.get(), 2, "wraps back");
        assert_eq!(ui.focused(), Some(tabs[2]));
    }
}

/// A window with a toolbar search and a split that `with_split` shows.
fn searching(with_split: Signal<bool>) -> App {
    use crate::components::shell::{Toolbar, ToolbarItem};
    App::new().window(
        Window::new("Mail", move || {
            Dyn::new(move || match with_split.get() {
                true => NavigationSplit::new(|| Text::new("The sidebar"), || Text::new("Content"))
                    .into(),
                false => Text::new("No split").into(),
            })
            .into()
        })
        .size(1200.0, 500.0)
        .toolbar(|| Toolbar::new().item(ToolbarItem::search("Find")).into()),
    )
}

fn overflow(ui: &mut HeadlessUi, open: bool) {
    report(
        ui,
        crate::protocol::Event::ToolbarOverflowShown { window: W, open },
    );
}

/// As a backend does, whatever the toolbar shows by now.
fn report(ui: &mut HeadlessUi, event: crate::protocol::Event) {
    let batch = ui.core().handle_event(event);
    ui.apply_mutations(batch);
    ui.flush();
}

/// An overflow menu that is open keeps the items it was opened with: by the
/// time Show Sidebar is chosen, its split may have gone or have its sidebar
/// back.
#[test]
fn a_stale_show_sidebar_item_does_nothing() {
    for gone in [true, false] {
        let with_split = signal(true);
        let mut ui = mount(searching(with_split), Platform::Windows, Caps::Full);
        ui.resize(W, 500.0, 500.0);
        let item = ui.toolbar_item(W, "Show Sidebar").expect("the item").id;
        overflow(&mut ui, true);
        match gone {
            true => with_split.set(false),
            false => ui.resize(W, 1200.0, 500.0),
        }
        ui.flush();
        let before = visible(&ui, "The sidebar");
        assert_eq!(before, usize::from(!gone));
        report(
            &mut ui,
            crate::protocol::Event::ToolbarAction { window: W, item },
        );
        assert_eq!(visible(&ui, "The sidebar"), before, "gone: {gone}");
        overflow(&mut ui, false);
        // It works again once it is real.
        with_split.set(true);
        ui.flush();
        ui.resize(W, 500.0, 500.0);
        let item = ui.toolbar_item(W, "Show Sidebar").expect("the item").id;
        ui.click_toolbar(W, item).unwrap();
        ui.flush();
        assert_eq!(visible(&ui, "The sidebar"), 1);
    }
}

/// Show Sidebar comes and goes alone: the window's own items are the same
/// ones throughout, with what the user typed in them.
#[test]
fn a_toolbar_search_stays_while_the_sidebar_collapses() {
    let mut ui = mount(searching(signal(true)), Platform::MacOS, Caps::Full);
    let find = |ui: &HeadlessUi| {
        let items = &ui.windows[&W].toolbar.as_ref().expect("a toolbar").items;
        items.last().expect("the search").id
    };
    let id = find(&ui);
    ui.search_toolbar(W, id, "unsent draft");
    for width in [500.0, 1200.0, 500.0] {
        ui.resize(W, width, 500.0);
        ui.flush();
        assert_eq!(ui.toolbar_item(W, "Show Sidebar").is_some(), width == 500.0);
        assert_eq!(find(&ui), id, "at {width}");
        assert_eq!(ui.toolbar_search_text(W, "Find"), Some("unsent draft"));
    }
}

/// What the toolbar shows, by title or prompt, with each item's state.
fn toolbar_items(ui: &HeadlessUi) -> Vec<(crate::protocol::ToolbarItemId, String, bool)> {
    use crate::protocol::ToolbarItemKind;
    let toolbar = ui.windows[&W].toolbar.as_ref().expect("a toolbar");
    let shown = toolbar.items.iter().map(|i| {
        let name = match &i.kind {
            ToolbarItemKind::Search { placeholder } => placeholder.clone(),
            _ => i.title.clone(),
        };
        (i.id, name, i.enabled)
    });
    shown.collect()
}

/// Items of every kind and place, one of them disabled by `ready`.
fn busy(
    ready: Signal<bool>,
    find: crate::runtime::FocusHandle,
    titles: Signal<&'static str>,
) -> App {
    use crate::components::shell::{Command, CommandGroup, Commands, Toolbar, ToolbarItem};
    App::new()
        .commands(move || {
            Commands::new()
                .command(CommandGroup::File, Command::new("back", "Back"))
                .command(
                    CommandGroup::File,
                    Command::new("send", "Send").enabled(ready),
                )
        })
        .window(
            Window::new("Mail", || {
                NavigationSplit::new(|| Text::new("The sidebar"), || Text::new("Content")).into()
            })
            .size(1200.0, 500.0)
            .toolbar(move || {
                Toolbar::new()
                    .item(ToolbarItem::command("back").placement(ToolbarPlacement::Navigation))
                    .item(ToolbarItem::command("send"))
                    .item(ToolbarItem::search(titles.get()).focus_handle(&find))
                    .into()
            }),
        )
}

/// The items around Show Sidebar keep their places, their state as it is by
/// then, and the focus; a toolbar the app builds again has new items.
#[test]
fn show_sidebar_leaves_the_items_beside_it_as_they_are() {
    let (ready, titles) = (signal(true), signal("Find"));
    let find = crate::runtime::FocusHandle::new();
    let app = busy(ready, find.clone(), titles);
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    let wide = toolbar_items(&ui);
    let names = |of: &[(crate::protocol::ToolbarItemId, String, bool)]| {
        of.iter().map(|i| i.1.clone()).collect::<Vec<_>>().join(" ")
    };
    let first = names(&wide);
    find.focus();
    ui.flush();
    let field = wide.iter().find(|i| i.1 == "Find").expect("the search").0;
    assert_eq!(ui.windows[&W].focused_toolbar_item, Some(field));
    ready.set(false);
    ui.flush();

    ui.resize(W, 500.0, 500.0);
    let narrow = toolbar_items(&ui);
    assert_eq!(names(&narrow), format!("Show Sidebar {first}"));
    let is_send = |i: &&(_, String, bool)| i.1 == "Send";
    assert!(
        !narrow.iter().find(is_send).expect("Send").2,
        "still disabled"
    );
    let ids = |of: &[(crate::protocol::ToolbarItemId, String, bool)]| {
        of.iter().map(|i| i.0).collect::<Vec<_>>()
    };
    assert_eq!(ids(&narrow)[1..], ids(&wide)[..]);
    assert_eq!(ui.windows[&W].focused_toolbar_item, Some(field));
    ready.set(true);
    ui.flush();
    assert!(toolbar_items(&ui).iter().find(is_send).expect("Send").2);

    // Built again: all new, once.
    titles.set("Search");
    ui.flush();
    let again = toolbar_items(&ui);
    assert_eq!(again.len(), narrow.len());
    assert!(ids(&again).iter().all(|id| !ids(&narrow).contains(id)));
    ui.resize(W, 1200.0, 500.0);
    assert_eq!(ids(&toolbar_items(&ui)), ids(&again)[1..]);
}

/// An open overflow menu keeps what it showed: the item it has works while
/// its sidebar is collapsed, whichever item the toolbar has by then, and a
/// toolbar that was replaced says nothing more.
#[test]
fn an_open_overflow_menu_keeps_the_show_sidebar_item_it_has() {
    let titles = signal("Find");
    let app = busy(signal(true), crate::runtime::FocusHandle::new(), titles);
    let mut ui = mount(app, Platform::Windows, Caps::Full);
    ui.resize(W, 500.0, 500.0);
    let item = ui.toolbar_item(W, "Show Sidebar").expect("the item").id;
    overflow(&mut ui, true);
    titles.set("Search");
    ui.flush();
    ui.resize(W, 1200.0, 500.0);
    ui.resize(W, 500.0, 500.0);
    let now = toolbar_items(&ui);
    assert_eq!(now.iter().filter(|i| i.1 == "Show Sidebar").count(), 1);
    assert!(now.iter().any(|i| i.1 == "Search") && now[0].0 != item);
    report(
        &mut ui,
        crate::protocol::Event::ToolbarAction { window: W, item },
    );
    assert_eq!(visible(&ui, "The sidebar"), 1);
    overflow(&mut ui, false);
    // Closed: the old item is gone.
    ui.resize(W, 1200.0, 500.0);
    ui.resize(W, 500.0, 500.0);
    report(
        &mut ui,
        crate::protocol::Event::ToolbarAction { window: W, item },
    );
    assert_eq!(visible(&ui, "The sidebar"), 0);
}

/// A composed toolbar's search field keeps its widget and its text while
/// Show Sidebar comes and goes beside it.
#[test]
fn a_composed_toolbars_search_stays_while_the_sidebar_collapses() {
    for (name, platform) in PLATFORMS {
        let mut ui = mount(searching(signal(true)), platform, Caps::NoToolbars);
        let id = ui.only(WidgetKind::TextInput);
        ui.type_text(id, "unsent draft");
        for width in [500.0, 1200.0, 500.0] {
            ui.resize(W, width, 500.0);
            ui.flush();
            assert_eq!(ui.only(WidgetKind::TextInput), id, "{name} at {width}");
            assert_eq!(ui.widgets[&id].text, "unsent draft", "{name}");
        }
    }
}

const PLACEMENTS: [ToolbarPlacement; 5] = [
    ToolbarPlacement::Navigation,
    ToolbarPlacement::Primary,
    ToolbarPlacement::Secondary,
    ToolbarPlacement::Principal,
    ToolbarPlacement::Search,
];

/// What a `SetToolbar` may repeat, whatever the app has in its toolbar: an
/// item of every kind in every placement, and without one, is as it was
/// through every crossing, with each way to draw the overflow menu.
#[test]
fn show_sidebar_changes_no_other_items_placement() {
    use crate::components::shell::{Command, CommandGroup, Commands, Toolbar, ToolbarItem};
    use crate::protocol::{MenuPresentation, NativeToolbarItem};
    let placements = PLACEMENTS.map(Some).into_iter().chain([None]);
    for presentation in [
        MenuPresentation::Auto,
        MenuPresentation::Drawn,
        MenuPresentation::Native,
    ] {
        for (name, platform) in PLATFORMS {
            let placements = placements.clone();
            let picked = signal(0);
            let app = App::new()
                .commands(|| {
                    Commands::new()
                        .command(CommandGroup::File, Command::new("send", "Send"))
                        // In no toolbar: the primary menu has it.
                        .command(CommandGroup::File, Command::new("export", "Export"))
                })
                .window(
                    Window::new("Mail", || {
                        NavigationSplit::new(|| Text::new("The sidebar"), || Text::new("Content"))
                            .into()
                    })
                    .size(1200.0, 500.0)
                    .toolbar(move || {
                        let mut toolbar = Toolbar::new();
                        for placement in placements.clone() {
                            for item in [
                                ToolbarItem::command("send"),
                                ToolbarItem::search("Find"),
                                ToolbarItem::choice("view", ["Grid", "List"], picked),
                                ToolbarItem::separator(),
                                ToolbarItem::flexible_space(),
                            ] {
                                toolbar = toolbar.item(match placement {
                                    Some(placement) => item.placement(placement),
                                    None => item,
                                });
                            }
                        }
                        view::Toolbar::from(toolbar).overflow_presentation(presentation)
                    }),
                );
            let mut ui = mount(app, platform, Caps::Full);
            let what = format!("{name}, {presentation:?}");
            let shown = |ui: &HeadlessUi| -> Vec<NativeToolbarItem> {
                let toolbar = ui.windows[&W].toolbar.as_ref().expect("a toolbar");
                toolbar.items.clone()
            };
            let wide = shown(&ui);
            for placement in PLACEMENTS {
                let there = wide.iter().any(|i| i.placement == placement);
                assert!(there, "{what}: {placement:?}");
            }
            assert!(wide.len() >= 36, "{what}: {}", wide.len());
            for width in [500.0, 1200.0, 300.0, 1200.0] {
                ui.resize(W, width, 500.0);
                ui.flush();
                let mut now = shown(&ui);
                if width < 1200.0 {
                    assert_eq!(now.remove(0).title, "Show Sidebar", "{what}");
                }
                assert_eq!(now, wide, "{what} at {width}");
            }
        }
    }
}

/// An item that changes its placement is a new one: in a toolbar the app
/// builds again, and as the leading item, which changes alone.
#[test]
fn an_item_in_another_placement_has_a_new_id() {
    let (find, lead) = (
        signal(ToolbarPlacement::Search),
        signal(ToolbarPlacement::Navigation),
    );
    let app = App::new().window(
        Window::new("Mail", || Text::new("Content").into())
            .size(900.0, 400.0)
            .toolbar(move || {
                view::Toolbar::new()
                    .leading(move || Some(view::ToolbarItem::button("Lead").placement(lead.get())))
                    .item(view::ToolbarItem::search("Find").placement(find.get()))
            }),
    );
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    let shown = |ui: &HeadlessUi| {
        let toolbar = ui.windows[&W].toolbar.as_ref().expect("a toolbar");
        let items = toolbar.items.iter().map(|i| (i.id, i.placement));
        items.collect::<Vec<_>>()
    };
    let mut seen: Vec<_> = shown(&ui).iter().map(|i| i.0).collect();
    for placement in PLACEMENTS {
        if placement != lead.get_untracked() {
            let before = shown(&ui);
            lead.set(placement);
            ui.flush();
            let now = shown(&ui);
            assert_eq!(now[1], before[1], "the search stays");
            assert_eq!(now[0].1, placement);
            assert!(!seen.contains(&now[0].0), "Lead in {placement:?}");
            seen.push(now[0].0);
        }
        if placement != find.get_untracked() {
            find.set(placement);
            ui.flush();
            let now = shown(&ui);
            assert_eq!(now[1].1, placement);
            for (id, _) in now {
                assert!(!seen.contains(&id), "Find in {placement:?}");
                seen.push(id);
            }
        }
    }
}

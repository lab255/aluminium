//! NavigationSplit, Sidebar, Inspector and Tabs.

use super::{mount, tagged, Caps, CAPS, PLATFORMS};
use crate::components::shell::{
    tags, Inspector, NavigationSplit, Sidebar, SidebarItem, SidebarSection, Tab, Tabs,
};
use crate::headless::HeadlessUi;
use crate::protocol::{WidgetKind, WindowId};
use crate::reactive::{signal, Signal};
use crate::theme::Platform;
use crate::view::{Dyn, Text, TextInput};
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
    ui.click("Settings");
    assert_eq!(visible(&ui, "general pane"), 1);
    assert_eq!(
        visible(&ui, "Inbox"),
        0,
        "opening settings hides the overlay"
    );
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

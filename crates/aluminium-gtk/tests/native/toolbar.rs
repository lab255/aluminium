//! Toolbar items that stay when the window's toolbar changes
//! (docs/BACKEND_CONTRACT.md, "Toolbars"): the same widget, with what the
//! user has in it.

use crate::harness::Case;
use crate::split_toolbar::{app, client_ops, FIELDS, HEIGHT, NARROW, SHOW_SIDEBAR, TINY, WIDE};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Icon, Modifiers, Mutation, NativeToolbar, NativeToolbarItem, ToolbarItemId, ToolbarItemKind,
    ToolbarPlacement,
};
use aluminium_core::{Event, HeuristicMeasurer, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::time::Duration;

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(100);

pub const CASES: &[Case] = &[
    (
        "a_toolbar_search_keeps_its_widget_while_the_sidebar_collapses",
        a_toolbar_search_keeps_its_widget_while_the_sidebar_collapses,
    ),
    (
        "a_toolbar_item_that_stays_takes_its_new_place_and_properties",
        a_toolbar_item_that_stays_takes_its_new_place_and_properties,
    ),
    (
        "a_moved_toolbar_field_never_loses_its_text",
        a_moved_toolbar_field_never_loses_its_text,
    ),
];

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

type Shown = Vec<(ToolbarItemId, String, Option<gtk4::Widget>)>;

/// The toolbar's items: a search field by its prompt.
fn items(driver: &GtkTestDriver) -> Shown {
    let shown = driver.toolbar_widgets(MAIN).into_iter();
    shown
        .map(|(item, widget)| match &item.kind {
            ToolbarItemKind::Search { placeholder } => (item.id, placeholder.clone(), widget),
            _ => (item.id, item.title.clone(), widget),
        })
        .collect()
}

fn names(items: &Shown) -> Vec<&str> {
    items.iter().map(|i| i.1.as_str()).collect()
}

/// The header bar's items as the user sees them, from the left.
fn in_order(driver: &GtkTestDriver) -> Vec<String> {
    let header = driver.header_bar(MAIN).expect("a header bar");
    let mut shown: Vec<_> = items(driver)
        .into_iter()
        .filter_map(|(_, name, widget)| {
            let widget = widget?;
            assert!(widget.is_mapped(), "{name} is shown");
            Some((widget.compute_bounds(&header)?.x(), name))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.into_iter().map(|(_, name)| name).collect()
}

fn entry(items: &Shown, name: &str) -> (ToolbarItemId, gtk4::SearchEntry) {
    let item = items.iter().find(|i| i.1 == name).expect(name);
    let widget = item.2.clone().expect("a widget");
    (item.0, widget.downcast().expect("a search entry"))
}

fn has_focus(driver: &GtkTestDriver, entry: &gtk4::SearchEntry) -> bool {
    let window = driver.window(MAIN).expect("the window");
    let focus = gtk4::prelude::GtkWindowExt::focus(&window);
    focus.is_some_and(|w| w.is_ancestor(entry))
}

fn resize(driver: &mut GtkTestDriver, width: f32) {
    driver.resize_window(MAIN, width, HEIGHT).expect("resize");
    driver.pump(SETTLE);
}

/// Typed text, the selection, the focus and an unfinished composition stay
/// while Show Sidebar comes and goes, in a window built in Rust and in an
/// ops client's; what is typed next goes on from there.
fn a_toolbar_search_keeps_its_widget_while_the_sidebar_collapses() {
    for client in [false, true] {
        let mut driver = boot(app(client));
        if client {
            driver.core().apply_ops(&client_ops()).expect("the ops");
            let batch = driver.core().flush();
            driver.apply_mutations(batch);
            driver.pump(SETTLE);
        }
        let wide = items(&driver);
        assert_eq!(names(&wide), FIELDS, "client: {client}");
        let (find, field) = entry(&wide, FIELDS[1]);
        driver
            .type_in_toolbar_search(MAIN, find, "unsent draft")
            .unwrap();
        field.grab_focus();
        driver.pump(SETTLE);
        field.select_region(2, 6);

        for width in [NARROW, WIDE, TINY] {
            resize(&mut driver, width);
            let now = items(&driver);
            let expected: Vec<&str> = match width < WIDE {
                true => vec![SHOW_SIDEBAR, FIELDS[0], FIELDS[1]],
                false => FIELDS.to_vec(),
            };
            assert_eq!(names(&now), expected, "client: {client}, {width}");
            assert_eq!(in_order(&driver), expected, "client: {client}, {width}");
            for old in &wide {
                assert!(now.contains(old), "the widget of {} stays", old.1);
            }
            assert_eq!(field.text(), "unsent draft");
            assert_eq!(field.selection_bounds(), Some((2, 6)));
            assert!(has_focus(&driver, &field), "client: {client}, {width}");
        }

        field.set_position(-1);
        driver
            .compose_in_toolbar_search(MAIN, find, "か")
            .expect("a composition");
        for width in [WIDE, NARROW] {
            resize(&mut driver, width);
            let marked = driver.toolbar_marked_text(MAIN, find);
            assert_eq!(marked.as_deref(), Some("か"), "client: {client}, {width}");
        }
        driver.compose_in_toolbar_search(MAIN, find, "").unwrap();
        driver.key_press(MAIN, Key::Character('s'), Modifiers::NONE);
        driver.pump(SETTLE);
        assert_eq!(field.text(), "unsent drafts");
        let heard = driver.events().into_iter().rev().find_map(|e| match e {
            Event::ToolbarSearchChanged { item, text, .. } => Some((item, text)),
            _ => None,
        });
        assert_eq!(heard, Some((find, "unsent drafts".to_string())));
    }
}

/// The contract beyond what the core does today: an item in front of one
/// that stays and one behind it change, it takes a new prompt and another
/// part of the header bar, and what is left out goes.
fn a_toolbar_item_that_stays_takes_its_new_place_and_properties() {
    use ToolbarPlacement::{Navigation, Primary, Search, Secondary};
    let window = Window::new("Items", || Text::new("x").into()).size(900.0, 240.0);
    let mut driver = boot(App::new().window(window));
    let button = |id, title: &str, placement| {
        let mut item = NativeToolbarItem::new(ToolbarItemId(id), title);
        item.placement = placement;
        item
    };
    let search = |prompt: &str, placement| {
        let mut item = button(902, "", placement);
        item.kind = ToolbarItemKind::Search {
            placeholder: prompt.into(),
        };
        item
    };
    let set = |driver: &mut GtkTestDriver, items: Vec<NativeToolbarItem>| {
        let toolbar = Some(NativeToolbar::new(items));
        driver.apply_mutations(vec![Mutation::SetToolbar {
            window: MAIN,
            toolbar,
        }]);
        driver.pump(SETTLE);
    };
    let first = [
        button(901, "Back", Search),
        search("Find", Search),
        button(903, "Send", Search),
        button(904, "Export", Secondary),
    ];
    set(&mut driver, first.to_vec());
    let before = items(&driver);
    let (find, field) = entry(&before, "Find");
    driver
        .type_in_toolbar_search(MAIN, find, "unsent draft")
        .unwrap();
    field.grab_focus();
    field.select_region(2, 6);
    let menu = |driver: &GtkTestDriver| {
        let button = driver.primary_menu(MAIN).expect("a primary menu");
        (button.clone(), button.menu_model())
    };
    let menu_before = menu(&driver);

    // Nothing changed: nothing is new.
    set(&mut driver, first.to_vec());
    assert_eq!(items(&driver), before);
    assert_eq!(menu(&driver), menu_before);

    // Another one in front, the two around it changed places.
    let mut send = button(903, "Send now", Search);
    send.icon = Some(Icon::Add);
    send.tooltip = "Sends it".into();
    send.enabled = false;
    let changed = vec![
        send,
        button(905, "New", Search),
        search("Search", Search),
        button(901, "Back", Search),
    ];
    set(&mut driver, changed);
    let now = items(&driver);
    let order = ["Send now", "New", "Search", "Back"];
    assert_eq!(names(&now), order);
    assert_eq!(in_order(&driver), order);
    assert_eq!(entry(&now, "Search"), (find, field.clone()));
    assert_eq!(field.placeholder_text().as_deref(), Some("Search"));
    assert_eq!((&now[0].2, &now[3].2), (&before[2].2, &before[0].2));
    let send = now[0].2.clone().unwrap().downcast::<gtk4::Button>();
    let send = send.expect("a button");
    assert_eq!(send.icon_name().as_deref(), Some("list-add-symbolic"));
    assert_eq!(send.tooltip_text().as_deref(), Some("Sends it"));
    assert!(!send.is_sensitive());
    assert_eq!(field.selection_bounds(), Some((2, 6)));
    assert!(has_focus(&driver, &field));

    // A composition goes on while items come and go around the field.
    let around = |driver: &mut GtkTestDriver, before: bool, after: bool| {
        let mut items = vec![search("Search", Search)];
        if before {
            items.insert(0, button(901, "Back", Search));
            items.insert(0, button(906, "Up", Navigation));
        }
        if after {
            items.push(button(907, "Next", Search));
            items.push(button(908, "Share", Primary));
        }
        set(driver, items);
    };
    field.set_position(-1); // it would replace the selection
    driver.compose_in_toolbar_search(MAIN, find, "か").unwrap();
    for (before, after) in [(false, false), (true, false), (true, true), (false, true)] {
        around(&mut driver, before, after);
        let marked = driver.toolbar_marked_text(MAIN, find);
        assert_eq!(marked.as_deref(), Some("か"), "{before}, {after}");
        assert!(has_focus(&driver, &field));
    }
    driver.compose_in_toolbar_search(MAIN, find, "").unwrap();
    field.select_region(2, 6);

    // In every other part of the header bar.
    for part in [Navigation, Primary, Search] {
        set(&mut driver, vec![search("Search", part)]);
        assert_eq!(entry(&items(&driver), "Search"), (find, field.clone()));
        assert_eq!(field.text(), "unsent draft");
        // The selection may go with a new placement; the caret stays.
        assert_eq!(field.position(), 6, "{part:?}");
        assert!(has_focus(&driver, &field), "{part:?}");
    }

    // What gets the focus right after a move keeps it: another field, or
    // nothing, and a field that is gone by then does not come back.
    let other = |placement| {
        let mut item = button(909, "", placement);
        item.kind = ToolbarItemKind::Search {
            placeholder: "Other".into(),
        };
        item
    };
    set(&mut driver, vec![search("Search", Search), other(Primary)]);
    let (_, second) = entry(&items(&driver), "Other");
    assert!(has_focus(&driver, &field));
    let move_to = |driver: &mut GtkTestDriver, items: Option<Vec<NativeToolbarItem>>| {
        driver.apply_mutations(vec![Mutation::SetToolbar {
            window: MAIN,
            toolbar: items.map(NativeToolbar::new),
        }]);
    };
    let moved = vec![search("Search", Navigation), other(Primary)];
    move_to(&mut driver, Some(moved));
    assert!(has_focus(&driver, &field), "at once");
    second.grab_focus();
    driver.pump(SETTLE);
    assert!(has_focus(&driver, &second), "the later focus stays");
    field.grab_focus();
    let moved = vec![search("Search", Search), other(Primary)];
    move_to(&mut driver, Some(moved));
    move_to(&mut driver, Some(vec![other(Primary)]));
    second.grab_focus();
    driver.pump(SETTLE);
    assert!(field.parent().is_none());
    assert!(has_focus(&driver, &second), "the field is gone");

    driver.apply_mutations(vec![Mutation::SetToolbar {
        window: MAIN,
        toolbar: None,
    }]);
    driver.pump(SETTLE);
    assert!(items(&driver).is_empty() && field.parent().is_none());
}

/// What the user does right after a change of the toolbar works on what they
/// see: nothing is put back later. And a composition ends before its field
/// goes to another part of the header bar: GTK has nothing to complain of
/// (the harness fails on a critical).
fn a_moved_toolbar_field_never_loses_its_text() {
    use ToolbarPlacement::{Navigation, Primary, Search};
    const TEXT: &str = "0123456789";
    let window = Window::new("Moves", || Text::new("x").into()).size(900.0, 240.0);
    let mut driver = boot(App::new().window(window));
    let find = ToolbarItemId(902);
    let set = |driver: &mut GtkTestDriver, placement, more: bool| {
        let mut item = NativeToolbarItem::new(find, "");
        item.placement = placement;
        item.kind = ToolbarItemKind::Search {
            placeholder: "Find".into(),
        };
        let mut shown = vec![item];
        if more {
            let mut back = NativeToolbarItem::new(ToolbarItemId(901), "Back");
            back.placement = placement;
            shown.insert(0, back);
        }
        driver.apply_mutations(vec![Mutation::SetToolbar {
            window: MAIN,
            toolbar: Some(NativeToolbar::new(shown)),
        }]);
    };
    set(&mut driver, Search, false);
    driver.pump(SETTLE);
    let (_, field) = entry(&items(&driver), "Find");
    field.grab_focus();
    driver.pump(SETTLE);

    // Left, some time, then a character.
    let mut at = Search;
    for (to, more, expected) in [
        // It stays in its part: Left goes to the start of the selection.
        (Search, true, "01x23456789"),
        // It moves: the selection is a caret at its end by now.
        (Navigation, false, "01234x56789"),
        (Primary, true, "01234x56789"),
        (Search, false, "01234x56789"),
    ] {
        field.set_text(TEXT);
        field.select_region(2, 6);
        driver.pump(SETTLE);
        set(&mut driver, to, more);
        let kept = (to == at).then_some((2, 6));
        assert_eq!(field.selection_bounds(), kept, "{to:?}");
        assert_eq!(field.position(), 6, "{to:?}");
        driver.key_press(MAIN, Key::ArrowLeft, Modifiers::NONE);
        driver.pump(Duration::from_millis(700));
        driver.key_press(MAIN, Key::Character('x'), Modifiers::NONE);
        driver.pump(SETTLE);
        assert_eq!(field.text(), expected, "{to:?}");
        assert!(has_focus(&driver, &field), "{to:?}");
        at = to;
    }

    // GTK's own Unicode entry, at the end and inside the text, and one that
    // an input method shows without a key GTK sees, as IBus does.
    let control_shift = Modifiers::CONTROL | Modifiers::SHIFT;
    let moves = [(Navigation, 10), (Primary, 4), (Search, 10)];
    for (own, (to, caret)) in [true, false]
        .into_iter()
        .flat_map(|own| moves.map(|m| (own, m)))
    {
        field.set_text(TEXT);
        field.set_position(caret);
        driver.pump(SETTLE);
        if own {
            driver.key_press(MAIN, Key::Character('u'), control_shift);
            for c in "0061".chars() {
                driver.key_press(MAIN, Key::Character(c), Modifiers::NONE);
            }
        } else {
            let composed = driver.compose_in_toolbar_search(MAIN, find, "かな");
            composed.expect("a composition");
        }
        driver.pump(SETTLE);
        assert_eq!(field.text(), TEXT, "marked text is not the field's");
        set(&mut driver, to, false);
        assert_eq!(driver.toolbar_marked_text(MAIN, find), None);
        driver.pump(SETTLE);
        assert_eq!(field.text(), TEXT, "{to:?}");
        assert_eq!(field.position(), caret, "{to:?}");
        assert!(has_focus(&driver, &field), "{to:?}");
        driver.key_press(MAIN, Key::Character('x'), Modifiers::NONE);
        driver.pump(SETTLE);
        let (before, after) = TEXT.split_at(caret as usize);
        assert_eq!(field.text(), format!("{before}x{after}"), "{to:?}");
    }

    // An input method that commits when it is reset: the app hears of it.
    field.set_text(TEXT);
    field.set_position(4);
    let hook = driver.commit_toolbar_search_on_reset(MAIN, find, true);
    hook.expect("an input method");
    let composed = driver.compose_in_toolbar_search(MAIN, find, "か");
    composed.expect("a composition");
    driver.clear_events();
    set(&mut driver, Navigation, false);
    driver.pump(SETTLE);
    assert_eq!(field.text(), "0123か456789");
    assert_eq!(field.position(), 5);
    let heard: Vec<_> = driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::ToolbarSearchChanged { item, text, .. } => Some((item, text)),
            _ => None,
        })
        .collect();
    assert_eq!(heard, [(find, "0123か456789".to_string())]);
}

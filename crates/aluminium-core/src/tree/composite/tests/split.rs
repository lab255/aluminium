//! The `NavigationSplit` kind's Show Sidebar item in a window's toolbar, as
//! an ops client sets that.

use super::*;
use crate::protocol::{Event, ToolbarItemKind};
use crate::tree::{
    CallbackId, CommandSpec, StandardCommandsSpec, ToolbarItemRoleSpec, ToolbarItemSpec,
};

const SHOW: &str = "Show Sidebar";
const NARROW: f32 = 400.0;
const WIDE: f32 = 900.0;

/// A started client: a toolbar waits for that.
fn client(ops: &[Op]) -> HeadlessUi {
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    apply(&mut ui, ops);
    ui
}

/// The ops of window `n`: a split, and a stack around it. Its nodes are
/// `10 * n` and up.
fn window(n: u64) -> Vec<Op> {
    let id = 10 * n;
    vec![
        create(id + 1, "Text"),
        prop(id + 1, "text", text(&format!("sidebar {n}"))),
        create(id + 2, "Text"),
        prop(id + 2, "text", text(&format!("content {n}"))),
        create(id, "NavigationSplit"),
        slot(id, "sidebar", id + 1),
        slot(id, "content", id + 2),
        create(id + 3, "VStack"),
        slot(id + 3, "children", id),
        Op::OpenWindow {
            window: WindowId(n as u32),
            options: WindowOptions::new(format!("Window {n}")),
            root: NodeId(id + 3),
        },
    ]
}

/// Window `n`'s toolbar: search fields with these prompts.
fn toolbar(n: u64, prompts: &[&str]) -> Op {
    let item = |prompt: &&str| {
        ToolbarItemSpec::new(ToolbarItemRoleSpec::Search {
            id: prompt.to_lowercase(),
            placeholder: prompt.to_string(),
            text: String::new(),
        })
    };
    Op::SetToolbar {
        window: WindowId(n as u32),
        items: prompts.iter().map(item).collect(),
    }
}

fn apply(ui: &mut HeadlessUi, ops: &[Op]) {
    ui.core().apply_ops(ops).unwrap();
    ui.flush();
}

/// What window `n`'s toolbar shows, by title or prompt.
fn items(ui: &HeadlessUi, n: u32) -> Vec<String> {
    let toolbar = &ui.windows[&WindowId(n)].toolbar;
    let items = toolbar.iter().flat_map(|t| &t.items);
    items
        .map(|i| match &i.kind {
            ToolbarItemKind::Search { placeholder } => placeholder.clone(),
            _ => i.title.clone(),
        })
        .collect()
}

fn click(ui: &mut HeadlessUi, n: u32) {
    let id = ui.toolbar_item(WindowId(n), SHOW).expect(SHOW).id;
    ui.click_toolbar(WindowId(n), id).unwrap();
    ui.flush();
}

/// The button above the content that stands in for the item.
fn has_button(ui: &HeadlessUi) -> bool {
    ui.widgets
        .values()
        .any(|w| w.a11y_label.as_deref() == Some(SHOW))
}

/// Whether window `n` shows its sidebar, in its pane or over the content.
fn sidebar_shown(ui: &HeadlessUi, n: u32) -> bool {
    let tree = ui.a11y_tree();
    let of_window = tree.split("window \"").find(|w| {
        let title = format!("Window {n}\"");
        w.starts_with(&title)
    });
    of_window
        .expect("the window")
        .contains(&format!("\"sidebar {n}\""))
}

#[test]
fn a_collapsed_sidebars_item_leads_the_clients_toolbar() {
    for toolbar_first in [true, false] {
        let set = vec![toolbar(1, &["Find"])];
        let mut ui = client(&[]);
        let batches = match toolbar_first {
            true => vec![[window(1), set].concat()],
            false => vec![window(1), set],
        };
        for ops in &batches {
            apply(&mut ui, ops);
        }
        ui.resize(WindowId(1), WIDE, 400.0);
        assert_eq!(items(&ui, 1), ["Find"], "toolbar first: {toolbar_first}");
        assert!(sidebar_shown(&ui, 1));
        for _ in 0..2 {
            ui.resize(WindowId(1), NARROW, 400.0);
            assert_eq!(items(&ui, 1), [SHOW, "Find"]);
            assert!(!has_button(&ui) && !sidebar_shown(&ui, 1));
            click(&mut ui, 1);
            assert!(sidebar_shown(&ui, 1), "the item shows it");
            ui.resize(WindowId(1), WIDE, 400.0);
            assert_eq!(items(&ui, 1), ["Find"]);
        }
    }
}

/// Without a toolbar the button above the content shows the sidebar; a
/// toolbar that replaces another has the item first again.
#[test]
fn the_item_follows_the_toolbar_that_there_is() {
    let mut ui = client(&window(1));
    ui.resize(WindowId(1), NARROW, 400.0);
    assert!(has_button(&ui) && items(&ui, 1).is_empty());
    for _ in 0..2 {
        apply(&mut ui, &[toolbar(1, &["Find"])]);
        assert_eq!(items(&ui, 1), [SHOW, "Find"]);
        assert!(!has_button(&ui));
        apply(&mut ui, &[toolbar(1, &["Filter", "Find"])]);
        assert_eq!(items(&ui, 1), [SHOW, "Filter", "Find"]);
        assert!(!has_button(&ui));
        apply(&mut ui, &[toolbar(1, &[])]);
        assert!(items(&ui, 1).is_empty(), "{:?}", items(&ui, 1));
        assert!(has_button(&ui));
    }
}

#[test]
fn each_windows_item_shows_its_own_sidebar() {
    for n in [1u32, 2] {
        let mut ui = client(&[window(1), window(2)].concat());
        apply(&mut ui, &[toolbar(1, &["One"]), toolbar(2, &["Two"])]);
        for w in [1, 2] {
            ui.resize(WindowId(w), NARROW, 400.0);
        }
        assert_eq!(items(&ui, 1), [SHOW, "One"]);
        assert_eq!(items(&ui, 2), [SHOW, "Two"]);
        click(&mut ui, n);
        assert!(sidebar_shown(&ui, n));
        assert!(!sidebar_shown(&ui, 3 - n), "window {n}'s item");
        // One of them wide, or without a toolbar: the other is as it was.
        ui.resize(WindowId(n), WIDE, 400.0);
        assert_eq!(items(&ui, 3 - n).len(), 2);
        apply(&mut ui, &[toolbar(n.into(), &[])]);
        assert_eq!(items(&ui, 3 - n).len(), 2);
    }
}

#[test]
fn a_split_that_goes_takes_its_item_along() {
    let mut ui = client(&window(1));
    apply(&mut ui, &[toolbar(1, &["Find"])]);
    ui.resize(WindowId(1), NARROW, 400.0);
    assert_eq!(items(&ui, 1), [SHOW, "Find"]);
    apply(&mut ui, &[Op::RemoveNode { id: NodeId(10) }]);
    assert_eq!(items(&ui, 1), ["Find"]);
}

/// An overflow menu that is open keeps the items it was opened with: by the
/// time Show Sidebar is chosen, its split may have gone or have its sidebar
/// back.
#[test]
fn a_stale_item_does_nothing() {
    let report = |ui: &mut HeadlessUi, event| {
        let batch = ui.core().handle_event(event);
        ui.apply_mutations(batch);
        ui.flush();
    };
    let window_id = WindowId(1);
    for gone in [true, false] {
        let mut ui = client(&window(1));
        apply(&mut ui, &[toolbar(1, &["Find"])]);
        ui.resize(window_id, NARROW, 400.0);
        let item = ui.toolbar_item(window_id, SHOW).expect(SHOW).id;
        let overflow = |open| Event::ToolbarOverflowShown {
            window: window_id,
            open,
        };
        report(&mut ui, overflow(true));
        match gone {
            true => apply(&mut ui, &[Op::RemoveNode { id: NodeId(10) }]),
            false => ui.resize(window_id, WIDE, 400.0),
        }
        let before = ui.a11y_tree();
        assert_eq!(sidebar_shown(&ui, 1), !gone);
        report(
            &mut ui,
            Event::ToolbarAction {
                window: window_id,
                item,
            },
        );
        assert_eq!(ui.a11y_tree(), before, "gone: {gone}");
        report(&mut ui, overflow(false));
    }
}

/// The item comes and goes alone: the client's own are the same ones
/// throughout, with what the user typed in them.
#[test]
fn the_clients_items_stay_while_the_sidebar_collapses() {
    let id = |ui: &HeadlessUi, prompt: &str| {
        let items = &ui.windows[&WindowId(1)].toolbar.as_ref().unwrap().items;
        let is = |i: &&crate::protocol::NativeToolbarItem| matches!(&i.kind, ToolbarItemKind::Search { placeholder } if placeholder == prompt);
        items.iter().find(is).expect("the field").id
    };
    let mut ui = client(&window(1));
    apply(&mut ui, &[toolbar(1, &["Filter", "Find"])]);
    ui.resize(WindowId(1), WIDE, 400.0);
    let ids = [id(&ui, "Filter"), id(&ui, "Find")];
    ui.search_toolbar(WindowId(1), ids[1], "unsent draft");
    for width in [NARROW, WIDE, NARROW] {
        ui.resize(WindowId(1), width, 400.0);
        assert_eq!(items(&ui, 1).len(), if width == NARROW { 3 } else { 2 });
        assert_eq!([id(&ui, "Filter"), id(&ui, "Find")], ids, "at {width}");
        let typed = ui.toolbar_search_text(WindowId(1), "Find");
        assert_eq!(typed, Some("unsent draft"));
    }
}

/// So is an item of every kind in every placement, and without one: the item
/// that comes and goes changes no placement. A client that gives its item
/// another one gets a new item.
#[test]
fn no_crossing_changes_an_items_placement() {
    use crate::protocol::ToolbarPlacement::{Navigation, Primary, Principal, Search, Secondary};
    let all = [Navigation, Primary, Secondary, Principal, Search];
    let roles = [
        ToolbarItemRoleSpec::Command("send".into()),
        ToolbarItemRoleSpec::Search {
            id: "find".into(),
            placeholder: "Find".into(),
            text: String::new(),
        },
        ToolbarItemRoleSpec::Choice {
            id: "view".into(),
            options: vec![("Grid".into(), None), ("List".into(), None)],
            selected: 0,
        },
        ToolbarItemRoleSpec::Separator,
        ToolbarItemRoleSpec::FlexibleSpace,
    ];
    let mut ui = client(&window(1));
    let command = CommandSpec::new("send", "Send", CallbackId(1));
    let commands = Op::SetCommands {
        commands: vec![command],
        groups: vec![],
        standard: StandardCommandsSpec::default(),
    };
    apply(&mut ui, &[commands]);
    let shown = |ui: &HeadlessUi| {
        let toolbar = ui.windows[&WindowId(1)].toolbar.as_ref();
        toolbar.expect("a toolbar").items.clone()
    };
    let mut seen = Vec::new();
    for placement in all.map(Some).into_iter().chain([None]) {
        let spec = |role: &ToolbarItemRoleSpec| {
            let mut item = ToolbarItemSpec::new(role.clone());
            item.placement = placement;
            item
        };
        ui.resize(WindowId(1), WIDE, 400.0);
        let set = Op::SetToolbar {
            window: WindowId(1),
            items: roles.iter().map(spec).collect(),
        };
        apply(&mut ui, &[set]);
        let wide = shown(&ui);
        assert_eq!(wide.len(), 6, "{placement:?}");
        if let Some(placement) = placement {
            assert!(wide.iter().all(|i| i.placement == placement));
        }
        for item in &wide {
            assert!(!seen.contains(&item.id), "{placement:?}: a new item");
            seen.push(item.id);
        }
        for width in [NARROW, WIDE, NARROW] {
            ui.resize(WindowId(1), width, 400.0);
            let mut now = shown(&ui);
            if width == NARROW {
                assert_eq!(now.remove(0).title, SHOW);
            }
            assert_eq!(now, wide, "{placement:?} at {width}");
        }
    }
}

/// A command that becomes a toggle, or stops being one, gives its item a new
/// id: a plain button and a toggle are different kinds. Switching it on and
/// off, and Show Sidebar, leave the id alone.
#[test]
fn a_button_that_becomes_a_toggle_is_a_new_item() {
    let mut ui = client(&window(1));
    let commands = Op::SetCommands {
        commands: vec![CommandSpec::new("bold", "Bold", CallbackId(1))],
        groups: vec![],
        standard: StandardCommandsSpec::default(),
    };
    let bold = ToolbarItemSpec::new(ToolbarItemRoleSpec::Command("bold".into()));
    let set = Op::SetToolbar {
        window: WindowId(1),
        items: vec![bold],
    };
    ui.resize(WindowId(1), WIDE, 400.0);
    apply(&mut ui, &[commands, set]);
    let shown = |ui: &HeadlessUi| {
        let item = ui.toolbar_item(WindowId(1), "Bold").expect("the item");
        (item.id, item.checked)
    };
    let (mut id, checked) = shown(&ui);
    assert_eq!(checked, None);
    let mut seen = vec![id];
    for (width, checked) in [
        (WIDE, Some(false)),
        (WIDE, Some(true)),
        (NARROW, Some(false)),
        (NARROW, None),
        (WIDE, None),
        (NARROW, Some(true)),
        (WIDE, None),
    ] {
        let toggled = checked.is_some() != shown(&ui).1.is_some();
        let state = Op::SetCommandState {
            command: "bold".into(),
            enabled: true,
            checked,
        };
        ui.resize(WindowId(1), width, 400.0);
        apply(&mut ui, &[state]);
        let now = shown(&ui);
        assert_eq!(now.1, checked, "{width}");
        assert_eq!(now.0 != id, toggled, "{checked:?} at {width}");
        if toggled {
            assert!(!seen.contains(&now.0), "{checked:?} at {width}");
            seen.push(now.0);
        }
        id = now.0;
    }
}

/// A client that sets its toolbar gets new items, the same prompts or not.
#[test]
fn a_toolbar_the_client_sets_has_new_items() {
    let mut ui = client(&window(1));
    ui.resize(WindowId(1), WIDE, 400.0);
    let mut seen = Vec::new();
    for _ in 0..3 {
        apply(&mut ui, &[toolbar(1, &["Find"])]);
        let item = ui.windows[&WindowId(1)].toolbar.as_ref().unwrap().items[0].id;
        assert!(!seen.contains(&item));
        assert_eq!(ui.toolbar_search_text(WindowId(1), "Find"), Some(""));
        ui.search_toolbar(WindowId(1), item, "typed");
        seen.push(item);
    }
}

/// A backend without toolbars shows none for a client: the button above the
/// content stays the way to the sidebar.
#[test]
fn a_toolbar_that_cannot_be_shown_leaves_the_button() {
    let mut capabilities = headless_capabilities();
    capabilities.toolbars = false;
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), capabilities);
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    apply(&mut ui, &window(1));
    apply(&mut ui, &[toolbar(1, &["Find"])]);
    ui.resize(WindowId(1), NARROW, 400.0);
    assert!(items(&ui, 1).is_empty() && has_button(&ui));
}

/// The item is none of the client's: it hears of its own ones as before.
#[test]
fn the_clients_own_items_report_as_before() {
    let mut ui = client(&window(1));
    apply(&mut ui, &[toolbar(1, &["Filter", "Find"])]);
    ui.resize(WindowId(1), NARROW, 400.0);
    let heard = |ui: &mut HeadlessUi, at: usize, typed: &str| {
        let id = ui.windows[&WindowId(1)].toolbar.as_ref().unwrap().items[at].id;
        ui.search_toolbar(WindowId(1), id, typed);
        ui.flush();
        ui.core()
            .take_app_events()
            .into_iter()
            .filter(|e| !matches!(e, AppEvent::Window { .. }))
            .map(|e| format!("{e:?}"))
            .collect::<Vec<_>>()
    };
    let _ = ui.core().take_app_events();
    let narrow = [heard(&mut ui, 1, "a"), heard(&mut ui, 2, "b")];
    click(&mut ui, 1);
    assert!(
        ui.core().take_app_events().is_empty(),
        "nothing for the client"
    );

    let mut ui = client(&window(1));
    apply(&mut ui, &[toolbar(1, &["Filter", "Find"])]);
    ui.resize(WindowId(1), WIDE, 400.0);
    let _ = ui.core().take_app_events();
    let wide = [heard(&mut ui, 0, "a"), heard(&mut ui, 1, "b")];
    assert_eq!(narrow, wide);
    assert!(wide.iter().all(|events| events.len() == 1), "{wide:?}");
}

/// A window that closed, collapsed or not, leaves nothing behind.
#[test]
fn a_closed_window_leaves_no_reactive_state() {
    let mut ui = client(&window(9));
    let mut before = None;
    for round in 0..4 {
        // Ids are used once.
        let n = round + 1;
        apply(&mut ui, &window(n.into()));
        apply(&mut ui, &[toolbar(n.into(), &["Find"])]);
        ui.resize(WindowId(n), NARROW, 400.0);
        if round % 2 == 0 {
            click(&mut ui, n);
        }
        let shell = crate::runtime::window_shell(&ui.core().inner, WindowId(n));
        let shell = Rc::downgrade(&shell.expect("an open window's"));
        apply(
            &mut ui,
            &[Op::CloseWindow {
                window: WindowId(n),
            }],
        );
        assert!(shell.upgrade().is_none(), "round {round}: its shell stays");
        let now = crate::reactive::live_counts();
        assert_eq!(*before.get_or_insert(now), now, "round {round}");
    }
}

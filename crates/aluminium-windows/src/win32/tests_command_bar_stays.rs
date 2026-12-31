//! Native tests for the command bar's items that stay when the toolbar
//! changes (docs/BACKEND_CONTRACT.md, "Toolbars"): the same `EDIT`, with
//! what the user has in it, and the keyboard on the same item.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Mutation, NativeToolbar, NativeToolbarItem, ToolbarItemId, ToolbarItemKind, WindowId,
};
use aluminium_core::tree::composite::Value;
use aluminium_core::tree::{NodeId, Op};
use aluminium_core::MenuPresentation;

use super::driver::Win32TestDriver;
use super::driver_toolbar::ToolbarFocus;
use super::tests::{serial, start, SETTLE};
use super::tests_command_bar::{items, W};
use crate::command_bar_logic::Slot;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetActiveWindow};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SendMessageW, WM_CHAR};

#[path = "../../../aluminium-core/tests/common/split_toolbar.rs"]
mod split_toolbar;
use split_toolbar::{app, client_ops, FIELDS, HEIGHT, NARROW, SHOW_SIDEBAR, TINY, WIDE};

/// Search item `item`'s `EDIT`, and whether an input method composes in it.
fn field(driver: &Win32TestDriver, item: ToolbarItemId) -> (HWND, bool) {
    let st = driver.session().shared.state.borrow();
    let bar = st.shell.windows[&W.0].bar.as_ref().expect("a command bar");
    let field = bar.field(item).expect("a search field");
    (field.edit, field.composing)
}

/// Too narrow for one search field beside the other's button and "…".
const TINIEST: f32 = 160.0;

/// Whether search item `item`'s field shows, not its button.
fn is_open(driver: &Win32TestDriver, item: ToolbarItemId) -> bool {
    let st = driver.session().shared.state.borrow();
    let bar = st.shell.windows[&W.0].bar.as_ref().expect("a command bar");
    let index = bar.index_of(item).expect("an item");
    bar.layout.slot_of(index)
        == Some(Slot::Search {
            index,
            collapsed: false,
        })
}

/// The next character the user types, to whatever has the focus.
fn type_next(driver: &mut Win32TestDriver, letter: char) {
    // SAFETY: a query, and a post to a live window of this thread.
    unsafe {
        let focus = GetFocus();
        let key = WPARAM(letter as usize);
        PostMessageW(Some(focus), WM_CHAR, key, LPARAM(1)).unwrap();
    }
    driver.pump(SETTLE);
}

/// The bar's items by title or prompt.
fn names(driver: &Win32TestDriver) -> Vec<String> {
    let st = driver.session().shared.state.borrow();
    let bar = st.shell.windows[&W.0].bar.as_ref().expect("a command bar");
    let names = bar.items.iter().map(|i| match &i.kind {
        ToolbarItemKind::Search { placeholder } => placeholder.clone(),
        _ => i.title.clone(),
    });
    names.collect()
}

fn select(edit: HWND, from: usize, to: isize) {
    // SAFETY: a message to a live control of this thread.
    unsafe { SendMessageW(edit, EM_SETSEL, Some(WPARAM(from)), Some(LPARAM(to))) };
}

fn selection(edit: HWND) -> (u32, u32) {
    let (mut from, mut to) = (0u32, 0u32);
    // SAFETY: as above; both are valid for writes during the call.
    unsafe {
        SendMessageW(
            edit,
            EM_GETSEL,
            Some(WPARAM(&mut from as *mut u32 as usize)),
            Some(LPARAM(&mut to as *mut u32 as isize)),
        )
    };
    (from, to)
}

/// Typed text, the selection, the focus and an unfinished composition stay
/// while Show Sidebar comes and goes, in a window built in Rust and in an
/// ops client's; a field without room collapses to its button at the same
/// time, and has its text when it is back.
#[test]
fn a_toolbar_search_keeps_its_field_while_the_sidebar_collapses() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    for client in [false, true] {
        let mut driver = start(app(client));
        if client {
            driver.core().apply_ops(&client_ops()).expect("the ops");
            let batch = driver.core().flush();
            super::batch::apply_batch(&driver.session().shared.shell.shared, batch).expect("apply");
            driver.pump(SETTLE);
        }
        assert_eq!(names(&driver), FIELDS, "client: {client}");
        let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
        let find = ids[1];
        let edits = [ids[0], find].map(|id| field(&driver, id).0);
        driver
            .type_in_toolbar_search(W, find, "unsent draft")
            .unwrap();
        select(edits[1], 2, 6);

        let resize = |driver: &mut Win32TestDriver, width: f32| {
            driver.resize_window(W, width, HEIGHT).unwrap();
            driver.pump(SETTLE);
            let what = format!("client: {client}, {width}");
            let mut expected = FIELDS.to_vec();
            if width < WIDE {
                expected.insert(0, SHOW_SIDEBAR);
            }
            assert_eq!(names(driver), expected, "{what}");
            let now = [ids[0], find].map(|id| field(driver, id).0);
            assert_eq!(now, edits, "{what}: the same fields");
            let text = driver.toolbar_search_text(W, find);
            assert!(
                text.is_some_and(|t| t.starts_with("unsent draft")),
                "{what}"
            );
            what
        };
        for width in [NARROW, WIDE, NARROW] {
            let what = resize(&mut driver, width);
            assert_eq!(selection(edits[1]), (2, 6), "{what}");
            let focus = driver.toolbar_focus(W);
            assert_eq!(focus, Some(ToolbarFocus::SearchField(find)), "{what}");
        }

        select(edits[1], 12, 12);
        driver
            .compose_in_toolbar_search(W, find, "unsent draftni")
            .unwrap();
        for width in [WIDE, NARROW] {
            let what = resize(&mut driver, width);
            assert!(field(&driver, find).1, "{what}: the composition goes on");
            let text = driver.toolbar_search_text(W, find);
            assert_eq!(text.as_deref(), Some("unsent draftni"), "{what}");
        }
        driver
            .end_toolbar_composition(W, find, None, "unsent draft")
            .unwrap();

        // No room for both fields: the one with the keyboard stays open.
        resize(&mut driver, WIDE);
        driver.focus_search(W, find).unwrap();
        let what = resize(&mut driver, TINY);
        let focus = driver.toolbar_focus(W);
        assert_eq!(focus, Some(ToolbarFocus::SearchField(find)), "{what}");
        assert!(is_open(&driver, find) && !is_open(&driver, ids[0]));
        // Nor for that one beside the buttons: the keyboard goes to the button of the
        // same item, though Show Sidebar comes in front of it.
        resize(&mut driver, WIDE);
        resize(&mut driver, TINIEST);
        let focus = driver.toolbar_focus(W);
        assert_eq!(focus, Some(ToolbarFocus::Item(find)), "client: {client}");
        resize(&mut driver, WIDE);
        let text = driver.toolbar_search_text(W, find);
        assert_eq!(text.as_deref(), Some("unsent draft"));
        assert!(driver.take_error().is_none());
    }
}

/// Show Sidebar comes in a window with room for two search fields but not
/// for the button as well, because the client changes the limit or because
/// the window narrows by a point: the field with the focus stays open,
/// whichever it is, and takes the next character.
#[test]
fn the_next_character_after_show_sidebar_comes_goes_to_the_focused_field() {
    let _serial = serial();
    let limit = |width: f64| Op::SetCompositeProp {
        id: NodeId(1),
        name: "collapseBelow".into(),
        value: Value::Number(width),
    };
    for resized in [false, true] {
        for focused in [0, 1] {
            let what = format!("resized: {resized}, field {focused}");
            let mut driver = start(app(true));
            let apply = |driver: &mut Win32TestDriver, ops: &[Op]| {
                driver.core().apply_ops(ops).expect("the ops");
                let batch = driver.core().flush();
                super::batch::apply_batch(&driver.session().shared.shell.shared, batch)
                    .expect("apply");
                driver.pump(SETTLE);
            };
            let mut ops = client_ops();
            ops.push(limit(if resized { 361.0 } else { 300.0 }));
            apply(&mut driver, &ops);
            let width = if resized { 361.0 } else { 360.0 };
            driver.resize_window(W, width, HEIGHT).unwrap();
            assert_eq!(names(&driver), FIELDS, "{what}");
            let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
            assert!(ids.iter().all(|id| is_open(&driver, *id)), "{what}");
            let (item, other) = (ids[focused], ids[1 - focused]);
            driver.type_in_toolbar_search(W, item, "draf").unwrap();
            if resized {
                driver.resize_window(W, 360.0, HEIGHT).unwrap();
            } else {
                apply(&mut driver, &[limit(480.0)]);
            }
            type_next(&mut driver, 't');
            assert_eq!(names(&driver)[0], SHOW_SIDEBAR, "{what}");
            assert!(is_open(&driver, item), "{what}");
            assert!(!is_open(&driver, other), "{what}");
            let focus = driver.toolbar_focus(W);
            assert_eq!(focus, Some(ToolbarFocus::SearchField(item)), "{what}");
            let text = driver.toolbar_search_text(W, item);
            assert_eq!(text.as_deref(), Some("draft"), "{what}");
            assert!(driver.take_error().is_none(), "{what}");
        }
    }
}

/// An inactive window's field gets the keyboard back with the window: it is
/// the last to collapse too, and where it has to, its button gets it.
#[test]
fn an_inactive_windows_field_is_the_last_to_collapse_too() {
    let _serial = serial();
    let other = Window::new("Other", || Text::new("x").into()).size(300.0, 200.0);
    let mut driver = start(app(false).window(other));
    let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
    let find = ids[1];
    let activate = |driver: &mut Win32TestDriver, window| {
        let hwnd = driver.window_hwnd(window).expect("a window");
        // SAFETY: a live window of this thread.
        unsafe { SetActiveWindow(hwnd) }.unwrap();
        driver.pump(SETTLE);
    };
    for (width, expected) in [
        (TINY, ToolbarFocus::SearchField(find)),
        (TINIEST, ToolbarFocus::Item(find)),
    ] {
        driver.resize_window(W, WIDE, HEIGHT).unwrap();
        driver.focus_search(W, find).unwrap();
        activate(&mut driver, WindowId(2));
        assert_eq!(driver.toolbar_focus(W), None, "{width}");
        driver.resize_window(W, width, HEIGHT).unwrap();
        assert_eq!(driver.toolbar_focus(W), None, "{width}: still inactive");
        activate(&mut driver, W);
        assert_eq!(driver.toolbar_focus(W), Some(expected), "{width}");
    }
    assert!(driver.take_error().is_none());
}

/// The contract beyond what the core does today: an item in front of one
/// that stays and one behind it change places while it has the focus, it
/// takes a new prompt, and what is left out goes.
#[test]
fn a_toolbar_item_that_stays_takes_its_new_place_and_properties() {
    let _serial = serial();
    let mut driver =
        start(App::new().window(Window::new("Items", || Text::new("x").into()).size(900.0, 240.0)));
    let button = |id, title: &str| NativeToolbarItem::new(ToolbarItemId(id), title);
    let find = ToolbarItemId(902);
    let search = |prompt: &str| {
        let mut item = button(find.0, "");
        item.kind = ToolbarItemKind::Search {
            placeholder: prompt.into(),
        };
        item
    };
    let set = |driver: &mut Win32TestDriver, items: Vec<NativeToolbarItem>| {
        let mut toolbar = NativeToolbar::new(items);
        toolbar.overflow = MenuPresentation::Native;
        let batch = vec![Mutation::SetToolbar {
            window: W,
            toolbar: Some(toolbar),
        }];
        super::batch::apply_batch(&driver.session().shared.shell.shared, batch).expect("apply");
        driver.pump(SETTLE);
    };
    let first = [button(901, "Back"), search("Find"), button(903, "Send")];
    set(&mut driver, first.to_vec());
    let edit = field(&driver, find).0;
    driver
        .type_in_toolbar_search(W, find, "unsent draft")
        .unwrap();
    select(edit, 2, 6);
    let editing = |driver: &Win32TestDriver, what: &str| {
        assert_eq!(field(driver, find).0, edit, "{what}");
        assert_eq!(selection(edit), (2, 6), "{what}");
        let text = driver.toolbar_search_text(W, find);
        assert_eq!(text.as_deref(), Some("unsent draft"), "{what}");
        let focus = driver.toolbar_focus(W);
        assert_eq!(focus, Some(ToolbarFocus::SearchField(find)), "{what}");
    };
    set(&mut driver, first.to_vec());
    editing(&driver, "the same items");
    let mut send = button(903, "Send now");
    send.enabled = false;
    let changed = vec![
        send,
        button(905, "New"),
        search("Search"),
        button(901, "Back"),
    ];
    set(&mut driver, changed);
    assert_eq!(names(&driver), ["Send now", "New", "Search", "Back"]);
    editing(&driver, "another order");

    // The keyboard on a button stays on it, wherever it goes.
    let slot = {
        let mut st = driver.session().shared.state.borrow_mut();
        let bar = st.shell.windows.get_mut(&W.0).and_then(|w| w.bar.as_mut());
        let bar = bar.expect("a command bar");
        bar.focus = Some(Slot::Item(3));
        bar.items[3].id
    };
    set(
        &mut driver,
        vec![button(901, "Back"), search("Search"), button(906, "Next")],
    );
    {
        let st = driver.session().shared.state.borrow();
        let bar = st.shell.windows[&W.0].bar.as_ref().expect("a command bar");
        assert_eq!(bar.focus, Some(Slot::Item(0)));
        assert_eq!(bar.items[0].id, slot);
    }
    editing(&driver, "a shorter one");
    assert!(driver.take_error().is_none());
}

//! Native tests for the command bar's items that stay when the toolbar
//! changes (docs/BACKEND_CONTRACT.md, "Toolbars"): the same `EDIT`, with
//! what the user has in it, and the keyboard on the same item.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Mutation, NativeToolbar, NativeToolbarItem, ToolbarItemId, ToolbarItemKind,
};
use aluminium_core::MenuPresentation;

use super::driver::Win32TestDriver;
use super::driver_toolbar::ToolbarFocus;
use super::tests::{serial, start, SETTLE};
use super::tests_command_bar::{items, W};
use crate::command_bar_logic::Slot;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

#[path = "../../../aluminium-core/tests/common/split_toolbar.rs"]
mod split_toolbar;
use split_toolbar::{app, client_ops, FIELDS, HEIGHT, NARROW, SHOW_SIDEBAR, TINY, WIDE};

/// Search item `item`'s `EDIT`, and whether an input method composes in it.
fn field(driver: &Win32TestDriver, item: ToolbarItemId) -> (HWND, bool) {
    let st = driver.session().shared.state.borrow();
    let bar = st.windows[&W.0].bar.as_ref().expect("a command bar");
    let field = bar.field(item).expect("a search field");
    (field.edit, field.composing)
}

/// The bar's items by title or prompt.
fn names(driver: &Win32TestDriver) -> Vec<String> {
    let st = driver.session().shared.state.borrow();
    let bar = st.windows[&W.0].bar.as_ref().expect("a command bar");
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
    for client in [false, true] {
        let mut driver = start(app(client));
        if client {
            driver.core().apply_ops(&client_ops()).expect("the ops");
            let batch = driver.core().flush();
            super::dispatch::apply_batch(&driver.session().shared, batch).expect("apply");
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

        // No room for the fields: the keyboard goes to the button of the
        // same item, though Show Sidebar comes in front of it.
        resize(&mut driver, WIDE);
        driver.focus_search(W, find).unwrap();
        resize(&mut driver, TINY);
        let focus = driver.toolbar_focus(W);
        assert_eq!(focus, Some(ToolbarFocus::Item(find)), "client: {client}");
        resize(&mut driver, WIDE);
        let text = driver.toolbar_search_text(W, find);
        assert_eq!(text.as_deref(), Some("unsent draft"));
        assert!(driver.take_error().is_none());
    }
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
        super::dispatch::apply_batch(&driver.session().shared, batch).expect("apply");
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
        let bar = st.windows.get_mut(&W.0).and_then(|w| w.bar.as_mut());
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
        let bar = st.windows[&W.0].bar.as_ref().expect("a command bar");
        assert_eq!(bar.focus, Some(Slot::Item(0)));
        assert_eq!(bar.items[0].id, slot);
    }
    editing(&driver, "a shorter one");
    assert!(driver.take_error().is_none());
}

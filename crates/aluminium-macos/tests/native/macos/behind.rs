//! A dialog has the keyboard: nothing the user does with it reaches what is
//! behind the dialog, whichever way AppKit would take it there.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{msg_send, sel, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSTextView, NSWindow};
use objc2_foundation::{NSRange, NSString};

use super::common::{driver, make_key, only, SETTLE};
use super::focus::{labelled, one_row, place, press, with_search, COMMAND, PLAIN};

pub const TESTS: &[(&str, fn())] = &[
    (
        "behind::keys_do_nothing_behind_a_dialog",
        keys_do_nothing_behind_a_dialog,
    ),
    (
        "behind::what_the_user_types_goes_to_the_dialogs_field",
        what_the_user_types_goes_to_the_dialogs_field,
    ),
    (
        "behind::the_menu_and_an_input_method_reach_nothing_behind_a_dialog",
        the_menu_and_an_input_method_reach_nothing_behind_a_dialog,
    ),
    (
        "behind::the_focus_comes_back_with_its_selection",
        the_focus_comes_back_with_its_selection,
    ),
    (
        "behind::a_field_disabled_behind_a_dialog_has_lost_the_focus",
        a_field_disabled_behind_a_dialog_has_lost_the_focus,
    ),
    (
        "behind::the_app_and_its_menu_keep_their_shortcuts",
        the_app_and_its_menu_keep_their_shortcuts,
    ),
    (
        "behind::a_dialogs_buttons_in_a_table_have_their_keys",
        a_dialogs_buttons_in_a_table_have_their_keys,
    ),
    (
        "behind::only_the_rows_in_view_have_their_keys",
        only_the_rows_in_view_have_their_keys,
    ),
    (
        "behind::a_page_behind_a_dialog_has_no_key",
        a_page_behind_a_dialog_has_no_key,
    ),
];

const OPTION: NSEventModifierFlags = NSEventModifierFlags::Option;

/// A window with `behind`, its first control focused as a click does it, then
/// a dialog over it: `content` and a "Done" button that closes it.
fn covered(
    behind: impl Fn() -> View + 'static,
    content: impl Fn() -> View + 'static,
) -> (MacosTestDriver, Retained<NSWindow>) {
    let content = Rc::new(content);
    let mut driver = driver(with_search(move || {
        let content = content.clone();
        let open = Button::new("Open").on_click(move || {
            let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
            let (content, close) = (content.clone(), shown.clone());
            let handle = show_modal_overlay(OverlayPlacement::Center, move || {
                let close = close.clone();
                let done = Button::new("Done").on_click(move || {
                    let handle = close.borrow_mut().take();
                    handle.expect("the dialog").close();
                });
                Column::new().child(content()).child(done).into()
            });
            *shown.borrow_mut() = Some(handle);
        });
        Column::new().child(behind()).child(open).into()
    }));
    let window = make_key(&mut driver, WindowId(1));
    (driver, window)
}

fn click(driver: &mut MacosTestDriver, button: &str) {
    let id = super::common::find_text(driver, button);
    driver.perform(id, NativeAction::Click);
    driver.pump(SETTLE);
}

/// The user clicks into the control labelled `name`.
fn enter(driver: &mut MacosTestDriver, window: &NSWindow, name: &str) -> WidgetId {
    let id = labelled(driver, name);
    let view = driver.input_view(id).expect("its view");
    window.makeFirstResponder(Some(&view));
    driver.pump(SETTLE);
    id
}

fn text(driver: &MacosTestDriver, name: &str) -> String {
    let id = labelled(driver, name);
    driver.snapshot(id).unwrap().text.unwrap_or_default()
}

fn nothing_focused(window: &NSWindow) -> bool {
    let first = window.firstResponder().expect("a first responder");
    std::ptr::eq(Retained::as_ptr(&first).cast(), window)
}

fn field(name: &'static str) -> TextInput {
    let text = signal(name.to_string());
    TextInput::new()
        .a11y_label(name)
        .text(move || text.get())
        .on_input(move |to| text.set(to))
}

/// Every kind of key a text field takes, and AppKit's code for it.
const KEYS: [(&str, u16, NSEventModifierFlags); 14] = [
    ("x", 7, PLAIN),
    (" ", 49, PLAIN),
    ("å", 0, OPTION),
    // A dead key has no characters of its own.
    ("", 14, OPTION),
    ("\u{7f}", 51, PLAIN),
    ("\u{f728}", 117, PLAIN),
    ("\u{f702}", 123, PLAIN),
    ("\u{f703}", 124, PLAIN),
    ("\u{f72b}", 119, PLAIN),
    ("a", 0, COMMAND),
    ("x", 7, COMMAND),
    ("v", 9, COMMAND),
    ("k", 40, NSEventModifierFlags::Control),
    ("\t", 48, PLAIN),
];

/// A dialog without a place for text: a key of any kind changes nothing,
/// neither in the field that had the focus as it opened, nor in one focused
/// behind it since, nor in the toolbar's search field.
fn keys_do_nothing_behind_a_dialog() {
    let behind = || Column::new().child(field("one")).child(field("two")).into();
    let (mut driver, window) = covered(behind, || Text::new("Notice").into());
    enter(&mut driver, &window, "one");
    click(&mut driver, "Open");
    for again in [false, true] {
        if again {
            enter(&mut driver, &window, "two");
        }
        for (characters, code, flags) in KEYS {
            press(&mut driver, &window, characters, code, flags);
            let texts = ["one", "two"].map(|name| text(&driver, name));
            assert_eq!(texts, ["one", "two"], "{characters:?} {flags:?}");
            assert!(nothing_focused(&window), "{characters:?} {flags:?}");
        }
    }

    let toolbar = window.toolbar().expect("a toolbar");
    let search = toolbar.items().iter().find_map(|item| {
        let item = item.downcast::<objc2_app_kit::NSSearchToolbarItem>().ok()?;
        Some(item.searchField())
    });
    let search = search.expect("a search field");
    window.makeFirstResponder(Some(&search));
    driver.pump(SETTLE);
    press(&mut driver, &window, "x", 7, PLAIN);
    assert_eq!(search.stringValue().to_string(), "");
    assert!(nothing_focused(&window));
}

/// What writes goes to the dialog's first field that takes text, at the end
/// of what is there; what deletes or moves the caret does nothing. Tab goes to
/// the first control, and Shift-Tab to the last.
fn what_the_user_types_goes_to_the_dialogs_field() {
    let content = || {
        let off = field("off").enabled(false);
        let table = one_row(vec![Rc::new(|| field("name").into())]);
        let table = Column::new().width(300.0).height(120.0).child(table);
        let column = Column::new().child(Checkbox::new("Box").a11y_label("box"));
        column.child(off).child(table).child(field("next")).into()
    };
    for (characters, code, flags) in KEYS {
        let (mut driver, window) = covered(|| field("behind").into(), content);
        enter(&mut driver, &window, "behind");
        click(&mut driver, "Open");
        press(&mut driver, &window, characters, code, flags);
        assert_eq!(text(&driver, "behind"), "behind", "{characters:?}");
        assert_eq!(text(&driver, "next"), "next", "{characters:?}");
        let name = text(&driver, "name");
        let written = match (characters, flags) {
            ("\t", _) => {
                // AppKit passes a checkbox by without Full Keyboard Access.
                let at = place(&driver, &window);
                assert!(["box", "table"].contains(&at.as_str()), "{at}");
                false
            }
            // Whatever the user of this machine has copied: say none of it.
            ("v", COMMAND) => {
                assert!(name.starts_with("name"), "something was replaced");
                true
            }
            // A dead key writes with the next one.
            ("", _) => true,
            ("x" | " " | "å", PLAIN | OPTION) => {
                assert_eq!(name, format!("name{characters}"));
                true
            }
            _ => {
                assert_eq!(name, "name", "{characters:?} {flags:?}");
                false
            }
        };
        if written {
            assert_eq!(place(&driver, &window), "name", "{characters:?}");
        } else if characters != "\t" {
            assert!(nothing_focused(&window), "{characters:?} {flags:?}");
        }
    }
    // Back, from nothing: to the last control. "Done" is one with Full
    // Keyboard Access.
    let (mut driver, window) = covered(|| field("behind").into(), content);
    click(&mut driver, "Open");
    let shift = NSEventModifierFlags::Shift;
    press(&mut driver, &window, "\u{19}", 48, shift);
    let at = place(&driver, &window);
    assert!(["next", "a Button"].contains(&at.as_str()), "{at}");
}

/// The Edit menu's items, chosen with the pointer, find no field, and what an
/// input method was composing behind the dialog is over.
fn the_menu_and_an_input_method_reach_nothing_behind_a_dialog() {
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let actions: [Sel; 4] = [sel!(paste:), sel!(cut:), sel!(copy:), sel!(selectAll:)];
    let (mut driver, window) = covered(|| field("behind").into(), || field("name").into());
    enter(&mut driver, &window, "behind");
    // SAFETY: a standard selector; nothing is sent.
    let target = |action: Sel| unsafe { app.targetForAction(action) };
    assert!(actions.into_iter().all(|action| target(action).is_some()));
    let editor = window.firstResponder().unwrap();
    let editor = editor.downcast::<NSTextView>().expect("the field editor");
    let marked = NSString::from_str("に");
    // SAFETY: the NSTextInputClient method an input method calls.
    unsafe {
        let _: () = msg_send![
            &*editor,
            setMarkedText: &*marked,
            selectedRange: NSRange::new(1, 0),
            replacementRange: NSRange::new(6, 0)
        ];
    }
    driver.pump(SETTLE);
    let composed = text(&driver, "behind");
    click(&mut driver, "Open");
    assert!(nothing_focused(&window));
    for action in actions {
        assert!(target(action).is_none(), "{action:?}");
    }
    press(&mut driver, &window, "x", 7, PLAIN);
    assert_eq!(text(&driver, "name"), "namex");
    assert_eq!(text(&driver, "behind"), composed);
}

/// The field has the focus for the app all along, and again for AppKit once
/// the dialog is gone, with what was selected in it.
fn the_focus_comes_back_with_its_selection() {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let hears = heard.clone();
    let behind = move || {
        let hears = hears.clone();
        let field = field("behind").on_focus(move |has| hears.borrow_mut().push(has));
        Column::new().child(field).into()
    };
    let (mut driver, window) = covered(behind, || Text::new("Notice").into());
    let id = enter(&mut driver, &window, "behind");
    let editor = |window: &NSWindow| {
        let first = window.firstResponder().unwrap();
        first.downcast::<NSTextView>().expect("the field editor")
    };
    editor(&window).setSelectedRange(NSRange::new(2, 3));
    click(&mut driver, "Open");
    press(&mut driver, &window, "x", 7, PLAIN);
    assert!(driver.snapshot(id).unwrap().focused);
    assert_eq!(*heard.borrow(), [true]);
    click(&mut driver, "Done");
    assert_eq!(editor(&window).selectedRange(), NSRange::new(2, 3));
    press(&mut driver, &window, "y", 16, PLAIN);
    assert_eq!(text(&driver, "behind"), "beyd");
    assert_eq!(*heard.borrow(), [true]);
}

/// Disabled while a dialog is over it, the field has lost the focus, and does
/// not have it back once it is enabled.
fn a_field_disabled_behind_a_dialog_has_lost_the_focus() {
    let enabled = signal(true);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let hears = heard.clone();
    let behind = move || {
        let hears = hears.clone();
        let field = field("behind").enabled(enabled);
        let field = field.on_focus(move |has| hears.borrow_mut().push(has));
        Column::new().child(field).into()
    };
    let content = move || {
        let switch = Button::new("Switch").on_click(move || enabled.update(|on| *on = !*on));
        switch.into()
    };
    let (mut driver, window) = covered(behind, content);
    let id = enter(&mut driver, &window, "behind");
    click(&mut driver, "Open");
    click(&mut driver, "Switch");
    assert_eq!(*heard.borrow(), [true, false]);
    click(&mut driver, "Switch");
    assert!(!driver.snapshot(id).unwrap().focused);
    assert_eq!(*heard.borrow(), [true, false]);
}

/// A key of the app's menu runs over a dialog as before; the key of a button
/// behind it does not.
fn the_app_and_its_menu_keep_their_shortcuts() {
    let chosen = signal(Vec::<&'static str>::new());
    let app = App::new()
        .menu_bar(move || {
            let item = MenuItem::new("Refresh", move || chosen.update(|all| all.push("menu")));
            let item = item.shortcut(Shortcut::primary('r'));
            MenuBar::new().menu(Menu::new("Extra").item(item))
        })
        .window(Window::new("Keys", move || {
            show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
            let button = Button::new("Behind").shortcut(Shortcut::primary('b'));
            let button = button.on_click(move || chosen.update(|all| all.push("button")));
            Column::new().child(field("behind")).child(button).into()
        }));
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    enter(&mut driver, &window, "behind");
    press(&mut driver, &window, "r", 15, COMMAND);
    press(&mut driver, &window, "b", 11, COMMAND);
    assert_eq!(chosen.get_untracked(), ["menu"]);
    assert_eq!(text(&driver, "behind"), "behind");
}

/// The keys of a dialog's buttons, and what they pressed.
fn pressed_by_keys(
    driver: &mut MacosTestDriver,
    window: &NSWindow,
    pressed: Signal<Vec<String>>,
) -> Vec<String> {
    pressed.set(Vec::new());
    press(driver, window, "j", 38, COMMAND);
    press(driver, window, "\r", 36, PLAIN);
    press(driver, window, "\u{1b}", 53, PLAIN);
    pressed.get_untracked()
}

/// Buttons in a row of a table answer their shortcut, Return and Escape as
/// beside it, in a dialog and without one.
fn a_dialogs_buttons_in_a_table_have_their_keys() {
    let pressed = signal(Vec::<String>::new());
    let content = move || {
        let push = move |s: &'static str| move || pressed.update(|all| all.push(s.into()));
        let accept = move || {
            let button = Button::new("Accept").role(ButtonRole::Default);
            button
                .shortcut(Shortcut::primary('j'))
                .on_click(push("accept"))
                .into()
        };
        let cancel = move || {
            let button = Button::new("Leave").role(ButtonRole::Cancel);
            button.on_click(push("cancel")).into()
        };
        let row = one_row(vec![
            Rc::new(|| field("name").into()),
            Rc::new(accept),
            Rc::new(cancel),
        ]);
        Column::new().width(500.0).height(120.0).child(row).into()
    };
    let (mut driver, window) = covered(content, || Text::new("Notice").into());
    let keys = pressed_by_keys(&mut driver, &window, pressed);
    assert_eq!(keys, ["accept", "accept", "cancel"], "in the window");
    click(&mut driver, "Open");
    let keys = pressed_by_keys(&mut driver, &window, pressed);
    assert!(keys.is_empty(), "behind the dialog: {keys:?}");
    drop(driver);

    let (mut driver, window) = covered(|| field("behind").into(), content);
    click(&mut driver, "Open");
    let keys = pressed_by_keys(&mut driver, &window, pressed);
    assert_eq!(keys, ["accept", "accept", "cancel"], "nothing focused");
    enter(&mut driver, &window, "name");
    let keys = pressed_by_keys(&mut driver, &window, pressed);
    assert_eq!(keys, ["accept", "accept", "cancel"], "from the row");
}

/// Of a long table whose rows all have the same keys, the first row the user
/// sees has them: in the order shown, sorted and scrolled.
fn only_the_rows_in_view_have_their_keys() {
    use aluminium_core::components::content::{Cell, Table, TableColumn};
    let pressed = signal(Vec::<String>::new());
    let backwards = signal(false);
    let app = App::new().window(
        Window::new("Rows", move || {
            let button = move |i: &u32| {
                let i = *i;
                Cell::view(move || {
                    let button = Button::new(format!("Row {i}")).role(ButtonRole::Default);
                    let button = button.shortcut(Shortcut::primary('j'));
                    button.on_click(move || pressed.update(|all| all.push(i.to_string())))
                })
            };
            let rows = move || {
                let rows = 0..200u32;
                if backwards.get() {
                    rows.rev().collect()
                } else {
                    rows.collect::<Vec<_>>()
                }
            };
            Table::new(rows, |i: &u32| *i)
                .label("table")
                .column(TableColumn::new("a", "A", button))
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    let table = only(&driver, WidgetKind::Table);
    let first = |driver: &mut MacosTestDriver| {
        pressed.set(Vec::new());
        press(driver, &window, "j", 38, COMMAND);
        press(driver, &window, "\r", 36, PLAIN);
        let pressed = pressed.get_untracked();
        assert_eq!(pressed.len(), 2, "{pressed:?}");
        assert_eq!(pressed[0], pressed[1]);
        pressed[0].parse::<u32>().unwrap()
    };
    assert_eq!(first(&mut driver), 0);
    driver.scroll_table(table, 50).unwrap();
    driver.pump(SETTLE);
    let scrolled = first(&mut driver);
    assert!((40..=50).contains(&scrolled), "row {scrolled}");
    let shown = super::common::find_text(&driver, &format!("Row {scrolled}"));
    let view = driver.view(shown).unwrap();
    assert!(
        !view.visibleRect().is_empty(),
        "row {scrolled} is not in view"
    );
    driver.core().handle().setter(&backwards).set(true);
    driver.pump(SETTLE);
    // The table kept the rows it showed in view.
    driver.scroll_table(table, 0).unwrap();
    driver.pump(SETTLE);
    assert_eq!(first(&mut driver), 199);
}

/// The page that had the focus has none of the keys while a dialog is over
/// it, and all of them again after.
fn a_page_behind_a_dialog_has_no_key() {
    const PAGE: &str = "data:text/html,<input id=i autofocus><script>\
        window.heard='';addEventListener('keydown',e=>heard+=e.key)</script>";
    let web = || WebView::new(|| PAGE.to_string()).height(100.0).into();
    let (mut driver, window) = covered(web, || Text::new("Notice").into());
    let id = only(&driver, WidgetKind::WebView);
    super::common::wait_for(&mut driver, "the page", |d| {
        d.web_view_loading(id) == Some(false)
    });
    let view = driver.view(id).unwrap();
    window.makeFirstResponder(Some(&view));
    driver.pump(SETTLE);
    let heard = |driver: &mut MacosTestDriver| {
        driver
            .evaluate_js(id, "heard", std::time::Duration::from_secs(10))
            .unwrap()
    };
    press(&mut driver, &window, "a", 0, PLAIN);
    let first = heard(&mut driver);
    assert!(first.contains('a'), "{first}");
    click(&mut driver, "Open");
    assert!(nothing_focused(&window));
    press(&mut driver, &window, "b", 11, PLAIN);
    press(&mut driver, &window, "v", 9, COMMAND);
    assert_eq!(heard(&mut driver), first);
    click(&mut driver, "Done");
    press(&mut driver, &window, "c", 8, PLAIN);
    assert_eq!(heard(&mut driver), first + "c");
}

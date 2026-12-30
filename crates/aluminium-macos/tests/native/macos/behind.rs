//! A dialog has the keyboard: nothing the user does with it reaches what is
//! behind the dialog, whichever way AppKit would take it there.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::view::{show_modal_overlay, Dyn, OverlayHandle, OverlayPlacement};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem, NSTextView, NSWindow,
};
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
        "behind::the_app_may_choose_what_has_the_focus_after",
        the_app_may_choose_what_has_the_focus_after,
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
    (
        "behind::undo_and_redo_reach_nothing_behind_a_dialog",
        undo_and_redo_reach_nothing_behind_a_dialog,
    ),
    (
        "behind::a_dialogs_field_undoes_its_own_edits_only",
        a_dialogs_field_undoes_its_own_edits_only,
    ),
    (
        "behind::an_undo_the_app_did_not_ask_for_is_reported",
        an_undo_the_app_did_not_ask_for_is_reported,
    ),
    (
        "behind::a_text_the_app_sets_has_no_old_edits_to_undo",
        a_text_the_app_sets_has_no_old_edits_to_undo,
    ),
    (
        "behind::the_app_answers_a_grouped_undo_once_it_is_done",
        the_app_answers_a_grouped_undo_once_it_is_done,
    ),
    (
        "behind::undo_leaves_a_page_behind_a_dialog_alone",
        undo_leaves_a_page_behind_a_dialog_alone,
    ),
    (
        "behind::what_is_typed_goes_after_the_text_of_every_kind_of_field",
        what_is_typed_goes_after_the_text_of_every_kind_of_field,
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

/// What the app asks for behind a dialog that never has the focus has it once
/// that is gone, and not before.
fn the_app_may_choose_what_has_the_focus_after() {
    let wanted = FocusHandle::new();
    let bound = wanted.clone();
    let behind = move || {
        let second = field("second").focus_handle(&bound);
        Column::new().child(field("behind")).child(second).into()
    };
    let content = move || {
        let wanted = wanted.clone();
        Button::new("Ask").on_click(move || wanted.focus()).into()
    };
    let (mut driver, window) = covered(behind, content);
    let first = enter(&mut driver, &window, "behind");
    click(&mut driver, "Open");
    click(&mut driver, "Ask");
    assert!(nothing_focused(&window));
    assert!(driver.snapshot(first).unwrap().focused);
    click(&mut driver, "Done");
    let second = labelled(&driver, "second");
    assert!(driver.snapshot(second).unwrap().focused);
    press(&mut driver, &window, "x", 7, PLAIN);
    assert_eq!(text(&driver, "second"), "x");
    assert_eq!(text(&driver, "behind"), "behind");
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

fn area(name: &'static str, text: Signal<String>) -> TextArea {
    TextArea::new().a11y_label(name).bind(text)
}

/// The ways to Undo and Redo.
#[derive(Clone, Copy, Debug)]
enum Sender {
    Key,
    /// The Edit menu's item, when it is enabled.
    Menu,
    /// The action sent up the responder chain, as the Touch Bar does it.
    Action,
}

const SENDERS: [Sender; 3] = [Sender::Key, Sender::Menu, Sender::Action];

/// An Edit menu as the user opens it: whether Undo or Redo is enabled, and
/// the menu to choose it from.
fn edit_menu(redo: bool) -> (bool, Retained<NSMenu>) {
    let mtm = MainThreadMarker::new().unwrap();
    let menu = NSMenu::new(mtm);
    let action = if redo { sel!(redo:) } else { sel!(undo:) };
    let title = NSString::from_str("Edit");
    let none = NSString::new();
    // SAFETY: a standard selector with a nil target.
    let item = unsafe {
        let item = NSMenuItem::alloc(mtm);
        NSMenuItem::initWithTitle_action_keyEquivalent(item, &title, Some(action), &none)
    };
    menu.addItem(&item);
    menu.update();
    (item.isEnabled(), menu)
}

fn undo(driver: &mut MacosTestDriver, window: &NSWindow, sender: Sender, redo: bool) {
    let shift = NSEventModifierFlags::Shift;
    match sender {
        Sender::Key if redo => press(driver, window, "z", 6, COMMAND | shift),
        Sender::Key => press(driver, window, "z", 6, COMMAND),
        Sender::Menu => edit_menu(redo).1.performActionForItemAtIndex(0),
        Sender::Action => {
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            let action = if redo { sel!(redo:) } else { sel!(undo:) };
            // SAFETY: a standard action with no sender.
            unsafe { app.sendAction_to_from(action, None, None) };
        }
    }
    driver.pump(SETTLE);
}

/// Undo and Redo, however sent, change nothing behind a dialog and are
/// disabled in the menu. Once it is closed the history is as it was: one Undo
/// takes the text back for the user and the app, one Redo brings it again.
fn undo_and_redo_reach_nothing_behind_a_dialog() {
    for sender in SENDERS {
        let value = signal("seed".to_string());
        let behind = move || area("behind", value).into();
        let (mut driver, window) = covered(behind, || Text::new("Notice").into());
        let both = |driver: &MacosTestDriver| [text(driver, "behind"), value.get_untracked()];
        enter(&mut driver, &window, "behind");
        press(&mut driver, &window, "\u{f72b}", 119, PLAIN);
        press(&mut driver, &window, "x", 7, PLAIN);
        let written = both(&driver);
        assert!(written[0].contains('x') && written[0] == written[1]);
        // First with an edit to undo, then with one to do again.
        for (redo, there) in [
            (false, written.clone()),
            (true, ["seed".into(), "seed".into()]),
        ] {
            click(&mut driver, "Open");
            for redo in [false, true] {
                assert!(!edit_menu(redo).0, "{sender:?}, redo {redo}");
                undo(&mut driver, &window, sender, redo);
                assert_eq!(both(&driver), there, "{sender:?}, redo {redo}");
            }
            click(&mut driver, "Done");
            assert_eq!(both(&driver), there, "{sender:?}");
            assert!(edit_menu(redo).0 && !edit_menu(!redo).0, "{sender:?}");
            undo(&mut driver, &window, sender, redo);
            let after = if redo {
                written.clone()
            } else {
                ["seed".into(), "seed".into()]
            };
            assert_eq!(both(&driver), after, "{sender:?}, redo {redo}");
        }
    }
}

/// A field of the dialog undoes what was typed there, and then nothing more.
fn a_dialogs_field_undoes_its_own_edits_only() {
    for lines in [false, true] {
        let (value, name) = (signal("seed".to_string()), signal("name".to_string()));
        let behind = move || area("behind", value).into();
        let content = move || match lines {
            true => area("name", name).into(),
            false => TextInput::new().a11y_label("name").bind(name).into(),
        };
        let (mut driver, window) = covered(behind, content);
        enter(&mut driver, &window, "behind");
        press(&mut driver, &window, "x", 7, PLAIN);
        let written = value.get_untracked();
        assert_ne!(written, "seed");
        click(&mut driver, "Open");
        press(&mut driver, &window, "y", 16, PLAIN);
        assert_eq!(name.get_untracked(), "namey");
        assert!(edit_menu(false).0);
        for _ in 0..3 {
            undo(&mut driver, &window, Sender::Key, false);
            assert_eq!(name.get_untracked(), "name");
            assert_eq!(text(&driver, "name"), "name");
            assert_eq!(text(&driver, "behind"), written);
            assert_eq!(value.get_untracked(), written);
        }
        assert!(!edit_menu(false).0);
        undo(&mut driver, &window, Sender::Key, true);
        assert_eq!(name.get_untracked(), "namey");
        click(&mut driver, "Done");
        // The dialog's field had the focus: the core gives it back.
        assert_eq!(place(&driver, &window), "behind");
        undo(&mut driver, &window, Sender::Key, false);
        assert_eq!(text(&driver, "behind"), "seed");
        assert_eq!(value.get_untracked(), "seed");
    }
}

/// Something may still take an edit back through the text view's own history,
/// with the focus elsewhere: the app hears of it.
fn an_undo_the_app_did_not_ask_for_is_reported() {
    let value = signal("seed".to_string());
    let behind = move || area("behind", value).into();
    let (mut driver, window) = covered(behind, || Text::new("Notice").into());
    let id = enter(&mut driver, &window, "behind");
    press(&mut driver, &window, "x", 7, PLAIN);
    let written = value.get_untracked();
    click(&mut driver, "Open");
    let view = driver.input_view(id).unwrap();
    let history = view.undoManager().expect("a history");
    history.undo();
    driver.pump(SETTLE);
    assert_eq!(text(&driver, "behind"), "seed");
    assert_eq!(value.get_untracked(), "seed");
    history.redo();
    driver.pump(SETTLE);
    assert_eq!(text(&driver, "behind"), written);
    assert_eq!(value.get_untracked(), written);
}

/// Neither with nothing focused, nor from a field of the dialog.
fn undo_leaves_a_page_behind_a_dialog_alone() {
    const PAGE: &str = "data:text/html,<input id=i autofocus>";
    for with_field in [false, true] {
        let web = || WebView::new(|| PAGE.to_string()).height(100.0).into();
        let content = move || match with_field {
            true => field("name").into(),
            false => Text::new("Notice").into(),
        };
        let (mut driver, window) = covered(web, content);
        let id = only(&driver, WidgetKind::WebView);
        super::common::wait_for(&mut driver, "the page", |d| {
            d.web_view_loading(id) == Some(false)
        });
        let view = driver.view(id).unwrap();
        window.makeFirstResponder(Some(&view));
        // `autofocus` may come after the load.
        let limit = std::time::Duration::from_secs(10);
        let begun = std::time::Instant::now();
        loop {
            let ask = "i.focus(), document.hasFocus() && document.activeElement === i";
            if driver.evaluate_js(id, ask, limit).unwrap() == "true" {
                break;
            }
            assert!(begun.elapsed() < limit, "the page's input has no focus");
            driver.pump(SETTLE);
        }
        let page = |driver: &mut MacosTestDriver| {
            let limit = std::time::Duration::from_secs(10);
            driver.evaluate_js(id, "i.value", limit).unwrap()
        };
        press(&mut driver, &window, "a", 0, PLAIN);
        let written = page(&mut driver);
        assert!(written.contains('a'), "{written}");
        click(&mut driver, "Open");
        if with_field {
            press(&mut driver, &window, "x", 7, PLAIN);
            assert_eq!(text(&driver, "name"), "namex");
        }
        for _ in 0..3 {
            for sender in SENDERS {
                undo(&mut driver, &window, sender, false);
                assert_eq!(page(&mut driver), written, "{sender:?}");
            }
        }
        assert!(!edit_menu(false).0);
        if with_field {
            assert_eq!(text(&driver, "name"), "name");
        }
        click(&mut driver, "Done");
        window.makeFirstResponder(Some(&view));
        driver.pump(SETTLE);
        undo(&mut driver, &window, Sender::Key, false);
        // The page has the key first; AppKit undoes what it does not take.
        let begun = std::time::Instant::now();
        while page(&mut driver).contains('a') {
            assert!(begun.elapsed().as_secs() < 10, "the page undid nothing");
            driver.pump(SETTLE);
        }
    }
}

/// The dialog's field had something selected when it lost the focus. What is
/// typed with nothing focused goes to its end and replaces nothing.
fn what_is_typed_goes_after_the_text_of_every_kind_of_field() {
    let kinds: [(&str, &str, u16); 4] = [
        ("text", "x", 7),
        ("secure", "x", 7),
        ("number", "4", 21),
        ("area", "x", 7),
    ];
    for (kind, key, code) in kinds {
        let words = signal("before".to_string());
        let number = signal(123.0);
        let on = signal(true);
        let content = move || {
            let first: View = match kind {
                "text" => TextInput::new().a11y_label("first").bind(words).into(),
                "secure" => SecureInput::new().a11y_label("first").bind(words).into(),
                "number" => NumberInput::new(0.0, 9999.0)
                    .a11y_label("first")
                    .bind(number)
                    .into(),
                _ => area("first", words).into(),
            };
            let second = field("second").enabled(on);
            let off = Button::new("Off").on_click(move || on.set(false));
            Column::new().child(first).child(second).child(off).into()
        };
        let (mut driver, window) = covered(|| field("behind").into(), content);
        click(&mut driver, "Open");
        enter(&mut driver, &window, "first");
        let editor = window.firstResponder().unwrap();
        let editor = editor.downcast::<NSTextView>().expect("a text view");
        editor.setSelectedRange(NSRange::new(1, 2));
        enter(&mut driver, &window, "second");
        click(&mut driver, "Off");
        assert!(nothing_focused(&window), "{kind}");
        press(&mut driver, &window, key, code, PLAIN);
        assert_eq!(place(&driver, &window), "first", "{kind}");
        if kind == "number" {
            // The number is the app's once it is committed.
            press(&mut driver, &window, "\r", 36, PLAIN);
            assert_eq!(number.get_untracked(), 1234.0);
        } else {
            assert_eq!(words.get_untracked(), "beforex", "{kind}");
        }
    }
}

/// A dialog's button clears the text it covers: what was typed there before
/// is no longer something to undo, and what is typed after is. So too where
/// the app answers an edit, or an Undo, with a text of its own.
fn a_text_the_app_sets_has_no_old_edits_to_undo() {
    let value = signal("a long seed".to_string());
    let behind = move || area("behind", value).into();
    let content = move || {
        let clear = Button::new("Clear").on_click(move || value.set(String::new()));
        clear.into()
    };
    let (mut driver, window) = covered(behind, content);
    let both = |driver: &MacosTestDriver, value: Signal<String>| {
        let native = text(driver, "behind");
        assert_eq!(native, value.get_untracked());
        native
    };
    enter(&mut driver, &window, "behind");
    press(&mut driver, &window, "x", 7, PLAIN);
    click(&mut driver, "Open");
    click(&mut driver, "Clear");
    click(&mut driver, "Done");
    assert!(!edit_menu(false).0);
    undo(&mut driver, &window, Sender::Key, false);
    assert_eq!(both(&driver, value), "");
    press(&mut driver, &window, "y", 16, PLAIN);
    assert_eq!(both(&driver, value), "y");
    undo(&mut driver, &window, Sender::Key, false);
    assert_eq!(both(&driver, value), "");
    drop(driver);

    // An app that takes no text without an "x": it answers the Undo.
    let value = signal("seed".to_string());
    let behind = move || {
        let area = TextArea::new().a11y_label("behind");
        let answer = |to: String| if to.contains('x') { to } else { "-".into() };
        let area = area.text(move || value.get());
        area.on_input(move |to| value.set(answer(to))).into()
    };
    let (mut driver, window) = covered(behind, || Text::new("Notice").into());
    enter(&mut driver, &window, "behind");
    press(&mut driver, &window, "x", 7, PLAIN);
    assert!(value.get_untracked().contains('x'));
    undo(&mut driver, &window, Sender::Key, false);
    for redo in [true, false] {
        assert!(!edit_menu(redo).0, "redo {redo}");
        undo(&mut driver, &window, Sender::Key, redo);
        assert_eq!(both(&driver, value), "-");
    }
    press(&mut driver, &window, "x", 7, PLAIN);
    let written = both(&driver, value);
    assert!(written.contains('x'));
    undo(&mut driver, &window, Sender::Key, false);
    undo(&mut driver, &window, Sender::Key, true);
    assert_eq!(both(&driver, value), written);
}

/// Two edits of one event are undone together. The app hears of the whole
/// once, and what it answers with is what is there: AppKit's second edit was
/// in the middle of the text the app had taken away.
fn the_app_answers_a_grouped_undo_once_it_is_done() {
    /// What the app does with the next edit it hears of.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Answer {
        Keeps,
        Clears,
        WritesTwice,
        Removes,
    }
    use Answer::*;
    const SEED: &str = "0123456789";
    for redo in [false, true] {
        for answer in [Keeps, Clears, WritesTwice, Removes] {
            let (value, shown) = (signal(SEED.to_string()), signal(true));
            let armed = Rc::new(std::cell::Cell::new(Keeps));
            let heard = Rc::new(RefCell::new(Vec::new()));
            let (hears, arm) = (heard.clone(), armed.clone());
            let behind = move || {
                let (hears, arm) = (hears.clone(), arm.clone());
                let area = move || {
                    let (hears, arm) = (hears.clone(), arm.clone());
                    let area = TextArea::new().a11y_label("behind");
                    let area = area.text(move || value.get());
                    let area = area.on_input(move |to| {
                        hears.borrow_mut().push(to.clone());
                        value.set(to);
                        match arm.replace(Keeps) {
                            Keeps => {}
                            Clears => value.set(String::new()),
                            WritesTwice => {
                                value.set("a longer text than there was".into());
                                value.set("-".into());
                            }
                            Removes => shown.set(false),
                        }
                    });
                    area.into()
                };
                Dyn::new(move || match shown.get() {
                    true => area(),
                    false => Text::new("gone").into(),
                })
                .into()
            };
            let (mut driver, window) = covered(behind, || Text::new("Notice").into());
            enter(&mut driver, &window, "behind");
            let view = window.firstResponder().unwrap();
            let view = view.downcast::<NSTextView>().expect("a text view");
            // One event, so one group.
            for (text, at) in [("A", 10), ("B", 0)] {
                let text = NSString::from_str(text);
                // SAFETY: the NSTextInputClient method an input method calls.
                let _: () = unsafe {
                    msg_send![&*view, insertText: &*text, replacementRange: NSRange::new(at, 0)]
                };
            }
            driver.pump(SETTLE);
            assert_eq!(value.get_untracked(), "B0123456789A");
            if redo {
                undo(&mut driver, &window, Sender::Menu, false);
                assert_eq!(value.get_untracked(), SEED);
            }
            heard.borrow_mut().clear();
            armed.set(answer);
            undo(&mut driver, &window, Sender::Menu, redo);
            let whole = if redo { "B0123456789A" } else { SEED };
            assert_eq!(*heard.borrow(), [whole], "{answer:?}, redo {redo}");
            let after = match answer {
                Keeps | Removes => whole,
                Clears => "",
                WritesTwice => "-",
            };
            assert_eq!(value.get_untracked(), after, "{answer:?}, redo {redo}");
            if answer == Removes {
                continue;
            }
            assert_eq!(text(&driver, "behind"), after, "{answer:?}, redo {redo}");
            press(&mut driver, &window, "x", 7, PLAIN);
            assert!(value.get_untracked().contains('x'));
            undo(&mut driver, &window, Sender::Key, false);
            assert_eq!(text(&driver, "behind"), after, "{answer:?}, redo {redo}");
            assert_eq!(value.get_untracked(), after, "{answer:?}, redo {redo}");
        }
    }
}

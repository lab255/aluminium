//! Focus (`Focus`, `FocusChanged`) and keyboard dispatch, driven through
//! AppKit's own event delivery: key events go to `-[NSApplication
//! sendEvent:]`, focus moves with `makeFirstResponder:` as a click does.

use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::TextTabKey;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSButton, NSEvent, NSEventModifierFlags, NSEventType, NSScrollView,
    NSTextInputClient, NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSPoint, NSRange, NSString};

use super::common::{driver, find_text, make_key, only, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "focus::a_field_that_is_given_the_focus_it_has_keeps_its_selection",
        a_field_that_is_given_the_focus_it_has_keeps_its_selection,
    ),
    (
        "focus::keys_stay_inside_the_topmost_modal_surface",
        keys_stay_inside_the_topmost_modal_surface,
    ),
    (
        "focus::snapshots_report_one_focus_and_the_exposed_element",
        snapshots_report_one_focus_and_the_exposed_element,
    ),
    (
        "focus::a_request_for_a_widget_that_cannot_take_focus_is_ignored",
        a_request_for_a_widget_that_cannot_take_focus_is_ignored,
    ),
    (
        "focus::a_batch_of_focus_requests_is_applied_in_order_with_its_callbacks",
        a_batch_of_focus_requests_is_applied_in_order_with_its_callbacks,
    ),
    (
        "focus::a_number_input_whose_stepper_has_focus_is_focused",
        a_number_input_whose_stepper_has_focus_is_focused,
    ),
    (
        "focus::a_focus_request_focuses_the_widget_and_reports_it",
        a_focus_request_focuses_the_widget_and_reports_it,
    ),
    (
        "focus::the_user_moving_focus_reports_the_loss_then_the_gain",
        the_user_moving_focus_reports_the_loss_then_the_gain,
    ),
    (
        "focus::a_focus_request_in_the_loss_reply_wins",
        a_focus_request_in_the_loss_reply_wins,
    ),
    (
        "focus::a_loss_reply_that_disables_the_target_leaves_focus_cleared",
        a_loss_reply_that_disables_the_target_leaves_focus_cleared,
    ),
    (
        "focus::hiding_or_disabling_the_focused_widget_reports_the_loss",
        hiding_or_disabling_the_focused_widget_reports_the_loss,
    ),
    (
        "focus::destroying_the_focused_widget_reports_nothing",
        destroying_the_focused_widget_reports_nothing,
    ),
    (
        "focus::a_window_opens_with_nothing_focused_and_tab_starts_at_the_top",
        a_window_opens_with_nothing_focused_and_tab_starts_at_the_top,
    ),
    (
        "focus::a_key_equivalent_clicks_its_button",
        a_key_equivalent_clicks_its_button,
    ),
    (
        "focus::a_focused_text_input_keeps_its_editing_shortcuts",
        a_focused_text_input_keeps_its_editing_shortcuts,
    ),
    (
        "focus::return_submits_then_clicks_the_default_button",
        return_submits_then_clicks_the_default_button,
    ),
    (
        "focus::keys_go_to_the_input_method_while_it_composes",
        keys_go_to_the_input_method_while_it_composes,
    ),
    (
        "focus::escape_clicks_the_cancel_button_and_skips_unusable_ones",
        escape_clicks_the_cancel_button_and_skips_unusable_ones,
    ),
    (
        "focus::a_focusable_surface_reports_keys_and_space_clicks_it",
        a_focusable_surface_reports_keys_and_space_clicks_it,
    ),
    ("focus::tab_leaves_a_text_area", tab_leaves_a_text_area),
    (
        "focus::an_editor_types_tabs_and_ctrl_tab_leaves_it",
        an_editor_types_tabs_and_ctrl_tab_leaves_it,
    ),
    ("focus::tab_leaves_a_log_view", tab_leaves_a_log_view),
    (
        "focus::tab_from_an_editor_stays_in_the_modal_surface",
        tab_from_an_editor_stays_in_the_modal_surface,
    ),
    (
        "focus::tab_leaves_what_is_in_a_cell_of_a_table",
        tab_leaves_what_is_in_a_cell_of_a_table,
    ),
    (
        "focus::tab_goes_by_the_toolbars_search_field",
        tab_goes_by_the_toolbars_search_field,
    ),
    (
        "focus::a_popover_over_a_dialog_has_the_keyboard",
        a_popover_over_a_dialog_has_the_keyboard,
    ),
    (
        "focus::tab_leaves_a_date_picker_in_a_cell",
        tab_leaves_a_date_picker_in_a_cell,
    ),
    (
        "focus::tab_from_a_field_stays_in_the_modal_surface",
        tab_from_a_field_stays_in_the_modal_surface,
    ),
    (
        "focus::button_roles_are_drawn_natively",
        button_roles_are_drawn_natively,
    ),
];

/// A key-down event for the key window.
pub fn key(
    window: &NSWindow,
    characters: &str,
    key_code: u16,
    flags: NSEventModifierFlags,
) -> Retained<NSEvent> {
    key_down(window, characters, key_code, flags, false)
}

/// [`key`], and whether it is the repeat of a key that is held.
pub fn key_down(
    window: &NSWindow,
    characters: &str,
    key_code: u16,
    flags: NSEventModifierFlags,
    repeats: bool,
) -> Retained<NSEvent> {
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str(characters),
        &NSString::from_str(characters),
        repeats,
        key_code,
    )
    .expect("key event")
}

/// Press a key through `-[NSApplication sendEvent:]`, the path a real key
/// press takes from the event queue.
pub fn press(
    driver: &mut MacosTestDriver,
    window: &NSWindow,
    characters: &str,
    key_code: u16,
    flags: NSEventModifierFlags,
) {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm).sendEvent(&key(window, characters, key_code, flags));
    driver.run_for(QUIET);
}

pub const PLAIN: NSEventModifierFlags = NSEventModifierFlags::empty();

/// The text of the label starting with `prefix`.
fn label(driver: &MacosTestDriver, prefix: &str) -> String {
    driver
        .widget_ids()
        .into_iter()
        .filter_map(|id| driver.snapshot(id).and_then(|s| s.text))
        .find(|t| t.starts_with(prefix))
        .unwrap_or_else(|| panic!("no label starting {prefix:?}"))
}

fn log(driver: &MacosTestDriver) -> String {
    label(driver, "Log:")
}

fn focused(driver: &MacosTestDriver) -> Option<WidgetId> {
    driver
        .widget_ids()
        .into_iter()
        .find(|&id| driver.snapshot(id).is_some_and(|s| s.focused))
}

/// The text input showing `text`'s view, made first responder as a click
/// into it would.
fn click_into(driver: &mut MacosTestDriver, window: &NSWindow, text: &str) -> WidgetId {
    let id = find_text(driver, text);
    let view = driver.input_view(id).expect("view");
    assert!(window.makeFirstResponder(Some(&view)));
    driver.pump(SETTLE);
    id
}

/// Three text inputs, "a", "b" and "c", whose focus changes are logged as
/// `a+`/`a-`. Their `on_focus(false)` runs `on_blur`.
fn logged_inputs(on_blur: fn(&str, Signal<bool>, &FocusHandle)) -> App {
    App::new().window(Window::new("Focus", move || {
        let log = signal(Vec::<String>::new());
        let b_enabled = signal(true);
        let c = FocusHandle::new();
        let input = |name: &'static str| {
            let c = c.clone();
            TextInput::new()
                .text(move || name.into())
                .on_focus(move |gained| {
                    log.update(|l| l.push(format!("{name}{}", if gained { "+" } else { "-" })));
                    if !gained {
                        on_blur(name, b_enabled, &c);
                    }
                })
        };
        Column::new()
            .child(input("a"))
            .child(input("b").enabled(b_enabled))
            .child(input("c").focus_handle(&c))
            .child(Button::new("Focus c").on_click({
                let c = c.clone();
                move || c.focus()
            }))
            .child(Text::dynamic(move || {
                format!("Log:{}", log.get().join(" "))
            }))
            .into()
    }))
}

/// `Focus` focuses the widget natively once the batch is applied, and the
/// change is reported.
fn a_focus_request_focuses_the_widget_and_reports_it() {
    let mut driver = driver(logged_inputs(|_, _, _| {}));
    let window = make_key(&mut driver, WindowId(1));
    driver.perform(find_text(&driver, "Focus c"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(find_text(&driver, "c")));
    assert!(window.isKeyWindow());
    assert_eq!(log(&driver), "Log:c+");
}

/// Clicking into a field and tabbing report each loss before the gain.
fn the_user_moving_focus_reports_the_loss_then_the_gain() {
    let mut driver = driver(logged_inputs(|_, _, _| {}));
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "a");
    press(&mut driver, &window, "\t", 48, PLAIN);
    click_into(&mut driver, &window, "c");
    assert_eq!(log(&driver), "Log:a+ a- b+ b- c+");
    assert_eq!(focused(&driver), Some(find_text(&driver, "c")));
}

/// A `Focus` in the reply to the loss beats the move in progress: the
/// original target is never reported.
fn a_focus_request_in_the_loss_reply_wins() {
    let mut driver = driver(logged_inputs(|name, _, c| {
        if name == "a" {
            c.focus();
        }
    }));
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "a");
    press(&mut driver, &window, "\t", 48, PLAIN);
    assert_eq!(log(&driver), "Log:a+ a- c+");
    assert_eq!(focused(&driver), Some(find_text(&driver, "c")));
}

/// A reply that disables the target leaves nothing focused, natively too,
/// and reports nothing for the target.
fn a_loss_reply_that_disables_the_target_leaves_focus_cleared() {
    let mut driver = driver(logged_inputs(|name, b_enabled, _| {
        if name == "a" {
            b_enabled.set(false);
        }
    }));
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "a");
    press(&mut driver, &window, "\t", 48, PLAIN);
    assert_eq!(log(&driver), "Log:a+ a-");
    assert_eq!(focused(&driver), None);
}

/// A focused widget that is hidden or disabled loses focus, reported.
fn hiding_or_disabling_the_focused_widget_reports_the_loss() {
    let mut driver = driver(logged_inputs(|_, _, _| {}));
    let window = make_key(&mut driver, WindowId(1));
    let a = click_into(&mut driver, &window, "a");
    driver.apply(vec![Mutation::SetProp {
        id: a,
        prop: Prop::Hidden(true),
    }]);
    driver.pump(SETTLE);
    assert_eq!(log(&driver), "Log:a+ a-");
    assert_eq!(focused(&driver), None);

    let b = click_into(&mut driver, &window, "b");
    driver.apply(vec![Mutation::SetProp {
        id: b,
        prop: Prop::Enabled(false),
    }]);
    driver.pump(SETTLE);
    assert_eq!(log(&driver), "Log:a+ a- b+ b-");
    assert_eq!(focused(&driver), None);
}

/// A destroyed widget's focus loss is not reported, and the next focus
/// change starts clean.
fn destroying_the_focused_widget_reports_nothing() {
    let app = App::new().window(Window::new("Destroy", || {
        let log = signal(Vec::<String>::new());
        let shown = signal(true);
        let logged = move |name: &'static str| {
            move |gained: bool| {
                log.update(|l| l.push(format!("{name}{}", if gained { "+" } else { "-" })))
            }
        };
        Column::new()
            .child(show(
                move || shown.get(),
                move || {
                    TextInput::new()
                        .text(|| "gone".into())
                        .on_focus(logged("x"))
                        .into()
                },
            ))
            .child(
                TextInput::new()
                    .text(|| "kept".into())
                    .on_focus(logged("y")),
            )
            .child(Button::new("Remove").on_click(move || shown.set(false)))
            .child(Text::dynamic(move || {
                format!("Log:{}", log.get().join(" "))
            }))
            .into()
    }));
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "gone");
    // Remove it with the field still focused, through the core.
    let remove = find_text(&driver, "Remove");
    let button = driver.view(remove).unwrap();
    // SAFETY: `performClick:` takes a nullable sender.
    unsafe {
        button
            .downcast_ref::<NSButton>()
            .unwrap()
            .performClick(None)
    };
    driver.pump(SETTLE);
    assert_eq!(log(&driver), "Log:x+");
    click_into(&mut driver, &window, "kept");
    assert_eq!(log(&driver), "Log:x+ y+");
}

/// Nothing is focused when a window opens, as in the headless reference;
/// Tab then starts at the first control in document order.
fn a_window_opens_with_nothing_focused_and_tab_starts_at_the_top() {
    let mut driver = driver(logged_inputs(|_, _, _| {}));
    let window = make_key(&mut driver, WindowId(1));
    assert_eq!(focused(&driver), None);
    assert_eq!(log(&driver), "Log:");
    press(&mut driver, &window, "\t", 48, PLAIN);
    assert_eq!(focused(&driver), Some(find_text(&driver, "a")));
    assert_eq!(log(&driver), "Log:a+");
}

/// A dialog-like window: a text input, and Save (Command-S, default),
/// Cancel (cancel role) and Select All (Command-A) buttons, each counting
/// clicks into the log.
fn dialog(save_enabled: bool, cancel_hidden: bool) -> App {
    App::new().window(Window::new("Dialog", move || {
        let log = signal(Vec::<String>::new());
        let push = move |s: &'static str| move || log.update(|l| l.push(s.into()));
        Column::new()
            .child(
                TextInput::new()
                    .text(|| "field".into())
                    .on_submit(push("submit")),
            )
            // An unusable first match is skipped for a later usable one.
            .child(
                Button::new("Hidden cancel")
                    .role(ButtonRole::Cancel)
                    .hidden(cancel_hidden)
                    .on_click(push("hidden-cancel")),
            )
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(push("cancel")),
            )
            .child(
                Button::new("Select all")
                    .shortcut(Shortcut::primary('a'))
                    .on_click(push("select-all")),
            )
            .child(
                Button::new("Save")
                    .role(ButtonRole::Default)
                    .shortcut(Shortcut::primary('s'))
                    .enabled(save_enabled)
                    .on_click(push("save")),
            )
            .child(Text::dynamic(move || {
                format!("Log:{}", log.get().join(" "))
            }))
            .into()
    }))
}

/// Command-S clicks the button whose key equivalent it is, with or
/// without a text field focused; plain S in the field is typing.
fn a_key_equivalent_clicks_its_button() {
    let mut driver = driver(dialog(true, true));
    let window = make_key(&mut driver, WindowId(1));
    press(&mut driver, &window, "s", 1, NSEventModifierFlags::Command);
    assert_eq!(log(&driver), "Log:save");
    click_into(&mut driver, &window, "field");
    press(&mut driver, &window, "s", 1, NSEventModifierFlags::Command);
    assert_eq!(log(&driver), "Log:save save");
    press(&mut driver, &window, "s", 1, PLAIN);
    assert_eq!(log(&driver), "Log:save save", "plain S is typing");
}

/// The focused text input's editing shortcuts come before key
/// equivalents: Command-A selects all in the field, and clicks the button
/// only when no text field has focus.
fn a_focused_text_input_keeps_its_editing_shortcuts() {
    let mut driver = driver(dialog(true, true));
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "field");
    press(&mut driver, &window, "a", 0, NSEventModifierFlags::Command);
    assert_eq!(log(&driver), "Log:", "the field took Command-A");
    window.makeFirstResponder(None);
    driver.pump(SETTLE);
    press(&mut driver, &window, "a", 0, NSEventModifierFlags::Command);
    assert_eq!(log(&driver), "Log:select-all");
}

/// Return in a text input reports `Submitted`, then clicks the default
/// button, in that order; a disabled default button is not clicked.
fn return_submits_then_clicks_the_default_button() {
    let mut driver = driver(dialog(true, true));
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "field");
    press(&mut driver, &window, "\r", 36, PLAIN);
    assert_eq!(log(&driver), "Log:submit save");

    let mut driver = super::common::driver(dialog(false, true));
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "field");
    press(&mut driver, &window, "\r", 36, PLAIN);
    assert_eq!(log(&driver), "Log:submit");
}

/// While an input method composes in the focused field, keys belong to it:
/// Escape and Command-S reach no button.
fn keys_go_to_the_input_method_while_it_composes() {
    let mut driver = driver(dialog(true, true));
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "field");
    let editor = window
        .firstResponder()
        .and_then(|r| r.downcast::<NSTextView>().ok())
        .expect("the field editor");
    let marked = NSString::from_str("にほ");
    // SAFETY: `setMarkedText:selectedRange:replacementRange:` is the
    // NSTextInputClient method an input method calls.
    unsafe {
        let _: () = msg_send![
            &*editor,
            setMarkedText: &*marked,
            selectedRange: NSRange::new(2, 0),
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    assert!(editor.hasMarkedText(), "the input method is composing");
    press(&mut driver, &window, "s", 1, NSEventModifierFlags::Command);
    press(&mut driver, &window, "\u{1b}", 53, PLAIN);
    assert!(!log(&driver).contains("save"), "{}", log(&driver));
    assert!(!log(&driver).contains("cancel"), "{}", log(&driver));
}

/// Escape clicks the first visible, enabled cancel button in document
/// order: a hidden one before it is passed over.
fn escape_clicks_the_cancel_button_and_skips_unusable_ones() {
    let mut driver = driver(dialog(true, true));
    let window = make_key(&mut driver, WindowId(1));
    press(&mut driver, &window, "\u{1b}", 53, PLAIN);
    assert_eq!(log(&driver), "Log:cancel");

    let mut driver = super::common::driver(dialog(true, false));
    let window = make_key(&mut driver, WindowId(1));
    press(&mut driver, &window, "\u{1b}", 53, PLAIN);
    assert_eq!(log(&driver), "Log:hidden-cancel");
}

/// A focusable surface reports every key as `KeyDown` (letters lower
/// case, Shift in the modifiers); plain Space then clicks it. Tab still
/// moves focus on.
fn a_focusable_surface_reports_keys_and_space_clicks_it() {
    let app = App::new().window(Window::new("Keys", || {
        let log = signal(Vec::<String>::new());
        Column::new()
            .child(
                Surface::new()
                    .on_click(move || log.update(|l| l.push("click".into())))
                    .on_key_down(move |key, modifiers| {
                        log.update(|l| l.push(format!("{key:?}/{}", modifiers.bits())))
                    })
                    .child(Text::new("Custom")),
            )
            .child(TextInput::new().text(|| "next".into()))
            .child(Text::dynamic(move || {
                format!("Log:{}", log.get().join(" "))
            }))
            .into()
    }));
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    let surface = only(&driver, WidgetKind::Surface);
    let view: Retained<NSView> = driver.view(surface).unwrap();
    assert!(window.makeFirstResponder(Some(&view)));
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(surface));

    press(&mut driver, &window, "K", 40, NSEventModifierFlags::Shift);
    press(&mut driver, &window, " ", 49, PLAIN);
    assert_eq!(log(&driver), "Log:Character('k')/1 Space/0 click");

    press(&mut driver, &window, "\t", 48, PLAIN);
    assert_eq!(log(&driver), "Log:Character('k')/1 Space/0 click Tab/0");
    assert_eq!(focused(&driver), Some(find_text(&driver, "next")));
}

/// The default button carries Return as its key equivalent, which AppKit
/// draws with emphasis; a destructive one has a destructive action
/// (macOS 11 and later).
fn button_roles_are_drawn_natively() {
    let app = App::new().window(Window::new("Roles", || {
        Column::new()
            .child(Button::new("OK").role(ButtonRole::Default))
            .child(Button::new("Delete").role(ButtonRole::Destructive))
            .child(Button::new("Close").role(ButtonRole::Cancel))
            .into()
    }));
    let driver = driver(app);
    let button = |text: &str| {
        driver
            .view(find_text(&driver, text))
            .unwrap()
            .downcast::<NSButton>()
            .unwrap()
    };
    assert_eq!(button("OK").keyEquivalent().to_string(), "\r");
    assert_eq!(button("Close").keyEquivalent().to_string(), "\u{1b}");
    assert_eq!(button("Delete").keyEquivalent().to_string(), "");
    // SAFETY: `hasDestructiveAction` is a BOOL property (macOS 11+, which
    // every supported test runner has).
    let destructive: bool = unsafe { msg_send![&*button("Delete"), hasDestructiveAction] };
    let ok: bool = unsafe { msg_send![&*button("OK"), hasDestructiveAction] };
    assert!(destructive && !ok);
}

/// `valid.focus()` then `disabled.focus()` in one handler: the second
/// request cannot be honoured and is ignored, as headless ignores it, so
/// the valid one wins.
fn a_request_for_a_widget_that_cannot_take_focus_is_ignored() {
    let mut driver = driver(App::new().window(Window::new("Focus", || {
        let valid = aluminium_core::FocusHandle::new();
        let disabled = aluminium_core::FocusHandle::new();
        let (v, d) = (valid.clone(), disabled.clone());
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(
                TextInput::new()
                    .text(|| "valid".into())
                    .focus_handle(&valid),
            )
            .child(
                TextInput::new()
                    .text(|| "disabled".into())
                    .enabled(false)
                    .focus_handle(&disabled),
            )
            .child(Button::new("Go").on_click(move || {
                v.focus();
                d.focus();
            }))
            .into()
    })));
    make_key(&mut driver, WindowId(1));
    driver.perform(find_text(&driver, "Go"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(find_text(&driver, "valid")));
}

/// A click asks for focus on `first`, then on `second`, and `first`'s
/// `on_focus(true)` disables `second`. As `HeadlessUi` applies them, each
/// request takes effect, callbacks included, before the next is looked
/// at: `first` gains focus and its handler runs, and the request for the
/// now-disabled `second` is ignored.
fn a_batch_of_focus_requests_is_applied_in_order_with_its_callbacks() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let app = |log: Rc<RefCell<Vec<String>>>| {
        App::new().window(Window::new("Focus", move || {
            let (first, second) = (
                aluminium_core::FocusHandle::new(),
                aluminium_core::FocusHandle::new(),
            );
            let (f, s) = (first.clone(), second.clone());
            let second_enabled = signal(true);
            let logged = |name: &'static str| {
                let log = log.clone();
                move |gained: bool| {
                    log.borrow_mut()
                        .push(format!("{name}{}", if gained { "+" } else { "-" }));
                    if name == "first" && gained {
                        second_enabled.set(false);
                    }
                }
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    TextInput::new()
                        .text(|| "first".into())
                        .focus_handle(&first)
                        .on_focus(logged("first")),
                )
                .child(
                    TextInput::new()
                        .text(|| "second".into())
                        .enabled(move || second_enabled.get())
                        .focus_handle(&second)
                        .on_focus(logged("second")),
                )
                .child(Button::new("Go").on_click(move || {
                    f.focus();
                    s.focus();
                }))
                .into()
        }))
    };

    let headless_log = Rc::new(RefCell::new(Vec::new()));
    let mut headless = aluminium_core::headless::HeadlessUi::new(app(headless_log.clone()));
    headless.click("Go");
    let expected_focus = headless
        .focused()
        .and_then(|id| headless.snapshot(id))
        .and_then(|s| s.text);
    assert_eq!(
        expected_focus.as_deref(),
        Some("first"),
        "headless reference"
    );

    let native_log = Rc::new(RefCell::new(Vec::new()));
    let mut driver = driver(app(native_log.clone()));
    make_key(&mut driver, WindowId(1));
    driver.perform(find_text(&driver, "Go"), NativeAction::Click);
    driver.pump(SETTLE);
    let actual_focus = focused(&driver)
        .and_then(|id| driver.snapshot(id))
        .and_then(|s| s.text);
    assert_eq!(actual_focus, expected_focus);
    assert_eq!(*native_log.borrow(), *headless_log.borrow());
    assert!(
        !driver
            .snapshot(find_text(&driver, "second"))
            .unwrap()
            .enabled
    );
}

/// A number input is focused whichever of its parts, the field or the
/// stepper, is the first responder.
fn a_number_input_whose_stepper_has_focus_is_focused() {
    let mut driver = driver(App::new().window(Window::new("Number", || {
        Column::new()
            .padding(16.0)
            .child(NumberInput::new(0.0, 10.0))
            .into()
    })));
    make_key(&mut driver, WindowId(1));
    let number = only(&driver, WidgetKind::NumberInput);
    let window = driver.window(WindowId(1)).unwrap();
    let stepper = driver
        .view(number)
        .unwrap()
        .subviews()
        .iter()
        .find(|v| v.downcast_ref::<objc2_app_kit::NSStepper>().is_some())
        .expect("the stepper");
    // As a click on the stepper does.
    assert!(window.makeFirstResponder(Some(&stepper)));
    driver.pump(SETTLE);
    let responder = window.firstResponder().expect("a first responder");
    assert!(
        std::ptr::eq(
            Retained::as_ptr(&responder).cast::<()>(),
            Retained::as_ptr(&stepper).cast()
        ),
        "the stepper is the first responder"
    );
    assert!(driver.snapshot(number).unwrap().focused, "stepper focused");
    assert_eq!(focused(&driver), Some(number));

    driver.perform(number, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(driver.snapshot(number).unwrap().focused, "field focused");
}

/// Snapshots agree with headless on focus: after focus moves to another
/// window only that window's widget is focused (AppKit keeps a first
/// responder in the old one), and a focused radio row makes its group
/// focused. A text input's role is its exposed element's (the cell's).
fn snapshots_report_one_focus_and_the_exposed_element() {
    let there = aluminium_core::FocusHandle::new();
    let target = there.clone();
    let mut driver = driver(
        App::new()
            .window(Window::new("One", move || {
                let there = there.clone();
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(TextInput::new().text(|| "here".into()))
                    .child(RadioGroup::new(["A", "B"]))
                    .child(Button::new("Move").on_click(move || there.focus()))
                    .into()
            }))
            .window(Window::new("Two", move || {
                TextInput::new()
                    .text(|| "there".into())
                    .focus_handle(&target)
                    .into()
            })),
    );
    let (here, there) = (find_text(&driver, "here"), find_text(&driver, "there"));
    assert_eq!(
        driver.snapshot(here).unwrap().a11y_role.as_deref(),
        Some("AXTextField")
    );

    let window = make_key(&mut driver, WindowId(1));
    let radio = only(&driver, WidgetKind::RadioGroup);
    let row = driver
        .view(radio)
        .unwrap()
        .subviews()
        .firstObject()
        .expect("row");
    assert!(window.makeFirstResponder(Some(&row)));
    driver.pump(SETTLE);
    assert!(
        driver.snapshot(radio).unwrap().focused,
        "a focused row focuses its group"
    );

    driver.perform(here, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(here));
    driver.perform(find_text(&driver, "Move"), NativeAction::Click);
    driver.pump(SETTLE);
    let focused_now: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| driver.snapshot(id).is_some_and(|s| s.focused))
        .collect();
    assert_eq!(focused_now, [there], "one focus, in the window it moved to");
}

/// A document with its own default and cancel buttons, under a modal
/// overlay (`show_modal_overlay`, `Prop::Modal`) holding a field and its
/// own default and cancel buttons.
fn modal_dialog() -> App {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    App::new().window(
        Window::new("Modal", move || {
            let log = signal(Vec::<String>::new());
            let push = move |s: &'static str| move || log.update(|l| l.push(s.into()));
            show_modal_overlay(OverlayPlacement::Center, move || {
                Column::new()
                    .padding(12.0)
                    .child(
                        TextInput::new()
                            .text(|| "dialog field".into())
                            .on_submit(push("dialog-submit")),
                    )
                    .child(
                        Button::new("Back")
                            .role(ButtonRole::Cancel)
                            .on_click(push("dialog-cancel")),
                    )
                    .child(
                        Button::new("OK")
                            .role(ButtonRole::Default)
                            .on_click(push("ok")),
                    )
                    .into()
            });
            Column::new()
                .child(
                    TextInput::new()
                        .text(|| "document field".into())
                        .on_submit(push("document-submit")),
                )
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(push("cancel")),
                )
                .child(
                    Button::new("Save")
                        .role(ButtonRole::Default)
                        .on_click(push("save")),
                )
                .child(Text::dynamic(move || {
                    format!("Log:{}", log.get().join(" "))
                }))
                .into()
        })
        .size(400.0, 300.0),
    )
}

/// While a modal surface is shown, Return from a field inside it reaches
/// the dialog's default button, not the document's (which comes first in
/// document order); Escape its cancel button; and a field behind it,
/// focused before, gets no key.
fn keys_stay_inside_the_topmost_modal_surface() {
    let mut driver = driver(modal_dialog());
    assert!(driver.core().capabilities().modal_surfaces);
    let window = make_key(&mut driver, WindowId(1));
    click_into(&mut driver, &window, "dialog field");
    press(&mut driver, &window, "\r", 36, PLAIN);
    assert_eq!(log(&driver), "Log:dialog-submit ok");
    press(&mut driver, &window, "\u{1b}", 53, PLAIN);
    assert_eq!(log(&driver), "Log:dialog-submit ok dialog-cancel");

    // A field behind the modal is inert: Return goes to the dialog.
    click_into(&mut driver, &window, "document field");
    press(&mut driver, &window, "\r", 36, PLAIN);
    assert_eq!(log(&driver), "Log:dialog-submit ok dialog-cancel ok");
}

const TAB: &str = "\t";
const BACKTAB: &str = "\u{19}";
pub const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;

/// A field, a text area with `tab`, a log view and a field; a button counts
/// the presses of Ctrl-Shift-Tab, the window's own shortcut, in the log.
fn several_lines(tab: Option<TextTabKey>) -> App {
    App::new().window(Window::new("Lines", move || {
        let text = signal("kept".to_string());
        let hits = signal(0);
        let output = LogHandle::new();
        output.append("a line\n");
        let area = TextArea::new().bind(text);
        Column::new()
            .child(TextInput::new().text(|| "a".into()))
            .child(match tab {
                Some(tab) => area.tab_key(tab),
                None => area,
            })
            .child(LogView::new(&output))
            .child(TextInput::new().text(|| "b".into()))
            .child(
                Button::new("Next page")
                    .shortcut(Shortcut::new(
                        Key::Tab,
                        Modifiers::CONTROL | Modifiers::SHIFT,
                    ))
                    .on_click(move || hits.update(|n| *n += 1)),
            )
            .child(Text::dynamic(move || {
                format!("Log:{:?} {}", text.get(), hits.get())
            }))
            .into()
    }))
}

/// Focus the text area as a click does, with the caret behind its text.
fn click_into_area(driver: &mut MacosTestDriver, window: &NSWindow) -> Retained<NSTextView> {
    let area = only(driver, WidgetKind::TextArea);
    let view = driver.input_view(area).expect("view");
    assert!(window.makeFirstResponder(Some(&view)));
    let view = view.downcast::<NSTextView>().expect("a text view");
    view.setSelectedRange(NSRange::new(view.string().length(), 0));
    driver.pump(SETTLE);
    view
}

/// Tab and Shift-Tab leave a text area, as every other field, and so does
/// Ctrl-Tab; Ctrl-Shift-Tab is the window's shortcut's first. None types a
/// tab, which `NSTextView` does by itself.
fn tab_leaves_a_text_area() {
    let mut driver = driver(several_lines(None));
    let window = make_key(&mut driver, WindowId(1));
    let (a, b) = (find_text(&driver, "a"), find_text(&driver, "b"));
    let area = only(&driver, WidgetKind::TextArea);
    click_into(&mut driver, &window, "a");
    press(&mut driver, &window, TAB, 48, PLAIN);
    assert_eq!(focused(&driver), Some(area));
    press(&mut driver, &window, TAB, 48, PLAIN);
    assert_eq!(focused(&driver), Some(b));
    press(&mut driver, &window, BACKTAB, 48, SHIFT);
    assert_eq!(focused(&driver), Some(area));
    press(&mut driver, &window, BACKTAB, 48, SHIFT);
    assert_eq!(focused(&driver), Some(a));
    click_into_area(&mut driver, &window);
    press(&mut driver, &window, TAB, 48, CONTROL);
    assert_eq!(focused(&driver), Some(b));
    click_into_area(&mut driver, &window);
    press(&mut driver, &window, BACKTAB, 48, CONTROL | SHIFT);
    assert_eq!(focused(&driver), Some(area));
    assert_eq!(log(&driver), "Log:\"kept\" 1");
}

/// With `TextTabKey::InsertsTab`: Tab types a tab at the caret, Shift-Tab
/// changes nothing, and Ctrl-Tab and Ctrl-Shift-Tab leave, before the
/// window's shortcut.
fn an_editor_types_tabs_and_ctrl_tab_leaves_it() {
    let mut driver = driver(several_lines(Some(TextTabKey::InsertsTab)));
    let window = make_key(&mut driver, WindowId(1));
    let (a, b) = (find_text(&driver, "a"), find_text(&driver, "b"));
    let area = only(&driver, WidgetKind::TextArea);
    click_into_area(&mut driver, &window);
    press(&mut driver, &window, TAB, 48, PLAIN);
    assert_eq!(focused(&driver), Some(area));
    assert_eq!(log(&driver), "Log:\"kept\\t\" 0");
    press(&mut driver, &window, BACKTAB, 48, SHIFT);
    assert_eq!(focused(&driver), Some(area));
    assert_eq!(log(&driver), "Log:\"kept\\t\" 0");
    press(&mut driver, &window, TAB, 48, CONTROL);
    assert_eq!(focused(&driver), Some(b));
    click_into_area(&mut driver, &window);
    press(&mut driver, &window, BACKTAB, 48, CONTROL | SHIFT);
    assert_eq!(focused(&driver), Some(a));
    assert_eq!(log(&driver), "Log:\"kept\\t\" 0");
}

/// Tab leaves a log view that was clicked into, to the control after it in
/// document order or before it.
fn tab_leaves_a_log_view() {
    let mut driver = driver(several_lines(Some(TextTabKey::InsertsTab)));
    let window = make_key(&mut driver, WindowId(1));
    let b = find_text(&driver, "b");
    let area = only(&driver, WidgetKind::TextArea);
    let id = only(&driver, WidgetKind::LogView);
    let scroll = driver.view(id).expect("view");
    let scroll = scroll.downcast::<NSScrollView>().expect("a scroll view");
    let text = scroll.documentView().expect("the log's text");
    for (characters, flags, next) in [(TAB, PLAIN, b), (BACKTAB, SHIFT, area), (TAB, CONTROL, b)] {
        assert!(window.makeFirstResponder(Some(&text)));
        driver.pump(SETTLE);
        press(&mut driver, &window, characters, 48, flags);
        assert_eq!(focused(&driver), Some(next), "{characters:?}");
    }
}

/// The keys that leave a text area of `tab`: which way, and as pressed.
fn ways_out(tab: Option<TextTabKey>) -> Vec<(bool, &'static str, NSEventModifierFlags)> {
    let mut ways = vec![(true, TAB, CONTROL), (false, BACKTAB, CONTROL | SHIFT)];
    if tab.is_none() {
        ways.extend([(true, TAB, PLAIN), (false, BACKTAB, SHIFT)]);
    }
    ways
}

/// The widget labelled `label`.
pub fn labelled(driver: &MacosTestDriver, label: &str) -> WidgetId {
    let ids = driver.widget_ids();
    let named = |id: &WidgetId| driver.snapshot(*id).unwrap().a11y_label.as_deref() == Some(label);
    ids.into_iter().find(named).expect("a widget of that name")
}

/// Press each of the keys that leave the text area `area`, and check where
/// the focus goes: to `after`, or back to `before`.
fn check_ways_out(
    driver: &mut MacosTestDriver,
    window: &NSWindow,
    tab: Option<TextTabKey>,
    area: &str,
    [before, after]: [&str; 2],
) {
    let [from, before, after] = [area, before, after].map(|label| labelled(driver, label));
    for (forward, characters, flags) in ways_out(tab) {
        driver.perform(from, NativeAction::Focus);
        driver.pump(SETTLE);
        assert_eq!(focused(driver), Some(from));
        press(driver, window, characters, 48, flags);
        let to = if forward { after } else { before };
        assert_eq!(focused(driver), Some(to), "{tab:?} {area} {flags:?}");
        assert_eq!(driver.snapshot(from).unwrap().text.as_deref(), Some(""));
    }
}

/// From the last control of a dialog, an editor, Tab goes round to the first
/// one: never to what is behind the dialog.
fn tab_from_an_editor_stays_in_the_modal_surface() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    for tab in [None, Some(TextTabKey::InsertsTab)] {
        let mut driver = driver(
            App::new().window(
                Window::new("Modal", move || {
                    show_modal_overlay(OverlayPlacement::Center, move || {
                        let area = TextArea::new().a11y_label("editor");
                        Column::new()
                            .child(TextInput::new().a11y_label("first"))
                            .child(TextInput::new().a11y_label("second"))
                            .child(match tab {
                                Some(tab) => area.tab_key(tab),
                                None => area,
                            })
                            .into()
                    });
                    TextInput::new().a11y_label("behind").into()
                })
                .size(400.0, 300.0),
            ),
        );
        let window = make_key(&mut driver, WindowId(1));
        check_ways_out(&mut driver, &window, tab, "editor", ["second", "first"]);
    }
}

/// Tab leaves an editor in a table's cell for the next control of its row,
/// then for what is after the table, or before it for the table; and so it
/// does the other controls of the row, where AppKit has none after them.
fn tab_leaves_what_is_in_a_cell_of_a_table() {
    use aluminium_core::components::content::{Cell, Table, TableColumn};
    for tab in [None, Some(TextTabKey::InsertsTab)] {
        let mut driver = driver(
            App::new().window(
                Window::new("Cells", move || {
                    let input = |name: &'static str| {
                        move |i: &u32| {
                            let label = format!("{name} {i}");
                            Cell::view(move || TextInput::new().a11y_label(label.clone()))
                        }
                    };
                    let editor = move |i: &u32| {
                        let label = format!("editor {i}");
                        Cell::view(move || {
                            let area = TextArea::new().a11y_label(label.clone());
                            match tab {
                                Some(tab) => area.tab_key(tab),
                                None => area,
                            }
                        })
                    };
                    Column::new()
                        .child(TextInput::new().a11y_label("before"))
                        .child(
                            Table::new(|| vec![0u32, 1, 2], |i: &u32| *i)
                                .label("table")
                                .column(TableColumn::new("a", "A", input("first")))
                                .column(TableColumn::new("b", "B", editor))
                                .column(TableColumn::new("c", "C", input("last"))),
                        )
                        .child(TextInput::new().a11y_label("after"))
                        .into()
                })
                .size(600.0, 400.0),
            ),
        );
        let window = make_key(&mut driver, WindowId(1));
        for row in 0..3 {
            let [first, area, last] = ["first", "editor", "last"].map(|n| format!("{n} {row}"));
            check_ways_out(&mut driver, &window, tab, &area, [&first, &last]);
            // The fields beside it, on the way out of the table.
            for (from, characters, flags, to) in [
                (&last, TAB, PLAIN, "after"),
                (&last, BACKTAB, SHIFT, area.as_str()),
                (&first, TAB, PLAIN, area.as_str()),
                (&first, BACKTAB, SHIFT, "table"),
            ] {
                let id = labelled(&driver, from);
                driver.perform(id, NativeAction::Focus);
                driver.pump(SETTLE);
                press(&mut driver, &window, characters, 48, flags);
                let to = labelled(&driver, to);
                assert_eq!(focused(&driver), Some(to), "from {from} with {flags:?}");
            }
        }
        // The table itself is still one stop.
        for (characters, flags, to) in [(TAB, PLAIN, "after"), (BACKTAB, SHIFT, "before")] {
            let id = labelled(&driver, "table");
            driver.perform(id, NativeAction::Focus);
            driver.pump(SETTLE);
            press(&mut driver, &window, characters, 48, flags);
            assert_eq!(focused(&driver), Some(labelled(&driver, to)));
        }
    }
}

/// A text area of `tab`, called `name`.
fn area(name: &str, tab: Option<TextTabKey>) -> TextArea {
    let area = TextArea::new().a11y_label(name.to_string());
    match tab {
        Some(tab) => area.tab_key(tab),
        None => area,
    }
}

/// Where the focus is: the name of the widget, or "search" for the toolbar's
/// field.
pub fn place(driver: &MacosTestDriver, window: &NSWindow) -> String {
    if let Some(id) = focused(driver) {
        let widget = driver.snapshot(id).unwrap();
        return widget.a11y_label.unwrap_or(format!("a {:?}", widget.kind));
    }
    let editor = window.firstResponder().and_then(|r| {
        let editor = r.downcast::<objc2_app_kit::NSTextView>().ok()?;
        // SAFETY: `delegate` returns the text's delegate or nil.
        let field: Option<Retained<objc2::runtime::AnyObject>> =
            unsafe { msg_send![&*editor, delegate] };
        field?.downcast::<objc2_app_kit::NSSearchField>().ok()
    });
    if editor.is_some() {
        "search"
    } else {
        "nothing"
    }
    .to_string()
}

/// Press Tab in `from`, or Shift-Tab, with or without Control: where the
/// focus is then.
fn tab_from(
    driver: &mut MacosTestDriver,
    window: &NSWindow,
    from: &str,
    forward: bool,
    control: bool,
) -> String {
    let id = labelled(driver, from);
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(place(driver, window), from);
    let (characters, mut flags) = if forward {
        (TAB, PLAIN)
    } else {
        (BACKTAB, SHIFT)
    };
    if control {
        flags |= CONTROL;
    }
    press(driver, window, characters, 48, flags);
    place(driver, window)
}

/// A window with a search field in its toolbar.
pub fn with_search(content: impl Fn() -> View + 'static) -> App {
    let window = Window::new("Search", content).size(600.0, 400.0);
    App::new().window(window.toolbar(|| Toolbar::new().item(ToolbarItem::search("Search"))))
}

/// A table of one row: `cells`, each in a column.
pub fn one_row(cells: Vec<Rc<dyn Fn() -> View>>) -> View {
    use aluminium_core::components::content::{Cell, Table, TableColumn};
    let mut table = Table::new(|| vec![0u32], |i: &u32| *i).label("table");
    for (n, cell) in cells.into_iter().enumerate() {
        let name = format!("column {n}");
        table = table.column(TableColumn::new(name.clone(), name, move |_: &u32| {
            let cell = cell.clone();
            Cell::view(move || cell())
        }));
    }
    table.into()
}

/// From the document's end, or its start, Tab goes to the toolbar's search
/// field, as AppKit's own loop does: from a text area, from a log view and
/// out of a table's cell, as from a field.
fn tab_goes_by_the_toolbars_search_field() {
    let both = [(true, false), (false, false), (true, true), (false, true)];
    let mut driver = driver(with_search(|| area("only", None).into()));
    let window = make_key(&mut driver, WindowId(1));
    for (forward, control) in both {
        let at = tab_from(&mut driver, &window, "only", forward, control);
        assert_eq!(at, "search", "forward {forward}, control {control}");
    }
    drop(driver);

    for tab in [None, Some(TextTabKey::InsertsTab)] {
        let mut driver = super::common::driver(with_search(move || {
            Column::new()
                .child(area("first", tab))
                .child(TextInput::new().a11y_label("field"))
                .child(area("last", tab))
                .into()
        }));
        let window = make_key(&mut driver, WindowId(1));
        for (from, forward, to) in [
            ("first", true, "field"),
            ("first", false, "search"),
            ("last", true, "search"),
            ("last", false, "field"),
        ] {
            let at = tab_from(&mut driver, &window, from, forward, tab.is_some());
            assert_eq!(at, to, "{tab:?} from {from}, forward {forward}");
        }
    }

    // A table that is all there is, with an editor and a field in its row.
    let mut driver = super::common::driver(with_search(|| {
        one_row(vec![
            Rc::new(|| area("editor", None).into()),
            Rc::new(|| TextInput::new().a11y_label("cell").into()),
        ])
    }));
    let window = make_key(&mut driver, WindowId(1));
    for (from, forward, to) in [
        ("editor", true, "cell"),
        ("cell", true, "search"),
        ("cell", false, "editor"),
        ("editor", false, "table"),
        ("table", false, "search"),
    ] {
        let at = tab_from(&mut driver, &window, from, forward, false);
        assert_eq!(at, to, "from {from}, forward {forward}");
    }
    drop(driver);

    // A log view, first and last.
    for (log_first, forward, to) in [
        (true, true, "field"),
        (true, false, "search"),
        (false, true, "search"),
        (false, false, "field"),
    ] {
        let mut driver = super::common::driver(with_search(move || {
            let output = LogHandle::new();
            output.append("a line\n");
            let field = TextInput::new().a11y_label("field");
            let log = LogView::new(&output);
            if log_first {
                Column::new().child(log).child(field).into()
            } else {
                Column::new().child(field).child(log).into()
            }
        }));
        let window = make_key(&mut driver, WindowId(1));
        let log = only(&driver, WidgetKind::LogView);
        let text = driver.input_view(log).expect("its text");
        assert!(window.makeFirstResponder(Some(&text)));
        driver.pump(SETTLE);
        let (characters, flags) = if forward {
            (TAB, PLAIN)
        } else {
            (BACKTAB, SHIFT)
        };
        press(&mut driver, &window, characters, 48, flags);
        let at = place(&driver, &window);
        assert_eq!(at, to, "log first: {log_first}, forward {forward}");
    }
}

/// What a dialog opens above it, a popover, has the keyboard as the dialog
/// has: its editor its Tab, its buttons their keys, and Escape is the
/// popover's before the dialog's. What is behind the dialog has none.
fn a_popover_over_a_dialog_has_the_keyboard() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement, Popover};
    for in_cell in [false, true] {
        let pressed = signal(Vec::<&'static str>::new());
        let mut driver = driver(with_search(move || {
            let button = move |name: &'static str, key: char| {
                Button::new(name)
                    .shortcut(Shortcut::new(Key::Character(key), Modifiers::META))
                    .on_click(move || pressed.update(|p| p.push(name)))
            };
            show_modal_overlay(OverlayPlacement::Center, move || {
                let anchor = FocusHandle::new();
                let a = anchor.clone();
                Column::new()
                    .child(
                        TextInput::new()
                            .a11y_label("in the dialog")
                            .focus_handle(&anchor),
                    )
                    .child(button("Close", 'k').role(ButtonRole::Cancel))
                    .child(Button::new("More").on_click(move || {
                        let content = move || {
                            let editor = || area("editor", Some(TextTabKey::InsertsTab)).into();
                            let field = || TextInput::new().a11y_label("beside").into();
                            let rows: View = if in_cell {
                                Column::new()
                                    .width(300.0)
                                    .height(120.0)
                                    .child(one_row(vec![Rc::new(editor), Rc::new(field)]))
                                    .into()
                            } else {
                                Column::new().child(editor()).child(field()).into()
                            };
                            Column::new().child(rows).child(button("Above", 'j')).into()
                        };
                        Popover::new(content).anchor(&a).show();
                    }))
                    .into()
            });
            Column::new()
                .child(TextInput::new().a11y_label("behind"))
                .child(button("Behind", 'b'))
                .into()
        }));
        let window = make_key(&mut driver, WindowId(1));
        let more = find_text(&driver, "More");
        driver.perform(more, NativeAction::Click);
        driver.pump(SETTLE);
        let id = labelled(&driver, "editor");
        let at = tab_from(&mut driver, &window, "editor", true, false);
        assert_eq!(at, "editor", "in a cell: {in_cell}");
        assert_eq!(driver.snapshot(id).unwrap().text.as_deref(), Some("\t"));
        let at = tab_from(&mut driver, &window, "editor", true, true);
        assert_eq!(at, "beside", "in a cell: {in_cell}");
        // The popover itself is a stop too.
        let before = if in_cell { "table" } else { "a Surface" };
        let at = tab_from(&mut driver, &window, "editor", false, true);
        assert_eq!(at, before, "in a cell: {in_cell}");

        let command = NSEventModifierFlags::Command;
        for (key, code) in [("j", 38), ("k", 40), ("b", 11)] {
            press(&mut driver, &window, key, code, command);
        }
        assert_eq!(pressed.get_untracked(), ["Above", "Close"]);
        let editor = labelled(&driver, "editor");
        driver.perform(editor, NativeAction::Focus);
        driver.pump(SETTLE);
        press(&mut driver, &window, "\u{1b}", 53, PLAIN);
        assert_eq!(pressed.get_untracked(), ["Above", "Close"], "the dialog's");
        assert!(
            !driver.widget_ids().contains(&editor),
            "the popover is open"
        );
        press(&mut driver, &window, "\u{1b}", 53, PLAIN);
        assert_eq!(pressed.get_untracked(), ["Above", "Close", "Close"]);
    }
}

/// Tab goes through a date's parts, and past the last one out of the cell;
/// Shift-Tab before the first.
fn tab_leaves_a_date_picker_in_a_cell() {
    let date = |name: &'static str| {
        DatePicker::new(signal(Date::new(2026, 3, 5).unwrap())).a11y_label(name)
    };
    let mut driver = driver(with_search(move || {
        Column::new()
            .child(TextInput::new().a11y_label("before"))
            .child(date("date"))
            .child(one_row(vec![
                Rc::new(|| TextInput::new().a11y_label("left").into()),
                Rc::new(move || date("date in a cell").into()),
                Rc::new(|| TextInput::new().a11y_label("right").into()),
            ]))
            .into()
    }));
    let window = make_key(&mut driver, WindowId(1));
    for forward in [true, false] {
        let mut stays = Vec::new();
        for (name, out) in [
            ("date", ["table", "before"]),
            ("date in a cell", ["right", "left"]),
        ] {
            let mut at = tab_from(&mut driver, &window, name, forward, false);
            let mut presses = 1;
            let (characters, flags) = if forward {
                (TAB, PLAIN)
            } else {
                (BACKTAB, SHIFT)
            };
            while at == name && presses < 8 {
                press(&mut driver, &window, characters, 48, flags);
                at = place(&driver, &window);
                presses += 1;
            }
            assert_eq!(at, out[usize::from(!forward)], "{name}, forward {forward}");
            stays.push(presses);
        }
        assert_eq!(stays[0], stays[1], "as many parts in a cell");
    }
}

/// Tab from the plain fields of a dialog stays in it too, both ways round.
fn tab_from_a_field_stays_in_the_modal_surface() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let date = |name: &'static str| {
        DatePicker::new(signal(Date::new(2026, 3, 5).unwrap())).a11y_label(name)
    };
    for with_date in [false, true] {
        let mut driver = driver(with_search(move || {
            show_modal_overlay(OverlayPlacement::Center, move || {
                let last: View = if with_date {
                    date("last").into()
                } else {
                    TextInput::new().a11y_label("last").into()
                };
                Column::new()
                    .child(TextInput::new().a11y_label("first"))
                    .child(TextInput::new().a11y_label("second"))
                    .child(last)
                    .into()
            });
            Column::new()
                .child(TextInput::new().a11y_label("behind"))
                .child(TextInput::new().a11y_label("behind too"))
                .into()
        }));
        let window = make_key(&mut driver, WindowId(1));
        for (from, forward, to) in [
            ("first", false, "last"),
            ("first", true, "second"),
            ("last", true, "first"),
            ("last", false, "second"),
        ] {
            let mut at = tab_from(&mut driver, &window, from, forward, false);
            let (characters, flags) = if forward {
                (TAB, PLAIN)
            } else {
                (BACKTAB, SHIFT)
            };
            for _ in 0..4 {
                if at == from {
                    press(&mut driver, &window, characters, 48, flags);
                    at = place(&driver, &window);
                }
            }
            assert_eq!(at, to, "from {from}, forward {forward}, date {with_date}");
        }
    }
}

/// A button beside a field gives it the focus back, as an app's Bold does: on
/// macOS the field has it all along, and what is selected in it stays so.
fn a_field_that_is_given_the_focus_it_has_keeps_its_selection() {
    let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
    let hears = heard.clone();
    let mut driver = driver(App::new().window(Window::new("Back", move || {
        let (handle, hears) = (FocusHandle::new(), hears.clone());
        let back = handle.clone();
        Column::new()
            .child(Button::new("Bold").on_click(move || back.focus()))
            .child(
                TextInput::new()
                    .on_focus(move |has| hears.borrow_mut().push(has))
                    .focus_handle(&handle),
            )
            .into()
    })));
    let window = make_key(&mut driver, WindowId(1));
    let field = only(&driver, WidgetKind::TextInput);
    driver.perform(field, NativeAction::SetText("one two".into()));
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = || {
        let first = window.firstResponder().unwrap();
        first.downcast::<NSTextView>().expect("the field editor")
    };
    editor().setSelectedRange(NSRange::new(4, 3));
    driver.perform(only(&driver, WidgetKind::Button), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(editor().selectedRange(), NSRange::new(4, 3));
    assert_eq!(*heard.borrow(), [true]);
}

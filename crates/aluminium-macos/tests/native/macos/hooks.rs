//! The driver's conformance hooks (`key_press`, the composition calls,
//! `simulate_scale`, `simulate_system_appearance`,
//! `respond_to_next_file_dialog`) and its read-back of presentation props.

use std::path::PathBuf;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{FileDialogOptions, Key, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

use super::common::{driver, find_text, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "hooks::key_press_tabs_in_document_order_and_reaches_shortcuts",
        key_press_tabs_in_document_order_and_reaches_shortcuts,
    ),
    (
        "hooks::tab_from_a_focused_button_follows_a_keyed_reorder",
        tab_from_a_focused_button_follows_a_keyed_reorder,
    ),
    (
        "hooks::key_press_reports_keys_to_a_focusable_surface",
        key_press_reports_keys_to_a_focusable_surface,
    ),
    (
        "hooks::space_and_return_do_not_click_a_surface_that_lost_focus_to_another_window",
        space_and_return_do_not_click_a_surface_that_lost_focus_to_another_window,
    ),
    (
        "hooks::a_composition_is_committed_over_the_text_before_it",
        a_composition_is_committed_over_the_text_before_it,
    ),
    (
        "hooks::tab_during_a_composition_reports_no_second_edit",
        tab_during_a_composition_reports_no_second_edit,
    ),
    (
        "hooks::tab_during_a_dead_key_composition_commits_it_once",
        tab_during_a_dead_key_composition_commits_it_once,
    ),
    (
        "hooks::a_cancelled_composition_applies_the_held_write",
        a_cancelled_composition_applies_the_held_write,
    ),
    (
        "hooks::a_cancel_keeps_a_held_write_equal_to_the_text_outside_the_composition",
        a_cancel_keeps_a_held_write_equal_to_the_text_outside_the_composition,
    ),
    (
        "hooks::a_cancel_goes_back_to_the_text_from_before_its_own_composition",
        a_cancel_goes_back_to_the_text_from_before_its_own_composition,
    ),
    (
        "hooks::compositions_commit_and_cancel_anywhere_in_the_text",
        compositions_commit_and_cancel_anywhere_in_the_text,
    ),
    (
        "hooks::a_simulated_scale_is_reported",
        a_simulated_scale_is_reported,
    ),
    (
        "hooks::a_simulated_system_appearance_reaches_the_window",
        a_simulated_system_appearance_reaches_the_window,
    ),
    (
        "hooks::an_armed_file_panel_answer_completes_the_request",
        an_armed_file_panel_answer_completes_the_request,
    ),
    (
        "hooks::a_widget_in_a_hidden_surface_reads_as_hidden",
        a_widget_in_a_hidden_surface_reads_as_hidden,
    ),
    (
        "hooks::a_file_panel_opened_while_building_does_not_block_the_driver",
        a_file_panel_opened_while_building_does_not_block_the_driver,
    ),
    (
        "hooks::presentation_props_are_read_back_from_the_controls",
        presentation_props_are_read_back_from_the_controls,
    ),
];

/// The label whose text starts with `prefix`.
fn label(driver: &MacosTestDriver, prefix: &str) -> String {
    driver
        .widget_ids()
        .into_iter()
        .filter_map(|id| driver.snapshot(id).and_then(|s| s.text))
        .find(|t| t.starts_with(prefix))
        .unwrap_or_else(|| panic!("no label starting {prefix:?}"))
}

fn focused(driver: &MacosTestDriver) -> Option<WidgetId> {
    driver
        .widget_ids()
        .into_iter()
        .find(|&id| driver.snapshot(id).is_some_and(|s| s.focused))
}

fn by_placeholder(driver: &MacosTestDriver, text: &str) -> WidgetId {
    // Placeholders are not in the snapshot; the inputs here are created
    // in document order, so their ids are too.
    let inputs: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| {
            driver
                .snapshot(id)
                .is_some_and(|s| s.kind == WidgetKind::TextInput)
        })
        .collect();
    let index = ["first", "second"]
        .iter()
        .position(|p| *p == text)
        .expect("placeholder");
    inputs[index]
}

/// Tab and Shift-Tab move focus through the key-view loop, and a
/// Command shortcut clicks its button: the same route a real key press
/// takes through `sendEvent:`.
fn key_press_tabs_in_document_order_and_reaches_shortcuts() {
    let mut driver = driver(App::new().window(Window::new("Keys", || {
        let saves = signal(0);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(TextInput::new().placeholder("first"))
            .child(TextInput::new().placeholder("second"))
            .child(
                Button::new("Save")
                    .shortcut(Shortcut::primary('s'))
                    .on_click(move || saves.update(|s| *s += 1)),
            )
            .child(Text::dynamic(move || format!("saves {}", saves.get())))
            .into()
    })));
    let (first, second) = (
        by_placeholder(&driver, "first"),
        by_placeholder(&driver, "second"),
    );
    driver.perform(first, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(first));

    driver
        .key_press(WindowId(1), Key::Tab, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(second), "Tab");
    driver
        .key_press(WindowId(1), Key::Tab, Modifiers::SHIFT)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(first), "Shift-Tab");

    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::PRIMARY)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(label(&driver, "saves"), "saves 1");
    assert!(driver
        .key_press(WindowId(9), Key::Tab, Modifiers::NONE)
        .is_err());
}

/// A button focused by the driver hands Tab on to the rows after it, in
/// their order after a keyed reorder, and Shift-Tab steps back.
fn tab_from_a_focused_button_follows_a_keyed_reorder() {
    let mut driver = driver(App::new().window(Window::new("Order", || {
        let rows = signal(vec!["a", "b", "c"]);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(Button::new("Reverse").on_click(move || rows.update(|r| r.reverse())))
            .child(aluminium_core::list_keyed(
                move || rows.get(),
                |r| *r,
                |_, r| {
                    let r = *r;
                    TextInput::new().text(move || r.to_string()).into()
                },
            ))
            .into()
    })));
    let reverse = find_text(&driver, "Reverse");
    driver.perform(reverse, NativeAction::Click);
    driver.pump(SETTLE);
    driver.perform(reverse, NativeAction::Focus);
    driver.pump(SETTLE);
    let text = |driver: &MacosTestDriver| focused(driver).and_then(|id| driver.snapshot(id)?.text);
    assert_eq!(focused(&driver), Some(reverse), "the button took focus");
    for expected in ["c", "b", "a"] {
        driver
            .key_press(WindowId(1), Key::Tab, Modifiers::NONE)
            .unwrap();
        driver.pump(SETTLE);
        assert_eq!(text(&driver).as_deref(), Some(expected));
    }
    driver
        .key_press(WindowId(1), Key::Tab, Modifiers::SHIFT)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(text(&driver).as_deref(), Some("b"));
}

/// Characters and arrows reach a focused focusable surface as `KeyDown`.
fn key_press_reports_keys_to_a_focusable_surface() {
    let mut driver = driver(App::new().window(Window::new("Keys", || {
        let last = signal(String::from("none"));
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(
                Surface::new()
                    .focusable(true)
                    .height(80.0)
                    .on_key_down(move |key, modifiers| last.set(format!("{key:?} {modifiers:?}"))),
            )
            .child(Text::dynamic(move || format!("last {}", last.get())))
            .into()
    })));
    let surface = only(&driver, WidgetKind::Surface);
    driver.perform(surface, NativeAction::Focus);
    driver.pump(SETTLE);
    for (key, modifiers) in [
        (Key::Character('x'), Modifiers::NONE),
        (Key::Character('q'), Modifiers::SHIFT),
        (Key::ArrowDown, Modifiers::NONE),
        (Key::F(5), Modifiers::NONE),
        (Key::Character('`'), Modifiers::ALT),
    ] {
        driver.key_press(WindowId(1), key, modifiers).unwrap();
        driver.pump(SETTLE);
        assert_eq!(
            label(&driver, "last"),
            format!("last {key:?} {modifiers:?}")
        );
    }
}

/// A surface's key handler moves focus to an input in another window: the
/// Space or Return that ran it must not then click the surface, although
/// AppKit keeps the surface as its old window's first responder. Nor does
/// either click the surface when sent to its window while another window
/// is key.
fn space_and_return_do_not_click_a_surface_that_lost_focus_to_another_window() {
    let elsewhere = aluminium_core::FocusHandle::new();
    let target = elsewhere.clone();
    let clicks = signal(0);
    let keys = signal(0);
    let mut driver = driver(
        App::new()
            .window(Window::new("One", move || {
                let elsewhere = elsewhere.clone();
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(
                        Surface::new()
                            .focusable(true)
                            .height(60.0)
                            .on_click(move || clicks.update(|c| *c += 1))
                            .on_key_down(move |_, _| {
                                keys.update(|k| *k += 1);
                                elsewhere.focus();
                            }),
                    )
                    .child(Text::dynamic(move || format!("clicks {}", clicks.get())))
                    .child(Text::dynamic(move || format!("keys {}", keys.get())))
                    .into()
            }))
            .window(Window::new("Two", move || {
                TextInput::new().focus_handle(&target).into()
            })),
    );
    let surface = only(&driver, WidgetKind::Surface);
    let input = only(&driver, WidgetKind::TextInput);
    let one = driver.window(WindowId(1)).unwrap();
    let two = driver.window(WindowId(2)).unwrap();
    let focus_surface = |driver: &mut MacosTestDriver| {
        // Not a key press: the surface, still window 1's first responder,
        // would hear it and move focus away again.
        super::common::make_key(driver, WindowId(1));
        driver.perform(surface, NativeAction::Focus);
        driver.pump(SETTLE);
        assert!(one.isKeyWindow());
        assert_eq!(focused(driver), Some(surface));
    };
    let mut presses = 0;
    for key in [Key::Space, Key::Enter] {
        // The handler moves focus to window 2.
        focus_surface(&mut driver);
        driver.key_press(WindowId(1), key, Modifiers::NONE).unwrap();
        driver.pump(SETTLE);
        presses += 1;
        assert_eq!(label(&driver, "keys"), format!("keys {presses}"), "{key:?}");
        assert!(two.isKeyWindow(), "{key:?}: focus moved to window 2");
        assert!(driver.snapshot(input).unwrap().focused, "{key:?}");
        assert_eq!(
            label(&driver, "clicks"),
            "clicks 0",
            "{key:?} did not click the surface"
        );

        // Window 1, no longer key, still has the surface as its first
        // responder; a key sent to it straight must not click the surface.
        assert!(!one.isKeyWindow());
        let (chars, code) = match key {
            Key::Space => (" ", 49),
            _ => ("\r", 36),
        };
        one.sendEvent(&super::focus::key(
            &one,
            chars,
            code,
            objc2_app_kit::NSEventModifierFlags::empty(),
        ));
        driver.pump(SETTLE);
        assert_eq!(
            label(&driver, "clicks"),
            "clicks 0",
            "{key:?} sent to the inactive window did not click the surface"
        );
        presses = label(&driver, "keys")[5..].parse().unwrap();
    }
}

fn ime_app() -> App {
    App::new().window(Window::new("IME", || {
        let text = signal(String::from("draft"));
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(
                TextInput::new()
                    .placeholder("first")
                    .text(move || text.get()),
            )
            .child(Text::dynamic(move || format!("value {}", text.get())))
            .child(Button::new("Reset").on_click(move || text.set("reset".to_string())))
            .into()
    }))
}

/// The hooks take the field's whole text, as `HeadlessUi` does: what it
/// shares with the text before the composition stays, the rest is marked,
/// and the commit replaces the marked text.
fn a_composition_is_committed_over_the_text_before_it() {
    let mut driver = driver(ime_app());
    let input = only(&driver, WidgetKind::TextInput);
    assert!(
        driver.commit_composition(input, "x").is_err(),
        "nothing to commit"
    );
    driver.compose_text(input, "draftか").unwrap();
    driver.pump(SETTLE);
    driver.compose_text(input, "draftかん").unwrap();
    driver.pump(SETTLE);
    driver.commit_composition(input, "draft漢").unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("draft漢")
    );
    assert!(
        driver.cancel_composition(input).is_err(),
        "the composition ended"
    );
}

/// One text input reading "draft" that counts its input events, a label
/// with the count, and a button.
fn counting_ime_app() -> App {
    App::new().window(Window::new("IME", || {
        let edits = signal(0);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(
                TextInput::new()
                    .text(|| "draft".into())
                    .on_input(move |_| edits.update(|e| *e += 1)),
            )
            .child(Text::dynamic(move || format!("edits {}", edits.get())))
            .child(Button::new("Reset"))
            .into()
    }))
}

/// Tab during a composition the driver started goes to the simulated input
/// method, which takes it as a CJK input method does: focus stays, the
/// composition goes on, and the app sees one provisional edit for it, as in
/// `HeadlessUi`, not a commit as well.
fn tab_during_a_composition_reports_no_second_edit() {
    let app = counting_ime_app;
    let mut driver = driver(app());
    let mut headless = aluminium_core::headless::HeadlessUi::new(app());
    let input = only(&driver, WidgetKind::TextInput);
    driver.compose_text(input, "draftか").unwrap();
    driver.pump(SETTLE);
    headless.compose_text(input, "draftか");
    let expected = headless
        .texts()
        .into_iter()
        .find(|t| t.starts_with("edits"))
        .unwrap();
    assert_eq!(expected, "edits 1", "headless: one provisional edit");
    assert_eq!(label(&driver, "edits"), expected, "after composing");

    driver
        .key_press(WindowId(1), Key::Tab, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(focused(&driver), Some(input), "focus stays in the input");
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("draftか")
    );
    assert_eq!(label(&driver, "edits"), expected, "the Tab is no edit");
}

/// A composition AppKit made itself, not the driver (a dead key: the
/// field editor gets marked text straight from the key bindings, here
/// `setMarkedText:`), then Tab through `-[NSApplication sendEvent:]`: the
/// key is AppKit's, which commits the composition as typed. The app sees
/// the provisional edit and exactly one commit, and focus stays.
fn tab_during_a_dead_key_composition_commits_it_once() {
    let mut driver = driver(counting_ime_app());
    let input = only(&driver, WidgetKind::TextInput);
    let window = super::common::make_key(&mut driver, WindowId(1));
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = window
        .firstResponder()
        .and_then(|r| r.downcast::<objc2_app_kit::NSTextView>().ok())
        .expect("the field editor");
    // The caret after "draft" (focusing selected all of it).
    editor.setSelectedRange(objc2_foundation::NSRange::new(5, 0));
    let accent = objc2_foundation::NSString::from_str("\u{b4}");
    // SAFETY: the field editor implements NSTextInputClient; NSNotFound as
    // the replacement location means "the current selection".
    unsafe {
        let _: () = objc2::msg_send![
            &*editor,
            setMarkedText: &*accent,
            selectedRange: objc2_foundation::NSRange::new(1, 0),
            replacementRange: objc2_foundation::NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    assert_eq!(label(&driver, "edits"), "edits 1", "the provisional edit");
    assert!(driver.marked_text(input).is_some(), "composing");

    driver
        .key_press(WindowId(1), Key::Tab, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert!(driver.marked_text(input).is_none(), "AppKit committed it");
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("draft\u{b4}")
    );
    assert_eq!(label(&driver, "edits"), "edits 2", "one commit edit");
    assert_eq!(focused(&driver), Some(input), "focus stays in the input");
}

/// A write held during a composition is applied when it is cancelled.
fn a_cancelled_composition_applies_the_held_write() {
    let mut driver = driver(ime_app());
    let input = only(&driver, WidgetKind::TextInput);
    driver.compose_text(input, "draftか").unwrap();
    driver.pump(SETTLE);
    driver.perform(find_text(&driver, "Reset"), NativeAction::Click);
    driver.pump(SETTLE);
    driver.cancel_composition(input).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("reset")
    );
}

/// A bound text input or text area (`kind`), a button per value in
/// `values` that writes it, and a text input to move focus to.
fn bound_ime_app(kind: WidgetKind, values: &'static [&'static str]) -> App {
    App::new().window(Window::new("IME", move || {
        let value = signal(String::from("draft"));
        let field: View = match kind {
            WidgetKind::TextArea => TextArea::new().bind(value).height(60.0).into(),
            _ => TextInput::new().bind(value).into(),
        };
        let mut column = Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(field)
            .child(TextInput::new().placeholder("other"));
        for &v in values {
            column = column
                .child(Button::new(format!("To {v}")).on_click(move || value.set(v.to_string())));
        }
        column.into()
    }))
}

/// The bound input of [`bound_ime_app`] and the other text input: the
/// first and last of the window's inputs (ids follow document order).
fn bound_and_other(driver: &MacosTestDriver, kind: WidgetKind) -> (WidgetId, WidgetId) {
    let mut ids = driver.widget_ids();
    ids.sort();
    let of = |k: WidgetKind| {
        ids.iter()
            .copied()
            .filter(move |&id| driver.snapshot(id).is_some_and(|s| s.kind == k))
    };
    (
        of(kind).next().expect("the bound input"),
        of(WidgetKind::TextInput)
            .next_back()
            .expect("the other input"),
    )
}

/// The app writes the input during a composition, and what it writes is
/// the text outside the marked part: cancelling applies that write rather
/// than going back to the text from before the composition.
fn a_cancel_keeps_a_held_write_equal_to_the_text_outside_the_composition() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let mut driver = driver(bound_ime_app(kind, &["dr"]));
        let (input, _) = bound_and_other(&driver, kind);
        driver.compose_text(input, "dr仮").unwrap();
        driver.pump(SETTLE);
        assert_eq!(
            driver.snapshot(input).unwrap().text.as_deref(),
            Some("dr仮")
        );
        driver.perform(find_text(&driver, "To dr"), NativeAction::Click);
        driver.pump(SETTLE);
        driver.cancel_composition(input).unwrap();
        driver.pump(SETTLE);
        assert_eq!(
            driver.snapshot(input).unwrap().text.as_deref(),
            Some("dr"),
            "{kind:?}"
        );
    }
}

/// Focus leaves a composing input, ending the composition, the app writes
/// the input, and a new composition is cancelled: the input goes back to
/// the app's write, the text from before *that* composition, not the first
/// one's.
///
/// A text input's field editor ends the composition as it ends editing. A
/// text view that resigns first responder keeps its marked text until the
/// input method, deactivating, commits it with `unmarkText`; the test does
/// that for the text area, as the input method would.
fn a_cancel_goes_back_to_the_text_from_before_its_own_composition() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let mut driver = driver(bound_ime_app(kind, &["newvalue"]));
        let (input, other) = bound_and_other(&driver, kind);
        driver.compose_text(input, "draftか").unwrap();
        driver.pump(SETTLE);
        driver.perform(other, NativeAction::Focus);
        driver.pump(SETTLE);
        assert_eq!(focused(&driver), Some(other), "{kind:?}");
        if kind == WidgetKind::TextArea {
            let view = driver.input_view(input).unwrap();
            // SAFETY: the text area's view is an NSTextView, an
            // NSTextInputClient.
            let _: () = unsafe { objc2::msg_send![&*view, unmarkText] };
            driver.pump(SETTLE);
        }
        driver.perform(find_text(&driver, "To newvalue"), NativeAction::Click);
        driver.pump(SETTLE);
        assert_eq!(
            driver.snapshot(input).unwrap().text.as_deref(),
            Some("newvalue"),
            "{kind:?}: the composition ended and the write landed"
        );
        driver.compose_text(input, "newvalueか").unwrap();
        driver.pump(SETTLE);
        driver.cancel_composition(input).unwrap();
        driver.pump(SETTLE);
        assert_eq!(
            driver.snapshot(input).unwrap().text.as_deref(),
            Some("newvalue"),
            "{kind:?}"
        );
    }
}

/// Compositions that replace the text, extend it, sit in the middle,
/// follow an emoji or compose onto a grapheme cluster, each committed and
/// cancelled: the marked text is whole clusters, a commit leaves the
/// committed text, a cancel the text from before the composition.
fn compositions_commit_and_cancel_anywhere_in_the_text() {
    let cases: &[(&str, &[&str], &str, &str)] = &[
        ("draft", &["x"], "x", "draft漢"),
        ("draft", &["dr仮"], "仮", "dr仮名"),
        ("draft", &["draftか", "draftかん"], "かん", "draft漢"),
        ("draft", &["drXaft", "drXYaft"], "XY", "drZaft"),
        ("a🦊b", &["a🦊😀b"], "😀", "a🦊😃b"),
        // An accent composed onto a letter marks the letter with it.
        ("cafe", &["cafe\u{301}"], "e\u{301}", "cafe\u{300}"),
        // A ZWJ sequence growing out of an emoji is marked whole.
        (
            "a👩b",
            &["a👩\u{200d}🔬b"],
            "👩\u{200d}🔬",
            "a👩\u{200d}🚀b",
        ),
    ];
    for &(base, composes, marked, committed) in cases {
        for commit in [true, false] {
            let mut driver = driver(App::new().window(Window::new("IME", move || {
                TextInput::new().text(move || base.to_string()).into()
            })));
            let input = only(&driver, WidgetKind::TextInput);
            for text in composes {
                driver.compose_text(input, text).unwrap();
                driver.pump(SETTLE);
                assert_eq!(driver.snapshot(input).unwrap().text.as_deref(), Some(*text));
            }
            assert_eq!(
                driver.marked_text(input).as_deref(),
                Some(marked),
                "{base:?} {composes:?}"
            );
            let expected = if commit {
                driver.commit_composition(input, committed).unwrap();
                committed
            } else {
                driver.cancel_composition(input).unwrap();
                base
            };
            driver.pump(SETTLE);
            assert_eq!(
                driver.snapshot(input).unwrap().text.as_deref(),
                Some(expected),
                "{base:?} {composes:?} commit={commit}"
            );
        }
    }
}

fn a_simulated_scale_is_reported() {
    let mut driver = driver(App::new().window(Window::new("Scale", || Text::new("x").into())));
    driver.simulate_scale(WindowId(1), 1.5).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.reported_scale(WindowId(1)), 1.5);
    assert_eq!(driver.window_scale(WindowId(1)), 1.5);
    assert!(driver.simulate_scale(WindowId(9), 2.0).is_err());
}

/// Setting the application's appearance reaches a window that follows
/// the system, and dropping the driver puts the system setting back.
fn a_simulated_system_appearance_reaches_the_window() {
    let app = || {
        App::new().window(Window::new("Appearance", || {
            let appearance = use_appearance();
            Text::dynamic(move || format!("{:?}", appearance())).into()
        }))
    };
    {
        let mut driver = driver(app());
        driver
            .simulate_system_appearance(Some(Appearance::Dark))
            .unwrap();
        driver.pump(SETTLE);
        assert_eq!(label(&driver, "D"), "Dark");
        driver
            .simulate_system_appearance(Some(Appearance::Light))
            .unwrap();
        driver.pump(SETTLE);
        assert_eq!(label(&driver, "L"), "Light");
        driver
            .simulate_system_appearance(Some(Appearance::Dark))
            .unwrap();
        driver.pump(SETTLE);
    }
    let mtm = MainThreadMarker::new().expect("main thread");
    assert!(
        NSApplication::sharedApplication(mtm).appearance().is_none(),
        "dropping the driver restores the system appearance"
    );
}

/// An armed answer completes a file panel's request: Cancel as `None`, a
/// chosen path as that path, and a panel with nothing armed is cancelled.
fn an_armed_file_panel_answer_completes_the_request() {
    let mut driver = driver(App::new().window(Window::new("Files", || {
        let result = signal(String::from("idle"));
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(Button::new("Open").on_click(move || {
                result.set("open".to_string());
                open_file_dialog(FileDialogOptions::new("Pick a file"), move |path| {
                    result.set(match path {
                        Some(p) => format!("picked {}", p.display()),
                        None => "cancelled".to_string(),
                    })
                });
            }))
            .child(Text::dynamic(move || format!("result {}", result.get())))
            .into()
    })));
    let open = find_text(&driver, "Open");

    driver.respond_to_next_file_dialog(None).unwrap();
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(label(&driver, "result"), "result cancelled");

    let path = PathBuf::from("/tmp/aluminium-armed.txt");
    driver
        .respond_to_next_file_dialog(Some(vec![path.clone()]))
        .unwrap();
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        label(&driver, "result"),
        format!("result picked {}", path.display())
    );

    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(label(&driver, "result"), "result cancelled", "unarmed");
    assert!(driver
        .respond_to_next_file_dialog(Some(Vec::new()))
        .is_err());
}

/// `tooltip`, `selectable`, `line_limit`, `truncation`, `control_size` and
/// `button_style` read the native controls. A wrapped label limited to one
/// line is single-line natively, so it can truncate in the middle.
fn presentation_props_are_read_back_from_the_controls() {
    let driver = driver(App::new().window(Window::new("Variants", || {
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(Button::new("Plain").button_style(ButtonStyle::Plain))
            .child(Button::new("Prominent").button_style(ButtonStyle::Prominent))
            .child(Button::new("Link").button_style(ButtonStyle::Link))
            .child(Button::new("Small").control_size(ControlSize::Small))
            .child(Checkbox::new("Large").control_size(ControlSize::Large))
            .child(Button::new("Save").tooltip("Saves the file"))
            .child(
                Text::new("A long description limited to one line")
                    .wrap()
                    .line_limit(1)
                    .truncation(Truncation::Middle),
            )
            .child(
                Text::new("Wrapped")
                    .wrap()
                    .line_limit(2)
                    .truncation(Truncation::End),
            )
            .child(Text::new("Copy me").selectable(true))
            .child(ProgressBar::new().indeterminate(|| true))
            .child(ProgressBar::new().value(|| 0.5))
            .into()
    })));
    let id = |text: &str| find_text(&driver, text);
    let bars: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| {
            driver
                .snapshot(id)
                .is_some_and(|s| s.kind == WidgetKind::ProgressBar)
        })
        .collect();
    assert_eq!(driver.indeterminate(bars[0]), Some(true));
    assert_eq!(driver.indeterminate(bars[1]), Some(false));
    assert_eq!(driver.button_style(id("Plain")), Some(ButtonStyle::Plain));
    assert_eq!(
        driver.button_style(id("Prominent")),
        Some(ButtonStyle::Prominent)
    );
    assert_eq!(driver.button_style(id("Link")), Some(ButtonStyle::Link));
    assert_eq!(driver.button_style(id("Save")), Some(ButtonStyle::Bordered));
    assert_eq!(driver.button_style(id("Copy me")), None);
    assert_eq!(driver.control_size(id("Small")), Some(ControlSize::Small));
    assert_eq!(driver.control_size(id("Large")), Some(ControlSize::Large));
    assert_eq!(driver.control_size(id("Save")), Some(ControlSize::Regular));
    assert_eq!(
        driver.tooltip(id("Save")).as_deref(),
        Some("Saves the file")
    );
    assert_eq!(driver.tooltip(id("Plain")), None);
    assert_eq!(driver.selectable(id("Copy me")), Some(true));
    assert_eq!(driver.selectable(id("Wrapped")), Some(false));
    assert_eq!(driver.selectable(id("Save")), None);

    let one_line = id("A long description limited to one line");
    assert_eq!(driver.line_limit(one_line), Some(1));
    assert_eq!(driver.truncation(one_line), Some(Truncation::Middle));
    assert_eq!(driver.line_limit(id("Wrapped")), Some(2));
    assert_eq!(driver.truncation(id("Wrapped")), Some(Truncation::End));
    assert_eq!(driver.truncation(id("Copy me")), Some(Truncation::None));
    assert_eq!(driver.indeterminate(id("Copy me")), None);
}

/// The snapshot's `hidden` covers a widget inside a hidden container, as
/// the headless reference's does.
fn a_widget_in_a_hidden_surface_reads_as_hidden() {
    let mut driver = driver(App::new().window(Window::new("Hidden", || {
        let shown = signal(true);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(Button::new("Toggle").on_click(move || shown.update(|s| *s = !*s)))
            .child(
                Surface::new()
                    .hidden(move || !shown.get())
                    .padding(8.0)
                    .child(Text::new("Inside")),
            )
            .into()
    })));
    let inside = find_text(&driver, "Inside");
    assert!(!driver.snapshot(inside).unwrap().hidden);
    driver.perform(find_text(&driver, "Toggle"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(driver.snapshot(inside).unwrap().hidden);
}

/// A file panel the app opens while its first window is built runs in the
/// driver's first batch; with nothing armed yet it is cancelled, so
/// building the driver does not wait on it.
fn a_file_panel_opened_while_building_does_not_block_the_driver() {
    let driver = driver(App::new().window(Window::new("Files", || {
        let result = signal(String::from("waiting"));
        open_file_dialog(FileDialogOptions::new("At start"), move |path| {
            result.set(match path {
                Some(_) => "picked".to_string(),
                None => "cancelled".to_string(),
            })
        });
        Text::dynamic(move || format!("result {}", result.get())).into()
    })));
    assert_eq!(label(&driver, "result"), "result cancelled");
}

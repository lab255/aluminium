//! Text fields: scrolling cells and input-method composition.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Mutation, Prop, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::msg_send;
use objc2::rc::Retained;
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::runtime::{AnyClass, AnyObject, Imp, ProtocolObject, Sel};
use objc2::sel;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSControl, NSEvent, NSEventModifierFlags, NSEventType,
    NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSPoint, NSRange, NSString};

use super::common::{driver, find_text, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "text::a_composition_the_app_ends_in_a_text_input_is_reported_once",
        a_composition_the_app_ends_in_a_text_input_is_reported_once,
    ),
    (
        "text::a_composition_the_app_ends_in_a_text_area_is_reported_once",
        a_composition_the_app_ends_in_a_text_area_is_reported_once,
    ),
    (
        "text::a_write_in_the_batch_that_ends_a_composition_gives_way_to_it",
        a_write_in_the_batch_that_ends_a_composition_gives_way_to_it,
    ),
    (
        "text::a_composition_ended_behind_the_sheet_of_the_same_batch_is_reported",
        a_composition_ended_behind_the_sheet_of_the_same_batch_is_reported,
    ),
    (
        "text::an_input_method_that_takes_its_text_back_as_the_field_goes_cancels",
        an_input_method_that_takes_its_text_back_as_the_field_goes_cancels,
    ),
    (
        "text::a_composing_field_that_is_removed_reports_nothing",
        a_composing_field_that_is_removed_reports_nothing,
    ),
    (
        "text::a_composition_goes_on_while_the_field_moves_among_its_siblings",
        a_composition_goes_on_while_the_field_moves_among_its_siblings,
    ),
    (
        "text::a_write_inside_a_commit_waits_for_it_in_a_text_input",
        a_write_inside_a_commit_waits_for_it_in_a_text_input,
    ),
    (
        "text::a_write_inside_a_commit_waits_for_it_in_a_text_area",
        a_write_inside_a_commit_waits_for_it_in_a_text_area,
    ),
    (
        "text::a_write_from_a_text_change_observer_waits_for_the_commit_in_a_text_input",
        a_write_from_a_text_change_observer_waits_for_the_commit_in_a_text_input,
    ),
    (
        "text::a_write_from_a_text_change_observer_waits_for_the_commit_in_a_text_area",
        a_write_from_a_text_change_observer_waits_for_the_commit_in_a_text_area,
    ),
    (
        "text::tab_during_a_composition_commits_it",
        tab_during_a_composition_commits_it,
    ),
    (
        "text::tab_during_a_composition_in_a_text_area_commits_it",
        tab_during_a_composition_in_a_text_area_commits_it,
    ),
    (
        "text::return_during_a_composition_commits_it",
        return_during_a_composition_commits_it,
    ),
    (
        "text::clicking_another_field_during_a_composition_commits_it",
        clicking_another_field_during_a_composition_commits_it,
    ),
    (
        "text::clicking_another_field_during_a_composition_in_a_text_area_commits_it",
        clicking_another_field_during_a_composition_in_a_text_area_commits_it,
    ),
    (
        "text::deactivating_the_window_during_a_composition_keeps_it_whole",
        deactivating_the_window_during_a_composition_keeps_it_whole,
    ),
    (
        "text::deactivating_the_window_during_a_composition_in_a_text_area_keeps_it_whole",
        deactivating_the_window_during_a_composition_in_a_text_area_keeps_it_whole,
    ),
    (
        "text::one_commit_is_one_input_event_in_a_text_input",
        one_commit_is_one_input_event_in_a_text_input,
    ),
    (
        "text::one_commit_is_one_input_event_in_a_text_area",
        one_commit_is_one_input_event_in_a_text_area,
    ),
    (
        "text::one_commit_over_a_held_write_is_one_input_event_in_a_text_input",
        one_commit_over_a_held_write_is_one_input_event_in_a_text_input,
    ),
    (
        "text::one_commit_over_a_held_write_is_one_input_event_in_a_text_area",
        one_commit_over_a_held_write_is_one_input_event_in_a_text_area,
    ),
    (
        "text::text_field_cells_are_scrollable",
        text_field_cells_are_scrollable,
    ),
    (
        "text::programmatic_text_waits_for_the_composition_to_end",
        programmatic_text_waits_for_the_composition_to_end,
    ),
    (
        "text::a_cancelled_composition_applies_the_held_text",
        a_cancelled_composition_applies_the_held_text,
    ),
    (
        "text::a_cancel_applies_the_held_text_at_once_in_a_focused_text_input",
        a_cancel_applies_the_held_text_at_once_in_a_focused_text_input,
    ),
    (
        "text::a_cancel_applies_the_held_text_at_once_in_a_focused_text_area",
        a_cancel_applies_the_held_text_at_once_in_a_focused_text_area,
    ),
    (
        "text::a_transforming_field_transforms_the_committed_text",
        a_transforming_field_transforms_the_committed_text,
    ),
    (
        "text::a_one_way_input_keeps_a_commit_over_a_held_write",
        a_one_way_input_keeps_a_commit_over_a_held_write,
    ),
    (
        "text::a_bound_text_area_keeps_the_commit_over_a_held_write",
        a_bound_text_area_keeps_the_commit_over_a_held_write,
    ),
];

fn text_field_cells_are_scrollable() {
    let driver = driver(App::new().window(Window::new("Fields", || {
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(TextInput::new())
            .child(SecureInput::new())
            .child(NumberInput::new(0.0, 10.0))
            .into()
    })));
    for kind in [
        WidgetKind::TextInput,
        WidgetKind::SecureInput,
        WidgetKind::NumberInput,
    ] {
        let field = driver.input_view(only(&driver, kind)).expect("field");
        let field = field.downcast::<NSControl>().expect("a control");
        let cell = field.cell().expect("field cell");
        assert!(
            cell.isScrollable(),
            "{kind:?} cell must scroll with the caret"
        );
        assert!(!cell.wraps(), "{kind:?} cell must not wrap");
    }
}

/// The field editor composing for the input `id`, after focusing it.
fn compose(driver: &mut MacosTestDriver, id: WidgetId, marked: &str) -> Retained<NSTextView> {
    make_key(driver, WindowId(1));
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    let field = driver.input_view(id).expect("field");
    let field = field.downcast::<NSControl>().expect("a control");
    let editor = field.currentEditor().expect("focused field has an editor");
    let editor = editor.downcast::<NSTextView>().expect("field editor");
    let marked_text = NSString::from_str(marked);
    let length = marked.encode_utf16().count();
    // SAFETY: the field editor implements NSTextInputClient; an NSString
    // is a valid marked string, and NSNotFound as the replacement location
    // means "the current selection".
    unsafe {
        let _: () = msg_send![
            &*editor,
            setMarkedText: &*marked_text,
            selectedRange: NSRange::new(length, 0),
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    assert!(has_marked_text(&editor), "the input method is composing");
    editor
}

/// Rows of a form change places, come and go while the user composes in one:
/// the native order follows (`Reorder`), and the field keeps the composition
/// and the keyboard.
fn a_composition_goes_on_while_the_field_moves_among_its_siblings() {
    use aluminium_core::components::content::{Field, Form, Section};
    let step = Rc::new(Cell::new(None));
    let to = step.clone();
    let mut driver = driver(App::new().window(Window::new("Moves", move || {
        let step = signal(0);
        to.set(Some(step));
        Dyn::new(move || {
            let field = |name: &'static str| {
                Field::new(name, move || {
                    TextInput::new().placeholder(name).test_id(name)
                })
            };
            let names: &[&str] = match step.get() {
                0 => &["kept", "b", "c"],
                1 => &["b", "c", "kept"],
                2 => &["new", "b", "kept", "c"],
                _ => &["kept"],
            };
            let rows = names.iter().copied().map(field);
            let section = rows.fold(Section::untitled(), Section::field);
            Form::new().section(section).into()
        })
        .into()
    })));
    let step = step.get().expect("built");
    let kept = |driver: &MacosTestDriver| {
        let mut inputs = driver.widget_ids().into_iter();
        inputs.find(|id| {
            let field = driver.input_view(*id);
            let name = field.and_then(|field| field.accessibilityIdentifier());
            name.is_some_and(|name| name.to_string() == "kept")
        })
    };
    let input = kept(&driver).expect("the field");
    let editor = compose(&mut driver, input, "ni");
    // The caret goes between the two, as with the arrow keys of an input
    // method: a move that put it at the end would show.
    let caret = NSRange::new(1, 0);
    // SAFETY: as in `compose`, of which this replaces the marked text.
    unsafe {
        let _: () = msg_send![
            &*editor,
            setMarkedText: &*NSString::from_str("ni"),
            selectedRange: caret,
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    assert_eq!(editor.selectedRange(), caret);
    for to in [1, 2, 0, 3, 1] {
        step.set(to);
        driver.pump(SETTLE);
        assert_eq!(kept(&driver), Some(input), "step {to}");
        assert!(has_marked_text(&editor), "step {to}: still composing");
        assert_eq!(editor.string().to_string(), "ni", "step {to}");
        assert_eq!(editor.selectedRange(), caret, "step {to}: the caret");
        let field = driver.input_view(input).expect("field");
        let field = field.downcast::<NSControl>().expect("a control");
        assert!(field.currentEditor().is_some(), "step {to}: the focus");
    }
    commit(&mut driver, &editor, "日本");
    let snapshot = driver.snapshot(input).expect("snapshot");
    assert_eq!(snapshot.text.as_deref(), Some("日本"));
}

/// Commit the composition the way an input method does.
fn commit(driver: &mut MacosTestDriver, editor: &NSTextView, text: &str) {
    let text = NSString::from_str(text);
    // SAFETY: as in `compose`.
    unsafe {
        let _: () = msg_send![
            editor,
            insertText: &*text,
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    assert!(!has_marked_text(editor), "the composition ended");
}

fn has_marked_text(editor: &NSTextView) -> bool {
    // SAFETY: `hasMarkedText` is an NSTextInputClient getter.
    unsafe { msg_send![editor, hasMarkedText] }
}

/// A `Text` that arrives mid-composition must not replace the marked text;
/// once the user commits, the field keeps what they typed and the core is
/// told so.
fn programmatic_text_waits_for_the_composition_to_end() {
    let mut driver = driver(
        App::new().window(
            Window::new("IME", || {
                let value = signal(String::new());
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(TextInput::new().bind(value))
                    .child(Text::dynamic(move || format!("Value: {}", value.get())))
                    .into()
            })
            .size(320.0, 120.0),
        ),
    );
    let input = only(&driver, WidgetKind::TextInput);
    let editor = compose(&mut driver, input, "ni");

    driver.apply(vec![Mutation::SetProp {
        id: input,
        prop: Prop::Text("CLOBBER".into()),
    }]);
    assert!(
        has_marked_text(&editor),
        "the composition survived the write"
    );
    assert_eq!(editor.string().to_string(), "ni");

    commit(&mut driver, &editor, "日本");
    let snapshot = driver.snapshot(input).expect("snapshot");
    assert_eq!(
        snapshot.text.as_deref(),
        Some("日本"),
        "the user's text wins"
    );
    find_text(&driver, "Value: 日本");
}

/// Cancel the composition the way an input method does when the user
/// presses Escape: the marked text is removed and nothing is committed.
fn cancel(driver: &mut MacosTestDriver, editor: &NSTextView) {
    let empty = NSString::from_str("");
    // SAFETY: as in `compose`.
    unsafe {
        let _: () = msg_send![
            editor,
            setMarkedText: &*empty,
            selectedRange: NSRange::new(0, 0),
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
        let _: () = msg_send![editor, unmarkText];
    }
    driver.pump(SETTLE);
    assert!(!has_marked_text(editor), "the composition ended");
}

/// The model changes while the user composes (here, a hover handler
/// stands in for data arriving from a server), so the write is held. The
/// user then cancels the composition: nothing they typed survives, so the
/// held write is applied rather than lost, and field and model agree.
fn a_cancelled_composition_applies_the_held_text() {
    let mut driver = driver(
        App::new().window(
            Window::new("IME", || {
                let value = signal(String::new());
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(TextInput::new().bind(value))
                    .child(Text::dynamic(move || format!("Value: {}", value.get())))
                    .child(
                        Surface::new()
                            .on_hover(move |hovered| {
                                if hovered {
                                    value.set("from server".into());
                                }
                            })
                            .child(Text::new("Server")),
                    )
                    .into()
            })
            .size(320.0, 160.0),
        ),
    );
    let input = only(&driver, WidgetKind::TextInput);
    let surface = only(&driver, WidgetKind::Surface);
    let editor = compose(&mut driver, input, "ni");

    driver.perform(surface, NativeAction::Hover(true));
    driver.pump(SETTLE);
    find_text(&driver, "Value: from server");
    assert_eq!(editor.string().to_string(), "ni", "the write was held");

    cancel(&mut driver, &editor);
    let window = make_key(&mut driver, WindowId(1));
    window.makeFirstResponder(None);
    driver.pump(SETTLE);
    let snapshot = driver.snapshot(input).expect("snapshot");
    assert_eq!(
        snapshot.text.as_deref(),
        Some("from server"),
        "the held write was applied"
    );
    find_text(&driver, "Value: from server");
}

/// Compose `marked` in the text view `editor` (a field editor or a text
/// area's view), which already has focus.
fn mark(driver: &mut MacosTestDriver, editor: &NSTextView, marked: &str) {
    let marked_text = NSString::from_str(marked);
    let length = marked.encode_utf16().count();
    // SAFETY: as in `compose`.
    unsafe {
        let _: () = msg_send![
            editor,
            setMarkedText: &*marked_text,
            selectedRange: NSRange::new(length, 0),
            replacementRange: NSRange::new(isize::MAX as usize, 0)
        ];
    }
    driver.pump(SETTLE);
    assert!(has_marked_text(editor), "the input method is composing");
}

/// Type `text` at the end of `editor`'s text, as a keystroke would.
fn type_at_end(driver: &mut MacosTestDriver, editor: &NSTextView, text: &str) {
    let end = editor.string().length();
    let text = NSString::from_str(text);
    // SAFETY: as in `compose`.
    unsafe {
        let _: () = msg_send![editor, insertText: &*text, replacementRange: NSRange::new(end, 0)];
    }
    driver.pump(SETTLE);
}

/// A window with a text widget bound to a model, the model shown in a
/// label, and a hoverable surface whose hover writes "from server" to the
/// model, standing in for data that arrives while the user composes.
fn held_write_app(area: bool) -> App {
    App::new().window(
        Window::new("IME", move || {
            let value = signal(String::new());
            let input: View = if area {
                TextArea::new().bind(value).into()
            } else {
                TextInput::new().bind(value).into()
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(input)
                .child(Text::dynamic(move || format!("Value: {}", value.get())))
                .child(
                    Surface::new()
                        .on_hover(move |hovered| {
                            if hovered {
                                value.set("from server".into());
                            }
                        })
                        .child(Text::new("Server")),
                )
                .into()
        })
        .size(320.0, 240.0),
    )
}

/// The model changes mid-composition, so the write is held; the user
/// cancels the composition and keeps typing without leaving the field.
/// The cancel applies the held write right away, and the next keystroke
/// edits it: nothing is lost.
fn cancel_applies_the_held_text_at_once(kind: WidgetKind) {
    let mut driver = driver(held_write_app(kind == WidgetKind::TextArea));
    make_key(&mut driver, WindowId(1));
    let input = only(&driver, kind);
    let surface = only(&driver, WidgetKind::Surface);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let view = driver.input_view(input).expect("input view");
    let editor = match view.downcast_ref::<NSControl>() {
        Some(field) => field
            .currentEditor()
            .expect("editing")
            .downcast::<NSTextView>()
            .expect("field editor"),
        None => view.downcast::<NSTextView>().expect("a text view"),
    };
    mark(&mut driver, &editor, "ni");

    driver.perform(surface, NativeAction::Hover(true));
    driver.pump(SETTLE);
    find_text(&driver, "Value: from server");
    assert_eq!(editor.string().to_string(), "ni", "the write was held");

    cancel(&mut driver, &editor);
    assert_eq!(
        editor.string().to_string(),
        "from server",
        "{kind:?}: the cancel applied the held write while focused"
    );
    find_text(&driver, "Value: from server");

    type_at_end(&mut driver, &editor, "x");
    find_text(&driver, "Value: from serverx");
}

fn a_cancel_applies_the_held_text_at_once_in_a_focused_text_input() {
    cancel_applies_the_held_text_at_once(WidgetKind::TextInput);
}

fn a_cancel_applies_the_held_text_at_once_in_a_focused_text_area() {
    cancel_applies_the_held_text_at_once(WidgetKind::TextArea);
}

/// A controlled field that transforms its value (here, upper-cases it)
/// answers every edit with a programmatic `Text`. AppKit posts no
/// `controlTextDidChange:` while text is only marked, so the transform does
/// not run mid-composition and the marked text stays as typed; the commit
/// is an ordinary edit, and the transform applies to the committed text.
/// (A write that does arrive mid-composition is covered by
/// `programmatic_text_waits_for_the_composition_to_end`.)
fn a_transforming_field_transforms_the_committed_text() {
    let mut driver = driver(
        App::new().window(
            Window::new("IME", || {
                let value = signal(String::new());
                Column::new()
                    .padding(16.0)
                    .child(
                        TextInput::new()
                            .text(move || value.get().to_uppercase())
                            .on_input(move |text| value.set(text)),
                    )
                    .into()
            })
            .size(320.0, 120.0),
        ),
    );
    let input = only(&driver, WidgetKind::TextInput);
    let editor = compose(&mut driver, input, "ka");
    assert_eq!(
        editor.string().to_string(),
        "ka",
        "marked text is not upper-cased"
    );

    commit(&mut driver, &editor, "かa");
    assert_eq!(
        driver.snapshot(input).and_then(|s| s.text).as_deref(),
        Some("かA"),
        "the transform applies once the composition is committed"
    );
}

/// A window with a text widget bound to a model that counts its input
/// events, the model and the count in labels, a hoverable surface whose
/// hover writes "SERVER" to the model (data arriving mid-composition), and
/// another field to move focus to. A second window takes key status away.
fn composition_app(area: bool) -> App {
    App::new()
        .window(
            Window::new("IME", move || {
                let value = signal(String::new());
                let inputs = signal(0);
                let count = move |_: String| inputs.set(inputs.get() + 1);
                let input: View = if area {
                    TextArea::new().bind(value).on_input(count).into()
                } else {
                    TextInput::new().bind(value).on_input(count).into()
                };
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(input)
                    .child(TextInput::new().text(|| "other".into()))
                    .child(Text::dynamic(move || format!("Value: {}", value.get())))
                    .child(Text::dynamic(move || format!("Inputs: {}", inputs.get())))
                    .child(
                        Surface::new()
                            .on_hover(move |hovered| {
                                if hovered {
                                    value.set("SERVER".into());
                                }
                            })
                            .child(Text::new("Server")),
                    )
                    .into()
            })
            .size(320.0, 320.0),
        )
        .window(Window::new("Elsewhere", || Text::new("Elsewhere").into()))
}

/// The "Value:" and "Inputs:" labels of a [`composition_app`] run.
fn model_labels(texts: impl IntoIterator<Item = String>) -> (String, String) {
    let texts: Vec<String> = texts.into_iter().collect();
    let find = |prefix: &str| {
        texts
            .iter()
            .find(|t| t.starts_with(prefix))
            .cloned()
            .unwrap_or_else(|| panic!("no label starting {prefix:?} in {texts:?}"))
    };
    (find("Value:"), find("Inputs:"))
}

/// The labels of the native run.
fn native_labels(driver: &MacosTestDriver) -> (String, String) {
    model_labels(
        driver
            .widget_ids()
            .into_iter()
            .filter_map(|id| driver.snapshot(id).and_then(|s| s.text)),
    )
}

/// Check the native run's model and input count against the headless
/// reference after the same step.
fn assert_matches_headless(
    driver: &MacosTestDriver,
    headless: &aluminium_core::headless::HeadlessUi,
    step: &str,
) {
    assert_eq!(
        native_labels(driver),
        model_labels(headless.texts()),
        "after {step}: native, then headless"
    );
}

/// The editor of a focused text widget: the field editor of a text input,
/// or the text area's text view.
fn editor_of(driver: &MacosTestDriver, id: WidgetId) -> Retained<NSTextView> {
    let view = driver.input_view(id).expect("input view");
    match view.downcast_ref::<NSControl>() {
        Some(field) => field
            .currentEditor()
            .expect("editing")
            .downcast::<NSTextView>()
            .expect("field editor"),
        None => view.downcast::<NSTextView>().expect("a text view"),
    }
}

/// The text a text input or text area holds.
fn text_of(driver: &MacosTestDriver, id: WidgetId) -> String {
    let view = driver.input_view(id).expect("input view");
    match view.downcast_ref::<NSControl>() {
        Some(field) => field.stringValue().to_string(),
        None => view
            .downcast::<NSTextView>()
            .expect("a text view")
            .string()
            .to_string(),
    }
}

fn key_down(window: &NSWindow, characters: &str, key_code: u16) -> Retained<NSEvent> {
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str(characters),
        &NSString::from_str(characters),
        false,
        key_code,
    )
    .expect("key event")
}

/// Click the middle of `view`. The mouse-up is queued before the
/// mouse-down is sent: a text field tracks the mouse in a loop of its own
/// until the button goes up.
fn click(driver: &mut MacosTestDriver, window: &NSWindow, view: &NSView) {
    let bounds = view.bounds();
    let at = view.convertPoint_toView(
        NSPoint::new(bounds.size.width / 2.0, bounds.size.height / 2.0),
        None,
    );
    let event = |kind| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            at,
            NSEventModifierFlags::empty(),
            0.0,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
        .expect("mouse event")
    };
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .postEvent_atStart(&event(NSEventType::LeftMouseUp), false);
    window.sendEvent(&event(NSEventType::LeftMouseDown));
    driver.pump(SETTLE);
}

#[derive(Clone, Copy, Debug)]
enum Interruption {
    Tab,
    Return,
    ClickElsewhere,
    Deactivate,
}

/// The user composes `ni`; data arrives (the write is held); then the
/// composition is interrupted. AppKit commits a composition that loses
/// focus (its `unmarkText` empties the marked text and inserts it again,
/// nested inside the one call), so the user's `ni` wins, whole: never the
/// held write with `ni` appended. A composition that keeps focus (the
/// window merely deactivated) stays in progress until it is committed.
/// After each step the model and the count of input events (provisional
/// ones included) match `HeadlessUi` taking the same steps: composing
/// `ni`, the hover, committing `ni`.
fn interrupt_a_composition(kind: WidgetKind, how: Interruption) {
    let area = kind == WidgetKind::TextArea;
    let mut driver = driver(composition_app(area));
    let mut headless = aluminium_core::headless::HeadlessUi::new(composition_app(area));
    let window = make_key(&mut driver, WindowId(1));
    let input = only_input(&driver, kind);
    let surface = only(&driver, WidgetKind::Surface);
    assert_eq!(headless.widget(input).kind, kind, "the same tree");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = editor_of(&driver, input);
    mark(&mut driver, &editor, "ni");
    headless.compose_text(input, "ni");
    assert_matches_headless(&driver, &headless, "composing");
    driver.perform(surface, NativeAction::Hover(true));
    driver.pump(SETTLE);
    headless.hover(surface, true);
    assert_matches_headless(&driver, &headless, "the hover");

    match how {
        Interruption::Tab => {
            window.sendEvent(&key_down(&window, "\t", 48));
        }
        Interruption::Return => {
            window.sendEvent(&key_down(&window, "\r", 36));
        }
        Interruption::ClickElsewhere => {
            let other = driver
                .input_view(find_text(&driver, "other"))
                .expect("the other field");
            click(&mut driver, &window, &other);
        }
        Interruption::Deactivate => {
            make_key(&mut driver, WindowId(2));
        }
    }
    driver.pump(SETTLE);
    if has_marked_text(&editor) {
        // Still composing: the user commits it as typed.
        // SAFETY: as in `compose`.
        unsafe {
            let _: () = msg_send![&*editor, unmarkText];
        }
        driver.pump(SETTLE);
    }
    headless.commit_text(input, "ni");
    assert_eq!(
        text_of(&driver, input),
        "ni",
        "{kind:?}, {how:?}: the user's composition won, whole"
    );
    find_text(&driver, "Value: ni");
    assert_matches_headless(
        &driver,
        &headless,
        &format!("{kind:?}, {how:?}: the commit"),
    );
}

/// The only text widget of `kind` that is not the "other" field.
fn only_input(driver: &MacosTestDriver, kind: WidgetKind) -> WidgetId {
    let ids: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| {
            driver
                .snapshot(id)
                .is_some_and(|s| s.kind == kind && s.text.as_deref() != Some("other"))
        })
        .collect();
    assert_eq!(ids.len(), 1, "expected exactly one {kind:?} under test");
    ids[0]
}

fn tab_during_a_composition_commits_it() {
    interrupt_a_composition(WidgetKind::TextInput, Interruption::Tab);
}

fn tab_during_a_composition_in_a_text_area_commits_it() {
    interrupt_a_composition(WidgetKind::TextArea, Interruption::Tab);
}

fn return_during_a_composition_commits_it() {
    interrupt_a_composition(WidgetKind::TextInput, Interruption::Return);
}

fn clicking_another_field_during_a_composition_commits_it() {
    interrupt_a_composition(WidgetKind::TextInput, Interruption::ClickElsewhere);
}

fn clicking_another_field_during_a_composition_in_a_text_area_commits_it() {
    interrupt_a_composition(WidgetKind::TextArea, Interruption::ClickElsewhere);
}

fn deactivating_the_window_during_a_composition_keeps_it_whole() {
    interrupt_a_composition(WidgetKind::TextInput, Interruption::Deactivate);
}

fn deactivating_the_window_during_a_composition_in_a_text_area_keeps_it_whole() {
    interrupt_a_composition(WidgetKind::TextArea, Interruption::Deactivate);
}

/// Each user edit is one input event, as in `HeadlessUi` taking the same
/// steps: marking `ni` (a provisional edit), committing `日` over it (over
/// a held write or not), then typing `x`. A commit, nested input-method
/// calls and all, is one event, never one per notification.
fn one_input_event_per_commit(kind: WidgetKind, held: bool) {
    let area = kind == WidgetKind::TextArea;
    let mut driver = driver(composition_app(area));
    let mut headless = aluminium_core::headless::HeadlessUi::new(composition_app(area));
    make_key(&mut driver, WindowId(1));
    let input = only_input(&driver, kind);
    let surface = only(&driver, WidgetKind::Surface);
    assert_eq!(headless.widget(input).kind, kind, "the same tree");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = editor_of(&driver, input);
    mark(&mut driver, &editor, "ni");
    headless.compose_text(input, "ni");
    assert_matches_headless(&driver, &headless, "composing");
    if held {
        driver.perform(surface, NativeAction::Hover(true));
        driver.pump(SETTLE);
        headless.hover(surface, true);
        assert_matches_headless(&driver, &headless, "the hover");
    }
    commit(&mut driver, &editor, "日");
    headless.commit_text(input, "日");
    find_text(&driver, "Value: 日");
    assert_matches_headless(&driver, &headless, "the commit");
    type_at_end(&mut driver, &editor, "x");
    headless.type_text(input, "日x");
    find_text(&driver, "Value: 日x");
    assert_matches_headless(&driver, &headless, "typing");
}

fn one_commit_is_one_input_event_in_a_text_input() {
    one_input_event_per_commit(WidgetKind::TextInput, false);
}

fn one_commit_is_one_input_event_in_a_text_area() {
    one_input_event_per_commit(WidgetKind::TextArea, false);
}

fn one_commit_over_a_held_write_is_one_input_event_in_a_text_input() {
    one_input_event_per_commit(WidgetKind::TextInput, true);
}

fn one_commit_over_a_held_write_is_one_input_event_in_a_text_area() {
    one_input_event_per_commit(WidgetKind::TextArea, true);
}

/// Where a test injects a model write inside a commit.
#[derive(Clone, Copy, Debug)]
enum Inject {
    /// Right after the `setMarkedText:` that `unmarkText` makes to empty
    /// the marked text, before it inserts that text again.
    AfterNestedSetMarkedText,
    /// From an `NSTextDidChangeNotification` observer on the editor.
    TextDidChange,
}

/// A hook run after a text view's `setMarkedText:`.
type Hook = Box<dyn Fn(&NSTextView)>;

thread_local! {
    /// Run after each `setMarkedText:` on an `AluminiumTextView` while
    /// [`after_set_marked_text`] is installed.
    static AFTER_SET_MARKED: RefCell<Option<Hook>> = const { RefCell::new(None) };
    static ORIGINAL_SET_MARKED: Cell<Option<Imp>> = const { Cell::new(None) };
}

type SetMarkedText = unsafe extern "C-unwind" fn(&NSTextView, Sel, &AnyObject, NSRange, NSRange);

unsafe extern "C-unwind" fn set_marked_text_then_hook(
    this: &NSTextView,
    cmd: Sel,
    string: &AnyObject,
    selected: NSRange,
    replacement: NSRange,
) {
    let original = ORIGINAL_SET_MARKED.get().expect("installed");
    // SAFETY: `original` is the method's own implementation, which has
    // this signature.
    unsafe {
        let original: SetMarkedText = std::mem::transmute(original);
        original(this, cmd, string, selected, replacement);
    }
    AFTER_SET_MARKED.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook(this);
        }
    });
}

/// Run `hook` after every `setMarkedText:selectedRange:replacementRange:`
/// on the backend's text views (its own override included) until the
/// returned guard drops.
fn after_set_marked_text(hook: impl Fn(&NSTextView) + 'static) -> impl Drop {
    struct Restore(&'static objc2::runtime::Method);
    impl Drop for Restore {
        fn drop(&mut self) {
            AFTER_SET_MARKED.with(|hook| hook.borrow_mut().take());
            if let Some(original) = ORIGINAL_SET_MARKED.take() {
                // SAFETY: restores the implementation replaced below.
                unsafe { self.0.set_implementation(original) };
            }
        }
    }
    let class = AnyClass::get(c"AluminiumTextView").expect("the backend's text view class");
    let method = class
        .instance_method(sel!(setMarkedText:selectedRange:replacementRange:))
        .expect("the override");
    AFTER_SET_MARKED.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    // SAFETY: the replacement has the method's signature and calls the
    // original implementation first.
    let original = unsafe {
        method.set_implementation(std::mem::transmute::<SetMarkedText, Imp>(
            set_marked_text_then_hook,
        ))
    };
    ORIGINAL_SET_MARKED.set(Some(original));
    Restore(method)
}

/// The user composes `ni` at the caret in `ab|cd` and commits it, and the
/// model is written synchronously from inside the commit (`inject`),
/// through the app, as a hover does. `unmarkText` empties the marked text
/// with a nested `setMarkedText:` and then inserts it again; a write
/// landing in between, or from an observer of the edit, would splice into
/// it (`SEniRVER`, `SERVERni`, or the commit lost). It waits for the
/// commit instead, which wins: `abnicd`, in the widget and the model.
fn write_inside_a_commit(kind: WidgetKind, inject: Inject) {
    let mut driver = driver(composition_app(kind == WidgetKind::TextArea));
    let window = make_key(&mut driver, WindowId(1));
    let input = only_input(&driver, kind);
    let surface = driver
        .view(only(&driver, WidgetKind::Surface))
        .expect("surface view");
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = editor_of(&driver, input);
    type_at_end(&mut driver, &editor, "abcd");
    find_text(&driver, "Value: abcd");
    editor.setSelectedRange(NSRange::new(2, 0));
    mark(&mut driver, &editor, "ni");

    let injected = Rc::new(Cell::new(false));
    let event = key_down(&window, "a", 0);
    let write = {
        let injected = injected.clone();
        move || {
            if !injected.replace(true) {
                // SAFETY: a surface view handles `mouseEntered:`; the
                // event is not read.
                let _: () = unsafe { msg_send![&*surface, mouseEntered: &*event] };
            }
        }
    };
    let center = NSNotificationCenter::defaultCenter();
    let mut token = None;
    let mut hook = None;
    match inject {
        Inject::AfterNestedSetMarkedText => {
            hook = Some(after_set_marked_text(move |view| {
                if !has_marked_text(view) {
                    write();
                }
            }));
        }
        Inject::TextDidChange => {
            let block = RcBlock::new(move |_: NonNull<NSNotification>| write());
            // SAFETY: the block takes the notification, as the method
            // requires; the observer is removed below.
            token = Some(unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(&NSString::from_str("NSTextDidChangeNotification")),
                    Some(&editor),
                    None,
                    &block,
                )
            });
        }
    }
    // SAFETY: as in `compose`.
    unsafe {
        let _: () = msg_send![&*editor, unmarkText];
    }
    if let Some(token) = token {
        // SAFETY: `token` is the observer `addObserverForName…` returned.
        unsafe { center.removeObserver(ProtocolObject::as_ref(&*token)) };
    }
    drop(hook);
    driver.pump(SETTLE);
    assert!(injected.get(), "{inject:?}: the write was injected");
    assert_eq!(
        text_of(&driver, input),
        "abnicd",
        "{kind:?}, {inject:?}: the write did not splice into the commit"
    );
    find_text(&driver, "Value: abnicd");
}

fn a_write_inside_a_commit_waits_for_it_in_a_text_input() {
    write_inside_a_commit(WidgetKind::TextInput, Inject::AfterNestedSetMarkedText);
}

fn a_write_inside_a_commit_waits_for_it_in_a_text_area() {
    write_inside_a_commit(WidgetKind::TextArea, Inject::AfterNestedSetMarkedText);
}

fn a_write_from_a_text_change_observer_waits_for_the_commit_in_a_text_input() {
    write_inside_a_commit(WidgetKind::TextInput, Inject::TextDidChange);
}

fn a_write_from_a_text_change_observer_waits_for_the_commit_in_a_text_area() {
    write_inside_a_commit(WidgetKind::TextArea, Inject::TextDidChange);
}

/// A one-way input: the app sets its text and never reads edits back. The
/// app's text changes while the user composes, so the write is held (by
/// the core, which knows of the composition from its `composing` report).
/// The user commits: the commit wins over the held write (the contract's
/// step 4), so the input keeps it, as in `HeadlessUi` taking the same
/// steps, and the native editor never showed the held write.
fn a_one_way_input_keeps_a_commit_over_a_held_write() {
    let app = || {
        App::new().window(
            Window::new("IME", || {
                let value = signal(String::new());
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(TextInput::new().text(move || value.get()))
                    .child(
                        Surface::new()
                            .on_hover(move |hovered| {
                                if hovered {
                                    value.set("from server".into());
                                }
                            })
                            .child(Text::new("Server")),
                    )
                    .into()
            })
            .size(320.0, 160.0),
        )
    };
    let mut driver = driver(app());
    let mut headless = aluminium_core::headless::HeadlessUi::new(app());
    let input = only(&driver, WidgetKind::TextInput);
    let surface = only(&driver, WidgetKind::Surface);
    let editor = compose(&mut driver, input, "ni");
    headless.compose_text(input, "ni");
    driver.perform(surface, NativeAction::Hover(true));
    driver.pump(SETTLE);
    headless.hover(surface, true);
    assert_eq!(editor.string().to_string(), "ni", "the write was held");

    commit(&mut driver, &editor, "日本");
    headless.commit_text(input, "日本");
    let expected = headless.widget(input).text.clone();
    assert_eq!(expected, "日本", "headless: the commit wins");
    assert_eq!(
        driver.snapshot(input).and_then(|s| s.text).as_deref(),
        Some(expected.as_str()),
        "the input shows what headless shows"
    );
}

/// The same commit in a bound text area: the binding takes the commit into
/// the model, so the discarded write does not come back.
fn a_bound_text_area_keeps_the_commit_over_a_held_write() {
    let mut driver = driver(held_write_app(true));
    make_key(&mut driver, WindowId(1));
    let area = only(&driver, WidgetKind::TextArea);
    let surface = only(&driver, WidgetKind::Surface);
    driver.perform(area, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = editor_of(&driver, area);
    mark(&mut driver, &editor, "ni");
    driver.perform(surface, NativeAction::Hover(true));
    driver.pump(SETTLE);
    find_text(&driver, "Value: from server");
    commit(&mut driver, &editor, "日本");
    assert_eq!(text_of(&driver, area), "日本");
    find_text(&driver, "Value: 日本");
}

/// How the app itself ends a composition, from code that runs on its own
/// (a timer, a reply from a server), not in answer to the user.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AppEnds {
    Disables,
    Hides,
    HidesItsParent,
}

/// The state of an [`ended_by_the_app`] window.
#[derive(Clone, Copy)]
struct Model {
    value: Signal<String>,
    enabled: Signal<bool>,
    hidden: Signal<bool>,
    parent_hidden: Signal<bool>,
    /// Every text the input's handler heard.
    heard: Signal<Vec<String>>,
}

/// A window with a text widget bound to a model, focused, that shows "ab",
/// typed, and then "ni", composed. The model has forgotten what it heard.
fn composing_input(kind: WidgetKind) -> (MacosTestDriver, WidgetId, Retained<NSTextView>, Model) {
    composing_input_with(kind, |input| input)
}

fn composing_input_with(
    kind: WidgetKind,
    content: impl Fn(View) -> View + 'static,
) -> (MacosTestDriver, WidgetId, Retained<NSTextView>, Model) {
    thread_local!(static MODEL: Cell<Option<Model>> = const { Cell::new(None) });
    let mut driver = driver(
        App::new().window(
            Window::new("IME", move || {
                let model = Model {
                    value: signal(String::new()),
                    enabled: signal(true),
                    hidden: signal(false),
                    parent_hidden: signal(false),
                    heard: signal(Vec::new()),
                };
                MODEL.set(Some(model));
                let hear = move |text: String| model.heard.update(|heard| heard.push(text));
                let input: View = if kind == WidgetKind::TextArea {
                    TextArea::new()
                        .bind(model.value)
                        .on_input(hear)
                        .enabled(move || model.enabled.get())
                        .hidden(move || model.hidden.get())
                        .into()
                } else {
                    TextInput::new()
                        .bind(model.value)
                        .on_input(hear)
                        .enabled(move || model.enabled.get())
                        .hidden(move || model.hidden.get())
                        .into()
                };
                Column::new()
                    .padding(16.0)
                    .child(
                        Surface::new()
                            .hidden(move || model.parent_hidden.get())
                            .child(content(input)),
                    )
                    .into()
            })
            .size(320.0, 240.0),
        ),
    );
    make_key(&mut driver, WindowId(1));
    let input = only(&driver, kind);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = editor_of(&driver, input);
    type_at_end(&mut driver, &editor, "ab");
    mark(&mut driver, &editor, "ni");
    let model = MODEL.get().expect("the window was built");
    assert_eq!(model.value.get(), "abni", "provisional text is passed on");
    model.heard.set(Vec::new());
    (driver, input, editor, model)
}

/// Apply what the app's own code asked for, outside any event.
fn flush(driver: &mut MacosTestDriver) {
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.run_for(SETTLE);
}

/// Disabling a field, or hiding it, ends the composition in it. AppKit
/// commits the marked text then, as it does when the focus moves on, and
/// the field shows it. The app hears it, once, as committed; what the app
/// writes from then on shows, also while the field is disabled or hidden,
/// and when it no longer is, the user goes on with it.
fn the_app_ends_a_composition(kind: WidgetKind, how: AppEnds) {
    let what = format!("{kind:?}, {how:?}");
    let (mut driver, input, editor, model) = composing_input(kind);
    let gone = |gone: bool| match how {
        AppEnds::Disables => model.enabled.set(!gone),
        AppEnds::Hides => model.hidden.set(gone),
        AppEnds::HidesItsParent => model.parent_hidden.set(gone),
    };
    gone(true);
    flush(&mut driver);
    assert!(!has_marked_text(&editor), "{what}: the composition is over");
    assert_eq!(text_of(&driver, input), "abni", "{what}: nothing is lost");
    assert_eq!(model.value.get(), "abni", "{what}: the app agrees");
    assert_eq!(model.heard.get(), ["abni"], "{what}: heard once");

    model.value.set("later".into());
    flush(&mut driver);
    assert_eq!(text_of(&driver, input), "later", "{what}: a write shows");

    gone(false);
    flush(&mut driver);
    assert_eq!(text_of(&driver, input), "later", "{what}: back again");
    model.value.set("again".into());
    flush(&mut driver);
    assert_eq!(text_of(&driver, input), "again", "{what}: so does the next");

    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let editor = editor_of(&driver, input);
    type_at_end(&mut driver, &editor, "x");
    assert_eq!(model.value.get(), "againx", "{what}: the user goes on");
}

fn a_composition_the_app_ends_in_a_text_input_is_reported_once() {
    for how in [AppEnds::Disables, AppEnds::Hides, AppEnds::HidesItsParent] {
        the_app_ends_a_composition(WidgetKind::TextInput, how);
    }
}

/// (A text area that is hidden keeps its marked text until the input method
/// commits it, which only a real one does: `NSTextView` has no field editor
/// to give up.)
fn a_composition_the_app_ends_in_a_text_area_is_reported_once() {
    the_app_ends_a_composition(WidgetKind::TextArea, AppEnds::Disables);
}

/// A write the backend gets while the text is still marked, or right after
/// the field is disabled but before the app can know what became of the
/// marked text: the user's text wins over both, as over any held write, and
/// the app hears it.
fn a_write_in_the_batch_that_ends_a_composition_gives_way_to_it() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        for after in [false, true] {
            // Also what the app heard last, and what the user composed.
            for text in ["server", "ab", "abni"] {
                let what = format!("{kind:?}, {text:?} written after: {after}");
                let (mut driver, input, _, model) = composing_input(kind);
                let set = |prop| Mutation::SetProp { id: input, prop };
                let mut batch = vec![set(Prop::Enabled(false))];
                batch.insert(usize::from(after), set(Prop::Text(text.into())));
                driver.apply(batch);
                driver.run_for(SETTLE);
                assert_eq!(text_of(&driver, input), "abni", "{what}");
                assert_eq!(model.heard.get(), ["abni"], "{what}");
                assert_eq!(model.value.get(), "abni", "{what}");
                model.value.set("later".into());
                flush(&mut driver);
                assert_eq!(text_of(&driver, input), "later", "{what}");
            }
        }
    }
}

/// The batch that disables the composing field also shows a sheet. That
/// blocks new input, but the field had taken this text: it is delivered.
fn a_composition_ended_behind_the_sheet_of_the_same_batch_is_reported() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let (mut driver, input, _, model) = composing_input_with(kind, |input| {
            Column::new()
                .child(input)
                .child(Button::new("Show").on_click(|| {
                    show_alert(
                        AlertOptions::new("Sheet")
                            .style(AlertStyle::Informational)
                            .button(AlertButton::new("OK"))
                            .behavior(AlertBehavior::Block)
                            .presentation(AlertPresentation::Native),
                        |_| {},
                    );
                }))
                .into()
        });
        driver.hold_next_alert();
        // Register a real sheet without moving focus out of the editor
        // before the batch that disables it.
        let mut batch = driver.core().handle_event(aluminium_core::Event::Clicked {
            id: only(&driver, WidgetKind::Button),
        });
        batch.insert(
            0,
            Mutation::SetProp {
                id: input,
                prop: Prop::Enabled(false),
            },
        );
        driver.apply(batch);
        driver.run_for(SETTLE);
        let shown = driver.window(WindowId(1)).expect("window").attachedSheet();
        assert!(shown.is_some(), "{kind:?}: the sheet is up");
        assert_eq!(text_of(&driver, input), "abni", "{kind:?}");
        assert_eq!(model.heard.get(), ["abni"], "{kind:?}");
    }
}

/// Commit and cancellation are told apart by what the input method did, not
/// by the texts: here it answers the app disabling the field by taking its
/// text out. The app's write stands then.
fn an_input_method_that_takes_its_text_back_as_the_field_goes_cancels() {
    let (mut driver, input, editor, model) = composing_input(WidgetKind::TextInput);
    let taking = editor.clone();
    let done = Cell::new(false);
    let block = RcBlock::new(move |_: NonNull<NSNotification>| {
        if !done.replace(true) {
            let empty = NSString::from_str("");
            // SAFETY: as in `compose`.
            unsafe {
                let _: () = msg_send![
                    &*taking,
                    setMarkedText: &*empty,
                    selectedRange: NSRange::new(0, 0),
                    replacementRange: NSRange::new(isize::MAX as usize, 0)
                ];
            }
        }
    });
    let center = NSNotificationCenter::defaultCenter();
    let name = NSString::from_str("NSTextDidEndEditingNotification");
    // SAFETY: the observer is removed below, before the block goes.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(&name), Some(&editor), None, &block)
    };
    model.value.set("server".into());
    model.enabled.set(false);
    flush(&mut driver);
    // SAFETY: the token of the observer added above.
    unsafe { center.removeObserver((*token).as_ref()) };
    assert_eq!(model.heard.get(), Vec::<String>::new(), "no user edit");
    assert_eq!(text_of(&driver, input), "server");
    assert_eq!(model.value.get(), "server");
}

/// The app stops showing the composing field, disabled first or not: nobody
/// is there to hear of its text.
fn a_composing_field_that_is_removed_reports_nothing() {
    thread_local!(static SHOWN: Cell<Option<Signal<bool>>> = const { Cell::new(None) });
    for disables in [false, true] {
        let heard = Rc::new(RefCell::new(Vec::<String>::new()));
        let hear = heard.clone();
        let mut driver = driver(App::new().window(Window::new("IME", move || {
            let shown = signal(true);
            SHOWN.set(Some(shown));
            let hear = hear.clone();
            Column::new()
                .padding(16.0)
                .child(Dyn::new(move || {
                    let hear = hear.clone();
                    if shown.get() {
                        TextInput::new()
                            .on_input(move |text| hear.borrow_mut().push(text))
                            .into()
                    } else {
                        Text::new("gone").into()
                    }
                }))
                .into()
        })));
        let input = only(&driver, WidgetKind::TextInput);
        compose(&mut driver, input, "ni");
        heard.borrow_mut().clear();
        SHOWN.get().expect("the window was built").set(false);
        let mut batch = driver.core().flush();
        if disables {
            batch.insert(
                0,
                Mutation::SetProp {
                    id: input,
                    prop: Prop::Enabled(false),
                },
            );
        }
        driver.apply(batch);
        driver.run_for(SETTLE);
        find_text(&driver, "gone");
        assert_eq!(
            *heard.borrow(),
            Vec::<String>::new(),
            "disabled: {disables}"
        );
    }
}

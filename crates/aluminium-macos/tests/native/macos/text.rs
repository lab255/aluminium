//! Text fields: scrolling cells and input-method composition.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Mutation, Prop, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2_app_kit::{NSControl, NSTextView};
use objc2_foundation::{NSRange, NSString};

use super::common::{driver, find_text, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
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

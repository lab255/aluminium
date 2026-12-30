//! Tab in a multi-line text field: it leaves by default, as in every other
//! field; with `TextTabKey::InsertsTab` it types a tab, and Ctrl-Tab leaves.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{TextTabKey, TextTabPress};
use aluminium_core::{Key, Modifiers, Shortcut, WidgetId, WidgetKind, WindowId};

const W: WindowId = WindowId(1);

fn both() -> Modifiers {
    Modifiers::CONTROL | Modifiers::SHIFT
}

/// A field, a text area with `tab`, a field; and a button that Ctrl-Tab
/// clicks, which counts.
fn form(tab: Signal<TextTabKey>, text: Signal<String>, hits: Signal<u32>) -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("Form", move || {
        Column::new()
            .child(TextInput::new())
            .child(TextArea::new().bind(text).tab_key(tab))
            .child(TextInput::new())
            .child(
                Button::new("Next page")
                    .shortcut(Shortcut::new(Key::Tab, Modifiers::CONTROL))
                    .on_click(move || hits.update(|n| *n += 1)),
            )
            .into()
    })))
}

fn stops(ui: &HeadlessUi) -> [WidgetId; 3] {
    // Ids rise in document order in a window built once.
    let mut ids: Vec<WidgetId> = ui.widgets.keys().copied().collect();
    ids.sort();
    let mut fields = ids.into_iter().filter(|id| {
        matches!(
            ui.widget(*id).kind,
            WidgetKind::TextInput | WidgetKind::TextArea
        )
    });
    std::array::from_fn(|_| fields.next().expect("three fields"))
}

#[test]
fn tab_leaves_a_text_area_by_default() {
    let text = signal("kept".to_string());
    let hits = signal(0);
    let mut ui = form(signal(TextTabKey::default()), text, hits);
    let [before, area, after] = stops(&ui);
    ui.focus(area);
    ui.press_key(W, Key::Tab, Modifiers::NONE);
    assert_eq!(ui.focused(), Some(after));
    ui.press_key(W, Key::Tab, Modifiers::SHIFT);
    assert_eq!(ui.focused(), Some(area));
    ui.press_key(W, Key::Tab, Modifiers::SHIFT);
    assert_eq!(ui.focused(), Some(before));
    // Ctrl-Shift-Tab leaves too; Ctrl-Tab is the window's shortcut's first.
    ui.focus(area);
    ui.press_key(W, Key::Tab, both());
    assert_eq!(ui.focused(), Some(before));
    ui.focus(area);
    ui.press_key(W, Key::Tab, Modifiers::CONTROL);
    assert_eq!((ui.focused(), hits.get_untracked()), (Some(area), 1));
    assert_eq!(text.get_untracked(), "kept");
}

#[test]
fn an_editor_types_tabs_and_ctrl_tab_leaves_it() {
    let text = signal("one two".to_string());
    let hits = signal(0);
    let tab = signal(TextTabKey::InsertsTab);
    let mut ui = form(tab, text, hits);
    let [before, area, after] = stops(&ui);
    ui.focus(area);
    // Over the selection, with the caret behind the tab.
    ui.select_text(area, 3..4);
    ui.press_key(W, Key::Tab, Modifiers::NONE);
    assert_eq!(text.get_untracked(), "one\ttwo");
    ui.press_key(W, Key::Tab, Modifiers::NONE);
    assert_eq!(text.get_untracked(), "one\t\ttwo");
    // Shift-Tab stays and changes nothing.
    ui.press_key(W, Key::Tab, Modifiers::SHIFT);
    assert_eq!(ui.focused(), Some(area));
    assert_eq!(text.get_untracked(), "one\t\ttwo");
    // The way out comes before the window's shortcut.
    ui.press_key(W, Key::Tab, Modifiers::CONTROL);
    assert_eq!((ui.focused(), hits.get_untracked()), (Some(after), 0));
    ui.focus(area);
    ui.press_key(W, Key::Tab, both());
    assert_eq!(ui.focused(), Some(before));
    // The choice follows its signal.
    ui.focus(area);
    tab.set(TextTabKey::MovesFocus);
    ui.flush();
    ui.press_key(W, Key::Tab, Modifiers::NONE);
    assert_eq!(ui.focused(), Some(after));
    assert_eq!(text.get_untracked(), "one\t\ttwo");
}

#[test]
fn a_composition_has_tab_first_whatever_the_choice() {
    for choice in [TextTabKey::MovesFocus, TextTabKey::InsertsTab] {
        let mut ui = form(signal(choice), signal(String::new()), signal(0));
        let [_, area, _] = stops(&ui);
        ui.focus(area);
        ui.compose_text(area, "に");
        for held in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CONTROL] {
            ui.press_key(W, Key::Tab, held);
            assert_eq!(ui.focused(), Some(area), "{choice:?} {held:?}");
            assert_eq!(ui.widget(area).text, "に");
        }
    }
}

/// The rule itself, which every backend asks.
#[test]
fn only_a_field_that_takes_typing_keeps_tab() {
    use TextTabKey::*;
    let forward = |forward| Some(TextTabPress::Leaves { forward });
    for (choice, editable) in [(MovesFocus, true), (Unknown, true), (InsertsTab, false)] {
        for (held, on) in [
            (Modifiers::NONE, true),
            (Modifiers::SHIFT, false),
            (Modifiers::CONTROL, true),
            (both(), false),
        ] {
            assert_eq!(choice.press(Key::Tab, held, editable), forward(on));
        }
    }
    for choice in [MovesFocus, InsertsTab] {
        assert_eq!(choice.press(Key::Enter, Modifiers::NONE, true), None);
        for held in [Modifiers::ALT, Modifiers::META] {
            assert_eq!(choice.press(Key::Tab, held, true), None);
        }
    }
}

/// Tab moves on from every other focusable control as well, once nothing
/// has taken it.
#[test]
fn tab_moves_on_from_the_other_controls() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Form", || {
        Column::new()
            .child(Button::new("One"))
            .child(Checkbox::new("Two"))
            .child(Slider::new(0.0, 1.0))
            .into()
    })));
    for kind in [
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::Slider,
        WidgetKind::Button,
    ] {
        ui.press_key(W, Key::Tab, Modifiers::NONE);
        assert_eq!(ui.focused(), Some(ui.only(kind)));
    }
}

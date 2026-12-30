//! Tab in a multi-line text field: it leaves by default, as in every other
//! field; with `TextTabKey::InsertsTab` it types a tab, and Ctrl-Tab leaves.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{TextTabKey, TextTabPress};
use aluminium_core::runtime::UiCore;
use aluminium_core::{Key, Modifiers, Platform, Shortcut, WidgetId, WidgetKind, WindowId};

const W: WindowId = WindowId(1);
const KEYBOARDS: [Platform; 3] = [Platform::MacOS, Platform::Windows, Platform::Linux];

fn both() -> Modifiers {
    Modifiers::CONTROL | Modifiers::SHIFT
}

/// `app` with the keyboard of `platform`.
fn with_keyboard(platform: Platform, app: App) -> HeadlessUi {
    let core = UiCore::new(app);
    core.set_keyboard_platform(platform);
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

/// Press Tab with the keys `held` on the keyboard. Ctrl is the Control key,
/// whichever host the test runs on: `press_key` takes the host's convention,
/// where it may stand for Command.
fn tab(ui: &mut HeadlessUi, held: Modifiers) {
    let held = ui.platform_modifiers(held);
    ui.press_key(W, Key::Tab, held);
}

/// On the keyboard of `platform`: a field, a text area with `tab`, a field;
/// and a button that Ctrl-Tab clicks, which counts.
fn form(
    platform: Platform,
    tab: Signal<TextTabKey>,
    text: Signal<String>,
    hits: Signal<u32>,
) -> HeadlessUi {
    // The Control key, as in `tab`.
    let control = Modifiers::CONTROL.for_platform(Platform::current(), platform);
    let app = App::new().window(Window::new("Form", move || {
        Column::new()
            .child(TextInput::new())
            .child(TextArea::new().bind(text).tab_key(tab))
            .child(TextInput::new())
            .child(
                Button::new("Next page")
                    .shortcut(Shortcut::new(Key::Tab, control))
                    .on_click(move || hits.update(|n| *n += 1)),
            )
            .into()
    }));
    with_keyboard(platform, app)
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
    for platform in KEYBOARDS {
        let text = signal("kept".to_string());
        let hits = signal(0);
        let mut ui = form(platform, signal(TextTabKey::default()), text, hits);
        let [before, area, after] = stops(&ui);
        ui.focus(area);
        tab(&mut ui, Modifiers::NONE);
        assert_eq!(ui.focused(), Some(after), "{platform:?}");
        tab(&mut ui, Modifiers::SHIFT);
        assert_eq!(ui.focused(), Some(area), "{platform:?}");
        tab(&mut ui, Modifiers::SHIFT);
        assert_eq!(ui.focused(), Some(before), "{platform:?}");
        // Ctrl-Shift-Tab leaves too; Ctrl-Tab is the window's shortcut's
        // first.
        ui.focus(area);
        tab(&mut ui, both());
        assert_eq!(ui.focused(), Some(before), "{platform:?}");
        ui.focus(area);
        tab(&mut ui, Modifiers::CONTROL);
        let now = (ui.focused(), hits.get_untracked());
        assert_eq!(now, (Some(area), 1), "{platform:?}");
        assert_eq!(text.get_untracked(), "kept");
    }
}

#[test]
fn an_editor_types_tabs_and_ctrl_tab_leaves_it() {
    for platform in KEYBOARDS {
        let text = signal("one two".to_string());
        let hits = signal(0);
        let choice = signal(TextTabKey::InsertsTab);
        let mut ui = form(platform, choice, text, hits);
        let [before, area, after] = stops(&ui);
        ui.focus(area);
        // Over the selection, with the caret behind the tab.
        ui.select_text(area, 3..4);
        tab(&mut ui, Modifiers::NONE);
        assert_eq!(text.get_untracked(), "one\ttwo", "{platform:?}");
        tab(&mut ui, Modifiers::NONE);
        assert_eq!(text.get_untracked(), "one\t\ttwo", "{platform:?}");
        // Shift-Tab stays and changes nothing.
        tab(&mut ui, Modifiers::SHIFT);
        assert_eq!(ui.focused(), Some(area), "{platform:?}");
        assert_eq!(text.get_untracked(), "one\t\ttwo", "{platform:?}");
        // The way out comes before the window's shortcut.
        tab(&mut ui, Modifiers::CONTROL);
        let now = (ui.focused(), hits.get_untracked());
        assert_eq!(now, (Some(after), 0), "{platform:?}");
        ui.focus(area);
        tab(&mut ui, both());
        assert_eq!(ui.focused(), Some(before), "{platform:?}");
        // The choice follows its signal.
        ui.focus(area);
        choice.set(TextTabKey::MovesFocus);
        ui.flush();
        tab(&mut ui, Modifiers::NONE);
        assert_eq!(ui.focused(), Some(after), "{platform:?}");
        assert_eq!(text.get_untracked(), "one\t\ttwo", "{platform:?}");
    }
}

#[test]
fn a_composition_has_tab_first_whatever_the_choice() {
    for platform in KEYBOARDS {
        for choice in [TextTabKey::MovesFocus, TextTabKey::InsertsTab] {
            let mut ui = form(platform, signal(choice), signal(String::new()), signal(0));
            let [_, area, _] = stops(&ui);
            ui.focus(area);
            ui.compose_text(area, "に");
            for held in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CONTROL] {
                tab(&mut ui, held);
                assert_eq!(ui.focused(), Some(area), "{platform:?} {choice:?} {held:?}");
                assert_eq!(ui.widget(area).text, "に");
            }
        }
    }
}

/// An editor built again without its choice is the same one, with what the
/// user typed in it, and Tab leaves it from then on.
#[test]
fn an_editor_that_types_tabs_no_longer_keeps_its_draft() {
    let types = signal(true);
    let app = App::new().window(Window::new("Editor", move || {
        Column::new()
            .child(Dyn::new(move || {
                let area = TextArea::new();
                match types.get() {
                    true => area.tab_key(TextTabKey::InsertsTab).into(),
                    false => area.into(),
                }
            }))
            .child(TextInput::new())
            .into()
    }));
    let mut ui = HeadlessUi::new(app);
    let area = ui.only(WidgetKind::TextArea);
    ui.focus(area);
    ui.type_text(area, "unsaved draft");
    ui.select_text(area, 2..6);
    for now in [false, true, false] {
        types.set(now);
        ui.flush();
        assert_eq!(ui.only(WidgetKind::TextArea), area, "the same widget");
        assert_eq!(ui.focused(), Some(area));
        assert_eq!(ui.widget(area).text, "unsaved draft");
        assert_eq!(ui.widget(area).text_selection, 2..6);
    }
    tab(&mut ui, Modifiers::NONE);
    assert_eq!(ui.focused(), Some(ui.only(WidgetKind::TextInput)));
    assert_eq!(ui.widget(area).text, "unsaved draft");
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
        tab(&mut ui, Modifiers::NONE);
        assert_eq!(ui.focused(), Some(ui.only(kind)));
    }
}

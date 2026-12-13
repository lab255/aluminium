//! Themed controls on AppKit: what a theme change keeps.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetKind, WindowId};

use super::common::{driver, find_text, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "themed::a_focused_field_keeps_its_selection_across_a_rebuild_and_a_theme_change",
        a_focused_field_keeps_its_selection_across_a_rebuild_and_a_theme_change,
    ),
    (
        "themed::a_themed_button_keeps_its_shortcut",
        a_themed_button_keeps_its_shortcut,
    ),
];

/// A focused field whose enclosing view rebuilds keeps counting as focused,
/// so a theme change after the rebuild leaves the field (and the user's
/// selection in it) alone while the checkbox beside it changes tier.
fn a_focused_field_keeps_its_selection_across_a_rebuild_and_a_theme_change() {
    let theme = signal(Theme::macos());
    let around = signal(0u32);
    let app = App::new().window(
        Window::new("Themed", move || {
            let name = signal(String::from("abcdef"));
            // Mutations flush on dispatch, so the test drives the rebuild
            // and the theme change through buttons outside the scope.
            Column::new()
                .child(Button::new("Rebuild").on_click(move || around.update(|n| *n += 1)))
                .child(Button::new("Switch").on_click(move || theme.set(Theme::aluminium())))
                .child(ThemeScope::new(
                    theme,
                    Dyn::new(move || {
                        let _ = around.get();
                        Column::new()
                            .padding(16.0)
                            .gap(8.0)
                            .child(TextInput::new().bind(name))
                            .child(Checkbox::new("Notify"))
                            .into()
                    }),
                ))
                .into()
        })
        .size(320.0, 240.0),
    );
    let mut driver = driver(app);
    make_key(&mut driver, WindowId(1));
    let field = only(&driver, WidgetKind::TextInput);
    only(&driver, WidgetKind::Checkbox);

    driver.select_text(field, 2, 3).expect("select");
    driver.pump(SETTLE);
    assert_eq!(driver.text_selection(field), Ok((2, 3)));

    driver.perform(find_text(&driver, "Rebuild"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        only(&driver, WidgetKind::TextInput),
        field,
        "the rebuild reused the field"
    );

    driver.perform(find_text(&driver, "Switch"), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(
        driver.widget_ids().into_iter().all(|id| driver
            .snapshot(id)
            .is_none_or(|s| s.kind != WidgetKind::Checkbox)),
        "the checkbox changed tier at once"
    );
    assert_eq!(
        only(&driver, WidgetKind::TextInput),
        field,
        "the same field"
    );
    assert_eq!(
        driver.text_selection(field),
        Ok((2, 3)),
        "the selection survives the theme change"
    );
    assert_eq!(
        driver.snapshot(field).and_then(|s| s.text).as_deref(),
        Some("abcdef")
    );
}

/// A themed button keeps its shortcut (`surface_key_equivalents`): under
/// `Theme::aluminium`, which names the themed tier, the button is a
/// surface, and its shortcut clicks it from a focused text field, as a
/// native button's does.
fn a_themed_button_keeps_its_shortcut() {
    let saves = signal(0u32);
    let app = App::new().window(
        Window::new("Themed", move || {
            Column::new()
                .child(Text::dynamic(move || format!("Saves: {}", saves.get())))
                .child(ThemeScope::new(
                    signal(Theme::aluminium()),
                    Column::new()
                        .padding(16.0)
                        .gap(8.0)
                        .child(TextInput::new().a11y_label("Name"))
                        .child(
                            Button::new("Save")
                                .shortcut(aluminium_core::Shortcut::primary('s'))
                                .on_click(move || saves.update(|n| *n += 1))
                                .test_id("save"),
                        ),
                ))
                .into()
        })
        .size(320.0, 240.0),
    );
    let mut driver = driver(app);
    make_key(&mut driver, WindowId(1));
    let save = driver
        .widget_ids()
        .into_iter()
        .find(|&id| {
            driver.view(id).is_some_and(|v| {
                objc2_app_kit::NSAccessibility::accessibilityIdentifier(&*v)
                    .is_some_and(|i| i.to_string() == "save")
            })
        })
        .expect("the Save button");
    assert_eq!(
        driver.snapshot(save).map(|s| s.kind),
        Some(WidgetKind::Surface),
        "themed"
    );
    let field = only(&driver, WidgetKind::TextInput);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    driver
        .key_press(
            WindowId(1),
            aluminium_core::Key::Character('s'),
            aluminium_core::Modifiers::META,
        )
        .unwrap();
    driver.pump(SETTLE);
    find_text(&driver, "Saves: 1");
}

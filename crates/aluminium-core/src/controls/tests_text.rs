//! Field chrome and borderless text (WS-2 Phase C2): the structural
//! `FieldChrome` marker on a themed field's chrome, and plain editors in
//! both tiers.

use super::tests::{focus, ui};
use crate::headless::HeadlessUi;
use crate::protocol::{AccessibilityRole, NativeParent, WidgetKind};
use crate::theme::{ComponentStyle, ControlStyle, MetricToken, StateStyle, Theme, ThemeScope};
use crate::view::{Column, SecureInput, Surface, TextArea, TextInput, View};

/// The surfaces carrying `FieldChrome`.
fn field_chromes(ui: &HeadlessUi) -> Vec<crate::protocol::WidgetId> {
    ui.widgets
        .iter()
        .filter(|(_, w)| w.chrome.field_chrome)
        .map(|(id, _)| *id)
        .collect()
}

#[test]
fn a_themed_text_fields_chrome_carries_the_field_chrome_marker() {
    // A theme whose field chrome paints nothing at rest: the marker is
    // structural, not read from paint.
    let mut bare = Theme::aluminium();
    bare.components.text_field = ComponentStyle {
        focused: StateStyle::default().border(crate::theme::ColorToken::Accent, 2.0),
        ..ComponentStyle::default()
    };
    let mut ui = ui(move || {
        ThemeScope::new(
            bare.clone(),
            Column::new()
                .child(
                    TextInput::new()
                        .a11y_label("Themed")
                        .test_id("themed")
                        .control_style(ControlStyle::Themed),
                )
                .child(
                    SecureInput::new()
                        .a11y_label("Secret")
                        .test_id("secret")
                        .control_style(ControlStyle::Themed),
                )
                .child(
                    TextInput::new()
                        .a11y_label("Native")
                        .test_id("native")
                        .control_style(ControlStyle::Native),
                )
                // A plain native field in an ordinary painted group keeps
                // its frame: that group is not field chrome.
                .child(
                    Surface::new()
                        .a11y_role(AccessibilityRole::Group)
                        .background(crate::protocol::Rgba::rgb(240, 240, 240))
                        .border_color(crate::protocol::Rgba::rgb(0, 0, 0))
                        .border_width(1.0)
                        .test_id("panel")
                        .child(
                            TextInput::new()
                                .a11y_label("In panel")
                                .control_style(ControlStyle::Native),
                        ),
                )
                .child(super::SearchField::new().a11y_label("Search")),
        )
        .into()
    });
    ui.flush();
    let chromes = field_chromes(&ui);
    assert_eq!(
        chromes.len(),
        3,
        "the text, secure and search fields' chrome"
    );
    for id in ["themed", "secret"] {
        let editor = ui.find_by_test_id(id).unwrap();
        let NativeParent::SurfaceContent(chrome) = ui.widget(editor).parent else {
            panic!("{id}: a themed editor sits in its chrome");
        };
        assert!(chromes.contains(&chrome), "{id}: its chrome is marked");
        assert_eq!(ui.widget(chrome).kind, WidgetKind::Surface);
    }
    let panel = ui.find_by_test_id("panel").unwrap();
    assert!(!ui.widget(panel).chrome.field_chrome);
    let native = ui.find_by_test_id("native").unwrap();
    assert!(
        matches!(
            ui.widget(native).parent,
            NativeParent::ScrollContent(_) | NativeParent::Window(_)
        ),
        "a native editor has no chrome"
    );
}

/// The theme, a borderless and a bordered themed field, the editors'
/// test ids `plain` and `boxed`.
fn plain_and_boxed(theme: Theme) -> HeadlessUi {
    ui(move || -> View {
        ThemeScope::new(
            theme.clone(),
            Column::new()
                .child(
                    TextInput::new()
                        .borderless()
                        .font_size(22.0)
                        .a11y_label("Title")
                        .test_id("plain")
                        .control_style(ControlStyle::Themed),
                )
                .child(
                    TextInput::new()
                        .a11y_label("Name")
                        .test_id("boxed")
                        .control_style(ControlStyle::Themed),
                ),
        )
        .into()
    })
}

fn chrome_of(ui: &HeadlessUi, editor: crate::protocol::WidgetId) -> crate::protocol::WidgetId {
    match ui.widget(editor).parent {
        NativeParent::SurfaceContent(chrome) => chrome,
        other => panic!("not in chrome: {other:?}"),
    }
}

#[test]
fn a_borderless_themed_field_draws_no_box_and_shows_focus_by_idiom() {
    let ring = |t: &Theme| t.metrics.get(MetricToken::FocusRingWidth);
    for (theme, ring_on_focus) in [
        (Theme::macos(), false),
        (Theme::fluent(), false),
        (Theme::adwaita(), true),
    ] {
        let name = format!("{:?}", theme.idiom);
        let width = ring(&theme);
        let mut ui = plain_and_boxed(theme);
        let plain = ui.find_by_test_id("plain").unwrap();
        let boxed = ui.find_by_test_id("boxed").unwrap();
        let (pc, bc) = (chrome_of(&ui, plain), chrome_of(&ui, boxed));
        assert!(
            ui.widget(pc).chrome.field_chrome,
            "{name}: still field chrome"
        );
        assert!(
            ui.widget(plain).chrome.borderless,
            "{name}: the editor is plain too"
        );
        assert!(!ui.widget(boxed).chrome.borderless, "{name}");
        // At rest: no fill, no border; the boxed field has both.
        let clear = |c: Option<crate::protocol::Rgba>| c.is_none_or(|c| c.a == 0);
        assert!(clear(ui.widget(pc).background), "{name}: no fill");
        assert_eq!(ui.widget(pc).border_width, 0.0, "{name}: no border");
        assert!(
            !clear(ui.widget(bc).background),
            "{name}: a boxed field is filled"
        );
        assert!(ui.widget(bc).border_width > 0.0, "{name}");
        // Focused: the ring only where the idiom shows one on a flat field.
        focus(&mut ui, plain);
        let w = ui.widget(pc);
        if ring_on_focus {
            assert_eq!(w.border_width, width, "{name}: the focus ring");
        } else {
            assert_eq!(w.border_width, 0.0, "{name}: the caret alone shows focus");
        }
        assert!(clear(ui.widget(pc).background), "{name}: still no fill");
    }
}

#[test]
fn a_borderless_native_editor_carries_the_prop_and_no_chrome() {
    let mut ui = ui(|| {
        Column::new()
            .child(
                TextInput::new()
                    .borderless()
                    .a11y_label("Title")
                    .test_id("title")
                    .control_style(ControlStyle::Native),
            )
            .child(
                SecureInput::new()
                    .borderless()
                    .a11y_label("Secret")
                    .test_id("secret")
                    .control_style(ControlStyle::Native),
            )
            .child(
                TextArea::new()
                    .borderless()
                    .a11y_label("Body")
                    .test_id("body"),
            )
            .child(TextArea::new().a11y_label("Notes").test_id("notes"))
            .into()
    });
    ui.flush();
    for id in ["title", "secret", "body"] {
        let w = ui.widget(ui.find_by_test_id(id).unwrap());
        assert!(w.chrome.borderless, "{id}");
        assert!(
            !matches!(w.parent, NativeParent::SurfaceContent(_)),
            "{id}: no chrome"
        );
    }
    let notes = ui.find_by_test_id("notes").unwrap();
    assert!(
        !ui.widget(notes).chrome.borderless,
        "a text area keeps its frame by default"
    );
    assert!(field_chromes(&ui).is_empty());
}

#[test]
fn only_gnome_keeps_the_focus_ring_on_a_plain_field() {
    for (theme, ring) in [
        (Theme::macos(), false),
        (Theme::fluent(), false),
        (Theme::adwaita(), true),
        (Theme::aluminium(), false),
    ] {
        let focused = theme.components.plain_text_field.focused;
        assert_eq!(focused.border.is_none(), ring, "{:?}", theme.idiom);
    }
}

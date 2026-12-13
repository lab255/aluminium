//! Headless tests for the themed tier, round two (WS-2 Phase C): keyboard
//! roles on themed buttons, container styles, the tier swap on a theme
//! change, accessibility of themed state, and the Windows `Auto` table.

use super::tests::{counter, focus, ui, ui_on};
use crate::app::{App, Window};
use crate::headless::HeadlessUi;
use crate::protocol::{ButtonRole, Key, Modifiers};
use crate::reactive::signal;
use crate::theme::{Platform, Theme};
use crate::view::{Button, Column, TextInput, View};

/// A headless UI on `platform`'s idiom with the app's theme `theme`.
fn themed_app(platform: Platform, theme: Theme, view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::with_metrics(
        App::new().theme(theme).window(Window::new("t", view)),
        super::tests::PlatformAs(platform),
    )
}

// ---- Task 1: keyboard roles on themed buttons ----

/// Under `Theme::aluminium` (every control themed) plain Return clicks the
/// themed default button and plain Escape the themed cancel button, on
/// every platform, while focus is on a control that does not take the key
/// (a text field).
#[test]
fn return_and_escape_reach_themed_default_and_cancel_buttons() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let (ok, on_ok) = counter();
        let (cancel, on_cancel) = counter();
        let mut ui = themed_app(platform, Theme::aluminium(), move || {
            Column::new()
                .child(TextInput::new().a11y_label("Name").test_id("name"))
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(on_cancel.clone())
                        .test_id("cancel"),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(on_ok.clone())
                        .test_id("ok"),
                )
                .into()
        });
        let ok_id = ui.find_by_test_id("ok").unwrap();
        assert_eq!(
            ui.widget(ok_id).kind,
            crate::protocol::WidgetKind::Surface,
            "{platform:?}: themed under Theme::aluminium"
        );
        assert_eq!(ui.widget(ok_id).button_role, ButtonRole::Default);
        let name = ui.find_by_test_id("name").unwrap();
        let editor = ui
            .native_children(crate::protocol::NativeParent::SurfaceContent(name))
            .into_iter()
            .find(|c| ui.widget(*c).kind == crate::protocol::WidgetKind::TextInput)
            .unwrap_or(name);
        ui.focus(editor);
        let window = ui.window_of(ok_id);
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        assert_eq!((ok.get(), cancel.get()), (1, 0), "{platform:?}: Return");
        ui.press_key(window, Key::Escape, Modifiers::NONE);
        assert_eq!((ok.get(), cancel.get()), (1, 1), "{platform:?}: Escape");
        // With nothing focused, too.
        ui.blur();
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        ui.press_key(window, Key::Escape, Modifiers::NONE);
        assert_eq!((ok.get(), cancel.get()), (2, 2), "{platform:?}: unfocused");
        // A modified Return is not the default button's.
        ui.press_key(window, Key::Enter, Modifiers::SHIFT);
        assert_eq!(ok.get(), 2, "{platform:?}: Shift-Return");
    }
}

/// Return has one owner: a focused themed button that is not the default
/// takes it where the platform's focused buttons do (`ReturnKey::
/// FocusedControl`: Windows, GNOME), and the themed default button does
/// not also fire. On macOS (`ReturnKey::DefaultButton`) Return goes to the
/// default button.
#[test]
fn a_focused_themed_button_or_the_themed_default_button_owns_return() {
    for (platform, focused_takes_it) in [
        (Platform::Windows, true),
        (Platform::Linux, true),
        (Platform::MacOS, false),
    ] {
        let (preview, on_preview) = counter();
        let (ok, on_ok) = counter();
        let mut ui = themed_app(platform, Theme::aluminium(), move || {
            Column::new()
                .child(
                    Button::new("Preview")
                        .on_click(on_preview.clone())
                        .test_id("preview"),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(on_ok.clone()),
                )
                .into()
        });
        let id = ui.find_by_test_id("preview").unwrap();
        focus(&mut ui, id);
        let window = ui.window_of(id);
        ui.press_key(window, Key::Enter, Modifiers::NONE);
        let expected = if focused_takes_it { (1, 0) } else { (0, 1) };
        assert_eq!((preview.get(), ok.get()), expected, "{platform:?}");
        // Space presses the focused button everywhere, never the default.
        ui.key_down(id, Key::Space, Modifiers::NONE);
        assert_eq!(
            (preview.get(), ok.get()),
            (expected.0 + 1, expected.1),
            "{platform:?}: Space"
        );
    }
}

/// A focused themed default button on macOS is pressed once by Return (as
/// the default button), not twice.
#[test]
fn a_focused_themed_default_button_fires_once_on_return() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let (ok, on_ok) = counter();
        let mut ui = themed_app(platform, Theme::aluminium(), move || {
            Button::new("OK")
                .role(ButtonRole::Default)
                .on_click(on_ok.clone())
                .test_id("ok")
                .into()
        });
        let id = ui.find_by_test_id("ok").unwrap();
        focus(&mut ui, id);
        ui.press_key(ui.window_of(id), Key::Enter, Modifiers::NONE);
        assert_eq!(ok.get(), 1, "{platform:?}");
    }
}

/// A disabled themed default or cancel button holds no keyboard role: it
/// neither fires nor keeps Return and Escape from the window's enabled
/// default and cancel buttons. Enabling it gives the role back.
#[test]
fn a_disabled_themed_default_button_does_not_take_return() {
    let enabled = signal(false);
    let (themed_ok, on_themed_ok) = counter();
    let (themed_cancel, on_themed_cancel) = counter();
    let (native_ok, on_native_ok) = counter();
    let (native_cancel, on_native_cancel) = counter();
    let mut ui = ui(move || {
        Column::new()
            .child(
                Button::new("Apply")
                    .role(ButtonRole::Default)
                    .enabled(move || enabled.get())
                    .on_click(on_themed_ok.clone())
                    .test_id("themed")
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .child(
                Button::new("Close")
                    .role(ButtonRole::Cancel)
                    .enabled(move || enabled.get())
                    .on_click(on_themed_cancel.clone())
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .child(
                Button::new("OK")
                    .role(ButtonRole::Default)
                    .on_click(on_native_ok.clone()),
            )
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(on_native_cancel.clone()),
            )
            .into()
    });
    let id = ui.find_by_test_id("themed").unwrap();
    let window = ui.window_of(id);
    ui.press_key(window, Key::Enter, Modifiers::NONE);
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert_eq!(
        (themed_ok.get(), themed_cancel.get()),
        (0, 0),
        "disabled: no click"
    );
    assert_eq!(
        (native_ok.get(), native_cancel.get()),
        (1, 1),
        "the enabled buttons get the keys"
    );
    enabled.set(true);
    ui.flush();
    ui.press_key(window, Key::Enter, Modifiers::NONE);
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    // A role surface comes before the window's buttons.
    assert_eq!((themed_ok.get(), themed_cancel.get()), (1, 1), "enabled");
    assert_eq!((native_ok.get(), native_cancel.get()), (1, 1));
}

/// Only Default and Cancel are keyboard roles: a normal or destructive
/// themed button puts no role on its surface.
#[test]
fn only_default_and_cancel_put_a_keyboard_role_on_the_surface() {
    let mut ui = ui_on(Platform::MacOS, || {
        Column::new()
            .child(
                Button::new("Delete")
                    .role(ButtonRole::Destructive)
                    .test_id("d")
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .child(
                Button::new("Plain")
                    .test_id("p")
                    .control_style(crate::theme::ControlStyle::Themed),
            )
            .into()
    });
    ui.flush();
    for id in ["d", "p"] {
        let id = ui.find_by_test_id(id).unwrap();
        assert_eq!(ui.widget(id).button_role, ButtonRole::Normal);
    }
}

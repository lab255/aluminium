//! Alerts and dialogs: order by idiom, Return and Escape by role, and a
//! destructive action never the default.

use super::{mount, theme, Caps, PLATFORMS};
use crate::components::shell::{alert_order, ActionRole, Alert, AlertAction, Dialog};
use crate::inspect::{AlertResponse, BackendTestDriver};
use crate::protocol::{ButtonRole, Key, Modifiers, WindowId};
use crate::reactive::signal;
use crate::theme::{Idiom, Platform};
use crate::view::{Button, Column, TextInput};
use crate::{App, Window};

const W: WindowId = WindowId(1);

/// An alert with default, cancel and destructive actions: Save, Cancel,
/// Don't Save.
fn save_alert() -> Alert {
    Alert::new("Save changes?")
        .action(AlertAction::default("Save"))
        .action(AlertAction::cancel())
        .action(AlertAction::destructive("Don't Save"))
}

#[test]
fn actions_are_ordered_by_the_idiom() {
    use ActionRole::*;
    let roles = [Default, Cancel, Destructive];
    let titles = ["Save", "Cancel", "Don't Save"];
    let expected = [
        (Platform::MacOS, ["Don't Save", "Cancel", "Save"]),
        (Platform::Windows, ["Save", "Don't Save", "Cancel"]),
        (Platform::Linux, ["Cancel", "Don't Save", "Save"]),
    ];
    for (platform, want) in expected {
        let order = alert_order(&Idiom::for_platform(platform), &roles);
        let got: Vec<&str> = order.iter().map(|&i| titles[i]).collect();
        assert_eq!(got, want, "{platform:?}");
    }
    // A destructive action with no default takes the primary place.
    let roles = [Cancel, Destructive];
    for (platform, want) in [
        (Platform::MacOS, [0, 1]),
        (Platform::Windows, [1, 0]),
        (Platform::Linux, [0, 1]),
    ] {
        assert_eq!(
            alert_order(&Idiom::for_platform(platform), &roles),
            want,
            "{platform:?}"
        );
    }
}

/// Mount a window whose button shows `alert` and records the choice.
fn shown(
    platform: Platform,
    alert: impl Fn() -> Alert + 'static,
) -> (
    crate::headless::HeadlessUi,
    crate::Signal<Vec<Option<usize>>>,
) {
    let chosen = signal(Vec::<Option<usize>>::new());
    let app = App::new().window(Window::new("t", move || {
        let alert = std::rc::Rc::new(alert());
        Button::new("Ask")
            .on_click(move || {
                let a = (*alert).clone();
                a.on_choose(move |c| chosen.update(|v| v.push(c))).show();
            })
            .into()
    }));
    (mount(app, platform, Caps::Full), chosen)
}

#[test]
fn an_alert_is_ordered_per_idiom_and_return_and_escape_follow_roles() {
    for (name, platform) in PLATFORMS {
        let (mut ui, chosen) = shown(platform, save_alert);
        ui.click("Ask");
        let (_, alert) = ui.only_alert();
        let titles: Vec<&str> = alert.buttons.iter().map(|b| b.title.as_str()).collect();
        let want: &[&str] = match platform {
            Platform::MacOS => &["Don't Save", "Cancel", "Save"],
            Platform::Windows => &["Save", "Don't Save", "Cancel"],
            _ => &["Cancel", "Don't Save", "Save"],
        };
        assert_eq!(titles, want, "{name}");
        // The destructive button is never the default.
        for b in &alert.buttons {
            let role_ok = match b.title.as_str() {
                "Save" => b.role == ButtonRole::Default,
                "Cancel" => b.role == ButtonRole::Cancel,
                _ => b.role == ButtonRole::Destructive,
            };
            assert!(role_ok, "{name}: {b:?}");
        }
        let id = ui.only_alert().0;
        ui.complete_alert(id, None);

        // Return chooses Save (declared 0), Escape Cancel (declared 1),
        // wherever the idiom puts them.
        ui.respond_to_next_alert(AlertResponse::Key(Key::Enter))
            .unwrap();
        ui.click("Ask");
        ui.respond_to_next_alert(AlertResponse::Key(Key::Escape))
            .unwrap();
        ui.click("Ask");
        // Closed without a button counts as the cancel action.
        assert_eq!(chosen.get(), vec![Some(1), Some(0), Some(1)], "{name}");
    }
}

#[test]
fn return_never_chooses_a_destructive_action() {
    for (name, platform) in PLATFORMS {
        let (mut ui, chosen) = shown(platform, || {
            Alert::new("Delete this contact?")
                .action(AlertAction::destructive("Delete"))
                .action(AlertAction::cancel())
        });
        ui.click("Ask");
        let (_, alert) = ui.only_alert();
        // With no default action, Cancel answers Return: a platform that
        // makes the first button the default when none is named (Win32's
        // TaskDialog) cannot make it Delete.
        for b in &alert.buttons {
            let want = match b.title.as_str() {
                "Cancel" => ButtonRole::Default,
                _ => ButtonRole::Destructive,
            };
            assert_eq!(b.role, want, "{name}: {b:?}");
        }
        let id = ui.only_alert().0;
        ui.complete_alert(id, None);
        ui.respond_to_next_alert(AlertResponse::Key(Key::Enter))
            .unwrap();
        ui.click("Ask");
        ui.respond_to_next_alert(AlertResponse::Key(Key::Escape))
            .unwrap();
        ui.click("Ask");
        assert_eq!(
            chosen.get(),
            vec![Some(1), Some(1), Some(1)],
            "{name}: closing, Return and Escape all cancel"
        );
    }
}

#[test]
fn a_second_default_or_cancel_action_becomes_an_alternate() {
    let (options, order) = Alert::new("t")
        .action(AlertAction::default("A"))
        .action(AlertAction::default("B"))
        .action(AlertAction::cancel())
        .action(AlertAction::new("Stop", ActionRole::Cancel))
        .options(&Idiom::macos());
    let defaults = options
        .buttons
        .iter()
        .filter(|b| b.role == ButtonRole::Default)
        .count();
    let cancels = options
        .buttons
        .iter()
        .filter(|b| b.role == ButtonRole::Cancel)
        .count();
    assert_eq!((defaults, cancels), (1, 1));
    assert_eq!(order.len(), 4);
}

#[test]
fn an_alert_is_a_sheet_on_macos_only() {
    use crate::protocol::DialogPresentation;
    for (_, platform) in PLATFORMS {
        let (options, _) = save_alert().options(&Idiom::for_platform(platform));
        let want = if platform == Platform::MacOS {
            DialogPresentation::Sheet
        } else {
            DialogPresentation::Modal
        };
        assert_eq!(options.presentation, want, "{platform:?}");
    }
}

#[test]
fn a_dialog_orders_its_actions_and_answers_return_and_escape() {
    for (platform, caps) in PLATFORMS
        .into_iter()
        .flat_map(|(_, p)| [(p, Caps::Full), (p, Caps::NoModalSurfaces)])
    {
        let name = format!("{platform:?} {caps:?}");
        let chosen = signal(Vec::<Option<usize>>::new());
        let app = App::new().window(Window::new("t", move || {
            Column::new()
                .child(Button::new("Open").on_click(move || {
                    Dialog::new("Rename", TextInput::new)
                        .action(AlertAction::default("Rename"))
                        .action(AlertAction::cancel())
                        .on_action(move |i| chosen.update(|v| v.push(i)))
                        .show();
                }))
                .into()
        }));
        let mut ui = mount(app, platform, caps);
        let _ = theme(platform);
        ui.click("Open");
        let buttons = super::tagged_texts(&ui, crate::components::shell::tags::DIALOG_BUTTON);
        let want: &[&str] = match platform {
            Platform::Windows => &["Rename", "Cancel"],
            _ => &["Cancel", "Rename"],
        };
        assert_eq!(buttons, want, "{name}");
        // Return chooses the default action.
        ui.press_key(W, Key::Enter, Modifiers::NONE);
        assert_eq!(chosen.get(), vec![Some(0)], "{name}");
        assert!(super::tagged_texts(&ui, crate::components::shell::tags::DIALOG_BUTTON).is_empty());
        // Escape the cancel action.
        ui.click("Open");
        ui.press_key(W, Key::Escape, Modifiers::NONE);
        assert_eq!(chosen.get(), vec![Some(0), Some(1)], "{name}");
    }
}

#[test]
fn an_alert_with_suppression_is_a_dialog_that_records_the_checkbox() {
    for (platform, caps) in PLATFORMS
        .into_iter()
        .flat_map(|(_, p)| [(p, Caps::Full), (p, Caps::NoModalSurfaces)])
    {
        let name = format!("{platform:?} {caps:?}");
        let suppressed = signal(false);
        let chosen = signal(Vec::<Option<usize>>::new());
        let app = App::new().window(Window::new("t", move || {
            Column::new()
                .child(Button::new("Delete").on_click(move || {
                    Alert::new("Delete the note?")
                        .message("You can't undo this.")
                        .action(AlertAction::destructive("Delete"))
                        .action(AlertAction::cancel())
                        .suppression("Don't ask again", suppressed)
                        .on_choose(move |i| chosen.update(|v| v.push(i)))
                        .show();
                }))
                .into()
        }));
        let mut ui = mount(app, platform, caps);
        ui.click("Delete");
        assert_eq!(
            super::tagged(&ui, crate::components::shell::tags::DIALOG).len(),
            1,
            "{name}: a dialog"
        );
        assert!(ui.has_text("You can't undo this."), "{name}");
        let buttons = super::tagged_texts(&ui, crate::components::shell::tags::DIALOG_BUTTON);
        let want: &[&str] = match platform {
            Platform::Windows => &["Delete", "Cancel"],
            _ => &["Cancel", "Delete"],
        };
        assert_eq!(buttons, want, "{name}");
        // Return never chooses the destructive action: it cancels.
        ui.press_key(W, Key::Enter, Modifiers::NONE);
        assert_eq!(chosen.get(), vec![Some(1)], "{name}: Return cancels");
        assert!(!suppressed.get(), "{name}");
        ui.click("Delete");
        ui.toggle("Don't ask again");
        assert!(!suppressed.get(), "{name}: written when it closes");
        ui.press_key(W, Key::Escape, Modifiers::NONE);
        assert_eq!(chosen.get(), vec![Some(1), Some(1)], "{name}: cancelled");
        assert!(suppressed.get(), "{name}");
    }
}

/// The suppression checkbox's state lives as long as its dialog: closing
/// the alert disposes it, so showing an alert again and again holds no
/// more state than showing it once.
#[test]
fn the_suppression_checkbox_state_goes_with_its_dialog() {
    let suppressed = signal(false);
    let app = App::new().window(Window::new("t", move || {
        Column::new()
            .child(Button::new("Delete").on_click(move || {
                Alert::new("Delete the note?")
                    .action(AlertAction::destructive("Delete"))
                    .action(AlertAction::cancel())
                    .suppression("Don't ask again", suppressed)
                    .show();
            }))
            .into()
    }));
    let mut ui = mount(app, Platform::MacOS, Caps::Full);
    ui.click("Delete");
    let checkbox = crate::components::shell::dialog::LAST_SUPPRESSION
        .with(|l| l.get())
        .expect("the checkbox's signal");
    assert_eq!(checkbox.try_get(), Some(false), "alive while shown");
    ui.toggle("Don't ask again");
    ui.press_key(W, Key::Escape, Modifiers::NONE);
    assert!(suppressed.get(), "written when it closes");
    assert_eq!(checkbox.try_get(), None, "disposed with the dialog");
}

/// Press Return under an open dialog, with focus on the dialog or in a
/// field in it, on a backend with `caps`; what was chosen.
fn return_under_a_dialog(in_field: bool, caps: Caps) -> Vec<&'static str> {
    let log = signal(Vec::<&'static str>::new());
    let app = App::new().window(Window::new("t", move || {
        Column::new()
            .child(
                Button::new("Document default")
                    .role(ButtonRole::Default)
                    .on_click(move || log.update(|l| l.push("document"))),
            )
            .child(Button::new("Open").on_click(move || {
                Dialog::new("Rename", || TextInput::new().test_id("name"))
                    .action(AlertAction::default("Rename"))
                    .action(AlertAction::cancel())
                    .on_action(move |i| {
                        log.update(|l| l.push(if i == Some(0) { "rename" } else { "other" }))
                    })
                    .show();
            }))
            .into()
    }));
    let mut ui = mount(app, Platform::Windows, caps);
    ui.click("Open");
    if in_field {
        let field = ui.find_by_test_id("name").unwrap();
        ui.focus(field);
    }
    ui.press_key(W, Key::Enter, Modifiers::NONE);
    log.get()
}

#[test]
fn return_under_a_dialog_chooses_the_dialogs_default_not_the_documents() {
    for (in_field, caps) in [
        (false, Caps::Full),
        (true, Caps::Full),
        (false, Caps::NoModalSurfaces),
    ] {
        assert_eq!(
            return_under_a_dialog(in_field, caps),
            vec!["rename"],
            "{caps:?}, focus in a field: {in_field}"
        );
    }
}

/// On a backend with modal surfaces the dialog is one, and its buttons
/// keep their keyboard roles (the cancel action takes Return when no
/// action is the default), as they do without one.
#[test]
fn a_dialog_is_a_modal_surface_where_the_backend_has_them() {
    use crate::protocol::WidgetKind;
    for caps in [Caps::Full, Caps::NoModalSurfaces] {
        let app = App::new().window(Window::new("t", move || {
            Column::new()
                .child(Button::new("Open").on_click(move || {
                    Alert::new("Delete the note?")
                        .action(AlertAction::destructive("Delete"))
                        .action(AlertAction::cancel())
                        .suppression("Don't ask again", signal(false))
                        .show();
                }))
                .into()
        }));
        let mut ui = mount(app, Platform::MacOS, caps);
        ui.click("Open");
        let modal = caps == Caps::Full;
        let modals = ui.widgets.values().filter(|w| w.chrome.modal).count();
        assert_eq!(modals, usize::from(modal), "{caps:?}");
        let role = |title: &str| {
            ui.widgets
                .values()
                .find(|w| w.kind == WidgetKind::Button && w.text == title)
                .map(|w| w.button_role)
        };
        assert_eq!(role("Cancel"), Some(ButtonRole::Default), "{caps:?}");
        assert_eq!(role("Delete"), Some(ButtonRole::Destructive), "{caps:?}");
    }
}

/// Without a modal surface, only the focused widget sees Return before
/// the window's default button: from a field in the dialog, the
/// document's default button answers.
// TODO(WS-5D, WS-6D): Win32 and GTK declare `Capabilities::modal_surfaces`
// (AppKit does since #40); then no backend takes this path.
#[test]
#[ignore = "needs Capabilities::modal_surfaces on the Win32 and GTK backends (WS-5D/6D)"]
fn return_from_a_field_under_a_dialog_without_modal_surfaces() {
    assert_eq!(
        return_under_a_dialog(true, Caps::NoModalSurfaces),
        vec!["rename"]
    );
}

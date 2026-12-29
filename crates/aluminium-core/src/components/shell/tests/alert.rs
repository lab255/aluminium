//! Alerts and dialogs: order by idiom, Return and Escape by role, and a
//! destructive action never the default.

use super::{mount, mount_themed, theme, Caps, PLATFORMS};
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

/// Return never chooses a destructive action, whatever else the alert
/// has: no button is the default unless an action is declared so, so
/// Return leaves the alert up (a backend never makes the first button the
/// default in its place: WS-5D on Win32), and Escape chooses the cancel
/// action, which keeps its role (one role a button, so it cannot answer
/// Return too). Shapes: Delete + Cancel; Keep (alternate) + Delete, with
/// no cancel; Delete alone.
#[test]
fn return_never_chooses_a_destructive_action() {
    type Make = fn() -> Alert;
    let shapes: [(&str, Make, Option<usize>); 3] = [
        (
            "delete and cancel",
            || {
                Alert::new("Delete this contact?")
                    .action(AlertAction::destructive("Delete"))
                    .action(AlertAction::cancel())
            },
            Some(1),
        ),
        (
            "keep and delete",
            || {
                Alert::new("Delete this contact?")
                    .action(AlertAction::new("Keep", ActionRole::Alternate))
                    .action(AlertAction::destructive("Delete"))
            },
            None,
        ),
        (
            "delete alone",
            || Alert::new("Delete this contact?").action(AlertAction::destructive("Delete")),
            None,
        ),
    ];
    for (name, platform) in PLATFORMS {
        for (shape, make, cancel) in shapes {
            let what = format!("{name} {shape}");
            let (mut ui, chosen) = shown(platform, make);
            ui.click("Ask");
            let (id, alert) = ui.only_alert();
            assert!(
                alert.buttons.iter().all(|b| b.role != ButtonRole::Default),
                "{what}: no default button: {:?}",
                alert.buttons
            );
            for b in &alert.buttons {
                let want = match b.title.as_str() {
                    "Delete" => ButtonRole::Destructive,
                    "Cancel" => ButtonRole::Cancel,
                    _ => ButtonRole::Normal,
                };
                assert_eq!(b.role, want, "{what}: {b:?}");
            }
            // Return leaves it up; Escape chooses the cancel action, or
            // closes without one.
            ui.press_alert_key(id, Key::Enter);
            assert!(ui.alerts.contains_key(&id), "{what}: Return leaves it up");
            assert!(chosen.get().is_empty(), "{what}: Return chose nothing");
            ui.press_alert_key(id, Key::Escape);
            assert!(!ui.alerts.contains_key(&id), "{what}: Escape closes it");
            assert_eq!(chosen.get(), vec![cancel], "{what}: Escape");
        }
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
fn an_alert_blocks_its_window_on_every_platform_unless_told_otherwise() {
    use crate::protocol::AlertBehavior;
    for (_, platform) in PLATFORMS {
        let idiom = Idiom::for_platform(platform);
        let (options, _) = save_alert().options(&idiom);
        assert_eq!(options.behavior, AlertBehavior::Block, "{platform:?}");
        for behavior in [AlertBehavior::BlockApp, AlertBehavior::NonBlocking] {
            let (options, _) = save_alert().behavior(behavior).options(&idiom);
            assert_eq!(options.behavior, behavior, "{platform:?}");
        }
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

/// An alert with a "Don't ask again" checkbox is the same native alert, on
/// every platform and whatever it blocks, and records the checkbox however
/// it closes.
#[test]
fn an_alert_with_suppression_is_native_and_records_the_checkbox() {
    use crate::protocol::AlertBehavior;
    for (platform, behavior) in PLATFORMS.into_iter().flat_map(|(_, p)| {
        [
            AlertBehavior::Block,
            AlertBehavior::BlockApp,
            AlertBehavior::NonBlocking,
        ]
        .map(|b| (p, b))
    }) {
        let name = format!("{platform:?} {behavior:?}");
        let suppressed = signal(false);
        let chosen = signal(Vec::<Option<usize>>::new());
        let app = App::new().window(Window::new("t", move || {
            Button::new("Delete")
                .on_click(move || {
                    Alert::new("Delete the note?")
                        .message("You can't undo this.")
                        .action(AlertAction::destructive("Delete"))
                        .action(AlertAction::cancel())
                        .behavior(behavior)
                        .suppression("Don't ask again", suppressed)
                        .on_choose(move |i| chosen.update(|v| v.push(i)))
                        .show();
                })
                .into()
        }));
        let mut ui = mount(app, platform, Caps::Full);
        ui.click("Delete");
        assert!(
            super::tagged(&ui, crate::components::shell::tags::DIALOG).is_empty(),
            "{name}: no dialog drawn by the core"
        );
        let (id, alert) = ui.only_alert();
        let checkbox = alert.suppression.clone().expect("a checkbox");
        assert_eq!(checkbox.title, "Don't ask again", "{name}");
        assert!(!checkbox.checked, "{name}: as the signal");
        assert_eq!(alert.behavior, behavior, "{name}");
        let buttons: Vec<&str> = alert.buttons.iter().map(|b| b.title.as_str()).collect();
        let want: &[&str] = match platform {
            Platform::Windows => &["Delete", "Cancel"],
            _ => &["Cancel", "Delete"],
        };
        assert_eq!(buttons, want, "{name}");
        // With no default action Return chooses nothing, as on any alert.
        assert!(!ui.press_alert_key(id, Key::Enter), "{name}");
        assert_eq!(chosen.get(), vec![], "{name}: Return does nothing");
        ui.toggle_alert_suppression(id);
        assert!(!suppressed.get(), "{name}: written when it closes");
        ui.press_alert_key(id, Key::Escape);
        assert_eq!(chosen.get(), vec![Some(1)], "{name}: cancelled");
        assert!(suppressed.get(), "{name}");
        // It opens as the signal is, and can be unchecked again.
        ui.click("Delete");
        let (id, alert) = ui.only_alert();
        assert!(alert.suppression.as_ref().is_some_and(|s| s.checked));
        ui.toggle_alert_suppression(id);
        ui.press_alert_key(id, Key::Escape);
        assert!(!suppressed.get(), "{name}");
    }
}

/// Return on an alert with a suppression checkbox: its default action, and
/// with none nothing at all, not the document's default button beneath.
#[test]
fn return_on_an_alert_with_suppression_reaches_nothing_beneath() {
    for default in [false, true] {
        let log = signal(Vec::<Option<usize>>::new());
        let app = App::new().window(Window::new("t", move || {
            Column::new()
                .child(
                    Button::new("Document default")
                        .role(ButtonRole::Default)
                        .on_click(move || log.update(|l| l.push(None))),
                )
                .child(Button::new("Open").on_click(move || {
                    let action = match default {
                        true => AlertAction::default("Move"),
                        false => AlertAction::destructive("Delete"),
                    };
                    Alert::new("Sure?")
                        .action(action)
                        .action(AlertAction::cancel())
                        .suppression("Don't ask again", signal(false))
                        .on_choose(move |i| log.update(|l| l.push(i)))
                        .show();
                }))
                .into()
        }));
        let mut ui = mount(app, Platform::MacOS, Caps::Full);
        ui.click("Open");
        let (id, _) = ui.only_alert();
        assert!(ui.alert_blocks_window(W), "the window beneath gets no key");
        ui.press_alert_key(id, Key::Enter);
        let want = if default { vec![Some(0)] } else { vec![] };
        assert_eq!(log.get(), want, "a default action: {default}");
    }
}

#[test]
fn without_the_capability_an_alert_with_suppression_is_a_dialog_that_records_the_checkbox() {
    for (platform, caps) in PLATFORMS.into_iter().flat_map(|(_, p)| {
        [
            (p, Caps::NoSuppression),
            (p, Caps::NoSuppressionNorModalSurfaces),
        ]
    }) {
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
        // With no default action Return chooses nothing, as on any alert.
        ui.press_key(W, Key::Enter, Modifiers::NONE);
        assert_eq!(chosen.get(), vec![], "{name}: Return does nothing");
        assert_eq!(
            super::tagged(&ui, crate::components::shell::tags::DIALOG).len(),
            1,
            "{name}: it stays up"
        );
        ui.toggle("Don't ask again");
        assert!(!suppressed.get(), "{name}: written when it closes");
        ui.press_key(W, Key::Escape, Modifiers::NONE);
        assert_eq!(chosen.get(), vec![Some(1)], "{name}: cancelled");
        assert!(suppressed.get(), "{name}");
    }
}

/// Return on an alert drawn for its suppression checkbox: its default
/// action, and with none nothing at all, not the document's default button
/// beneath.
#[test]
fn return_on_a_drawn_alert_with_suppression_reaches_nothing_beneath() {
    for (caps, default) in [Caps::NoSuppression, Caps::NoSuppressionNorModalSurfaces]
        .into_iter()
        .flat_map(|c| [(c, false), (c, true)])
    {
        let log = signal(Vec::<Option<usize>>::new());
        let app = App::new().window(Window::new("t", move || {
            Column::new()
                .child(
                    Button::new("Document default")
                        .role(ButtonRole::Default)
                        .on_click(move || log.update(|l| l.push(None))),
                )
                .child(Button::new("Open").on_click(move || {
                    let action = match default {
                        true => AlertAction::default("Move"),
                        false => AlertAction::destructive("Delete"),
                    };
                    Alert::new("Sure?")
                        .action(action)
                        .action(AlertAction::cancel())
                        .suppression("Don't ask again", signal(false))
                        .on_choose(move |i| log.update(|l| l.push(i)))
                        .show();
                }))
                .into()
        }));
        let mut ui = mount(app, Platform::MacOS, caps);
        ui.click("Open");
        ui.press_key(W, Key::Enter, Modifiers::NONE);
        let want = if default { vec![Some(0)] } else { vec![] };
        assert_eq!(log.get(), want, "{caps:?}, a default action: {default}");
    }
}

/// An alert drawn for its suppression checkbox blocks just its window:
/// asking for another behaviour warns.
#[test]
fn suppression_with_another_behavior_warns() {
    use crate::components::shell::dialog::BEHAVIOR_WARNINGS;
    use crate::protocol::AlertBehavior;
    for (behavior, warnings) in [
        (AlertBehavior::Block, 0),
        (AlertBehavior::BlockApp, 1),
        (AlertBehavior::NonBlocking, 1),
    ] {
        let app = App::new().window(Window::new("t", move || {
            Button::new("Open")
                .on_click(move || {
                    Alert::new("Sure?")
                        .behavior(behavior)
                        .suppression("Don't ask again", signal(false))
                        .show();
                })
                .into()
        }));
        let mut ui = mount(app, Platform::MacOS, Caps::NoSuppression);
        let before = BEHAVIOR_WARNINGS.with(|w| w.get());
        ui.click("Open");
        let warned = BEHAVIOR_WARNINGS.with(|w| w.get()) - before;
        assert_eq!(warned, warnings, "{behavior:?}");
        assert!(ui.alerts.is_empty(), "{behavior:?}: drawn in the window");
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
    let mut ui = mount(app, Platform::MacOS, Caps::NoSuppression);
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

/// `Auto` is the native alert on macOS and GTK and the in-window one on
/// Windows; the app can ask for either; and what cannot be drawn in a
/// window is native.
#[test]
fn an_alert_is_drawn_as_the_platform_does_unless_the_app_says() {
    use crate::protocol::AlertPresentation::{self, Auto, InWindow, Native};
    let shown = |platform, asked: AlertPresentation, can: bool| {
        let app = App::new().window(Window::new("t", move || {
            Button::new("Open")
                .on_click(move || Alert::new("Sure?").presentation(asked).show())
                .into()
        }));
        let mut ui = mount(
            app,
            platform,
            if can {
                Caps::Full
            } else {
                Caps::NoInWindowAlerts
            },
        );
        ui.click("Open");
        let (_, alert) = ui.only_alert();
        alert.presentation
    };
    for (_, platform) in PLATFORMS {
        let auto = match platform {
            Platform::Windows => InWindow,
            _ => Native,
        };
        assert_eq!(shown(platform, Auto, true), auto, "{platform:?}");
        assert_eq!(shown(platform, Native, true), Native, "{platform:?}");
        assert_eq!(shown(platform, InWindow, true), InWindow, "{platform:?}");
        for asked in [Auto, Native, InWindow] {
            assert_eq!(
                shown(platform, asked, false),
                Native,
                "{platform:?} {asked:?}"
            );
        }
    }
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
/// keep their roles as declared (the cancel button keeps Escape), as they
/// do without one.
#[test]
fn a_dialog_is_a_modal_surface_where_the_backend_has_them() {
    use crate::protocol::WidgetKind;
    for caps in [Caps::Full, Caps::NoModalSurfaces] {
        let app = App::new().window(Window::new("t", move || {
            Column::new()
                .child(Button::new("Open").on_click(move || {
                    Dialog::new("Delete the note?", || {
                        crate::view::Text::new("Gone for good.")
                    })
                    .action(AlertAction::destructive("Delete"))
                    .action(AlertAction::cancel())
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
        assert_eq!(role("Cancel"), Some(ButtonRole::Cancel), "{caps:?}");
        assert_eq!(role("Delete"), Some(ButtonRole::Destructive), "{caps:?}");
    }
}

/// A press on its text is not one outside, which chooses Cancel.
#[test]
fn a_press_in_a_dialog_beside_its_controls_leaves_it_open() {
    use crate::protocol::{PointerButton, WindowId};
    for caps in [Caps::Full, Caps::NoModalSurfaces] {
        let app = App::new().window(
            Window::new("t", move || {
                Column::new()
                    .child(Button::new("Open").on_click(move || {
                        Dialog::new("Delete the note?", || {
                            crate::view::Text::new("Gone for good.")
                        })
                        .action(AlertAction::cancel())
                        .dismissal(crate::view::Dismissal::OutsideOrEscape)
                        .show();
                    }))
                    .into()
            })
            .size(600.0, 500.0),
        );
        let mut ui = mount(app, Platform::MacOS, caps);
        ui.click("Open");
        let text = |ui: &crate::headless::HeadlessUi| {
            let mut all = ui.widgets.iter();
            all.find(|(_, w)| w.text == "Gone for good.")
                .map(|(id, _)| *id)
        };
        let f = ui.absolute_frame(text(&ui).expect("shown"));
        for (x, y, open) in [(f.x + 3.0, f.y + 3.0, true), (5.0, 5.0, false)] {
            ui.pointer_down(WindowId(1), x, y, PointerButton::Primary);
            ui.pointer_up(WindowId(1), x, y, PointerButton::Primary);
            assert_eq!(text(&ui).is_some(), open, "{caps:?}, at {x},{y}");
        }
    }
}

/// A dialog whose only action is a cancel-role "Close" (GNOME's settings
/// dialog): Escape closes it from a field inside it, with or without a
/// modal surface, and Return chooses it too where the backend routes
/// Return to a role surface. Promoting Close to the default role lost its
/// Escape (Astra, round 2).
#[test]
fn a_cancel_action_keeps_escape_when_it_also_answers_return() {
    // Return from a field without a modal surface is the native gap
    // (`return_from_a_field_under_a_dialog_without_modal_surfaces`).
    for (caps, key) in [
        (Caps::Full, Key::Escape),
        (Caps::Full, Key::Enter),
        (Caps::NoModalSurfaces, Key::Escape),
    ] {
        {
            let chosen = signal(Vec::<Option<usize>>::new());
            let app = App::new().window(Window::new("t", move || {
                Column::new()
                    .child(Button::new("Open").on_click(move || {
                        Dialog::new("Preferences", || TextInput::new().test_id("field"))
                            .action(AlertAction::new("Close", ActionRole::Cancel))
                            .on_action(move |i| chosen.update(|v| v.push(i)))
                            .show();
                    }))
                    .into()
            }));
            let mut ui = mount(app, Platform::Linux, caps);
            ui.click("Open");
            let field = ui.find_by_test_id("field").unwrap();
            ui.focus(field);
            ui.press_key(W, key, Modifiers::NONE);
            assert_eq!(chosen.get(), vec![Some(0)], "{caps:?} {key:?}: closes");
        }
    }
}

/// Without a modal surface, only the focused widget sees Return before
/// the window's default button: from a field in the dialog, the
/// document's default button answers.
// TODO(WS-6D): GTK declares `Capabilities::modal_surfaces` (AppKit does
// since #40, Win32 since #36); then no backend takes this path.
#[test]
#[ignore = "needs Capabilities::modal_surfaces on the GTK backend (WS-6D)"]
fn return_from_a_field_under_a_dialog_without_modal_surfaces() {
    assert_eq!(
        return_under_a_dialog(true, Caps::NoModalSurfaces),
        vec!["rename"]
    );
}

/// Mount `app` on Windows with the Fluent theme (or `standard`'s).
fn mount_windows(app: App, fluent: bool) -> crate::headless::HeadlessUi {
    let base = if fluent {
        crate::theme::Theme::fluent()
    } else {
        crate::theme::Theme::macos()
    };
    let theme = base
        .with_color(
            crate::theme::ColorToken::WindowBackground,
            crate::protocol::Rgba::rgb(1, 2, 3),
        )
        .with_layout(crate::theme::LayoutMetrics::for_platform(Platform::Windows))
        .with_idiom(Idiom::for_platform(Platform::Windows));
    let core = crate::runtime::UiCore::new(app.theme(theme));
    core.set_metrics(super::On(Platform::Windows));
    let mut ui = crate::headless::HeadlessUi::from_core(core, Caps::Full.capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

fn rename_dialog_app() -> App {
    App::new().window(Window::new("t", move || {
        Column::new()
            .child(Button::new("Open").on_click(move || {
                Dialog::new("Rename", TextInput::new)
                    .action(AlertAction::default("Rename"))
                    .action(AlertAction::cancel())
                    .show();
            }))
            .into()
    }))
}

/// R5-W17: a Fluent dialog is drawn as its alert is: the overlay radius
/// (8), and the buttons in a band of the window's colour across the
/// panel's foot, under a separator, its lower corners the panel's.
#[test]
fn a_fluent_dialog_has_the_alerts_radius_and_footer_band() {
    use crate::components::shell::tags;
    let mut ui = mount_windows(rename_dialog_app(), true);
    ui.click("Open");
    let panel = super::tagged(&ui, tags::DIALOG)[0];
    assert_eq!(ui.widgets[&panel].corner_radius, 8.0);
    let bands = super::tagged(&ui, tags::DIALOG_FOOTER);
    assert_eq!(bands.len(), 1, "a footer band");
    let band = &ui.widgets[&bands[0]];
    assert_eq!(band.background, Some(crate::protocol::Rgba::rgb(1, 2, 3)));
    assert!(band.border_width > 0.0, "a separator");
    assert_eq!(band.corner_radii.bottom_left, 8.0);
    assert_eq!(band.corner_radii.top_left, 0.0);
    let (p, b) = (ui.absolute_frame(panel), ui.absolute_frame(bands[0]));
    assert_eq!((b.x, b.width), (p.x, p.width), "across the panel");
    assert_eq!(b.y + b.height, p.y + p.height, "at its foot");
    for button in super::tagged(&ui, tags::DIALOG_BUTTON) {
        let f = ui.absolute_frame(button);
        assert!(
            f.y >= b.y && f.y + f.height <= b.y + b.height,
            "in the band"
        );
    }
}

/// Without a footer style the buttons sit on the panel, as before.
#[test]
fn a_standard_dialog_has_no_footer_band() {
    use crate::components::shell::tags;
    let mut ui = mount_windows(rename_dialog_app(), false);
    ui.click("Open");
    assert!(super::tagged(&ui, tags::DIALOG_FOOTER).is_empty());
    assert_eq!(super::tagged(&ui, tags::DIALOG_BUTTON).len(), 2);
}

/// Every platform's theme, with the platform's own controls and in each
/// built-in kit, whose controls and dialogs the core draws.
fn dialog_themes() -> Vec<(String, Platform, crate::Theme)> {
    let mut themes = Vec::new();
    for (name, platform) in PLATFORMS {
        themes.push((name.to_string(), platform, theme(platform)));
        for kit in crate::theme::kit::built_in_kits() {
            themes.push((
                format!("{} on {name}", kit.name),
                platform,
                kit.build_for(platform),
            ));
        }
    }
    themes
}

/// The frame of the button titled `title`: the widget with the text, or
/// the drawn button around it.
fn button_frame(ui: &crate::headless::HeadlessUi, title: &str) -> crate::protocol::Rect {
    let mut id = *ui
        .widgets
        .iter()
        .find(|(id, w)| w.text == title && !ui.is_hidden(**id))
        .unwrap_or_else(|| panic!("no button {title}"))
        .0;
    while ui.widget(id).role() != crate::protocol::AccessibilityRole::Button {
        id = match ui.widget(id).parent {
            crate::protocol::NativeParent::SurfaceContent(parent) => parent,
            _ => panic!("{title} is in no button"),
        };
    }
    ui.absolute_frame(id)
}

/// A dialog is never narrower than its buttons and its insets, whatever
/// little else it has: every title is whole, the buttons keep the insets
/// on both sides and lie in the footer. Windows' buttons are of one width
/// where the window has room for it, and keep to the window where it has
/// not.
#[test]
fn a_dialog_is_as_wide_as_its_buttons_and_its_insets() {
    use crate::components::shell::tags;
    const LONG: &str = "Replace every one of them";
    for (name, platform, theme) in dialog_themes() {
        for (titles, window) in [
            (["Create", "Cancel"], 900.0),
            ([LONG, "No"], 900.0),
            ([LONG, "No"], 400.0),
        ] {
            let what = format!("{name}, {titles:?} in {window}");
            let app = App::new().window(
                Window::new("t", move || {
                    Dialog::new("Hi", || crate::view::Text::new("x"))
                        .action(AlertAction::default(titles[0]))
                        .action(AlertAction::new(titles[1], ActionRole::Cancel))
                        .show();
                    crate::view::Text::new("beneath").into()
                })
                .size(window, 600.0),
            );
            let inset = theme.space(crate::theme::Space::Group);
            let ui = mount_themed(app.theme(theme.clone()), platform, Caps::Full);
            let panel = ui.absolute_frame(super::tagged(&ui, tags::DIALOG)[0]);
            assert!(
                panel.x >= 0.0 && panel.x + panel.width <= window,
                "{what}: {panel:?} in the window"
            );
            let buttons = titles.map(|t| button_frame(&ui, t));
            for (title, b) in titles.iter().zip(&buttons) {
                assert!(
                    b.x >= panel.x + inset - 1.0
                        && b.x + b.width <= panel.x + panel.width - inset + 1.0,
                    "{what}: {title} {b:?} inside {panel:?}"
                );
                for footer in super::tagged(&ui, tags::DIALOG_FOOTER) {
                    let f = ui.absolute_frame(footer);
                    assert!(
                        b.y >= f.y && b.y + b.height <= f.y + f.height,
                        "{what}: {title} {b:?} in the footer {f:?}"
                    );
                }
            }
            let mut sides = buttons;
            sides.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert!(
                sides[0].x + sides[0].width < sides[1].x,
                "{what}: {sides:?} apart"
            );
            assert!(
                buttons[0].width >= titles[0].len() as f32 * 6.0,
                "{what}: a whole title, {buttons:?}"
            );
            if platform == Platform::Windows && window == 900.0 {
                assert!(
                    (buttons[0].width - buttons[1].width).abs() <= 1.0,
                    "{what}: one width, {buttons:?}"
                );
            }
        }
    }
}

/// A window with no room for Windows' buttons in one row stacks them, none
/// cut.
#[test]
fn windows_dialog_buttons_stack_in_a_window_narrower_than_their_row() {
    use crate::components::shell::tags;
    const LONG: &str = "Replace every one of them";
    for (name, platform, theme) in dialog_themes() {
        if platform != Platform::Windows {
            continue;
        }
        let app = App::new().window(
            Window::new("t", move || {
                Dialog::new("Hi", || crate::view::Text::new("x"))
                    .action(AlertAction::default(LONG))
                    .action(AlertAction::cancel())
                    .show();
                crate::view::Text::new("beneath").into()
            })
            .size(280.0, 600.0),
        );
        let ui = mount_themed(app.theme(theme), platform, Caps::Full);
        let panel = ui.absolute_frame(super::tagged(&ui, tags::DIALOG)[0]);
        let (long, cancel) = (button_frame(&ui, LONG), button_frame(&ui, "Cancel"));
        assert!(cancel.y >= long.y + long.height, "{name}: stacked");
        for b in [long, cancel] {
            assert!(
                b.x >= panel.x && b.x + b.width <= panel.x + panel.width,
                "{name}: {b:?} inside {panel:?}"
            );
        }
    }
}

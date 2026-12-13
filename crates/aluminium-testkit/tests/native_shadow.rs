//! A native target's shadow composes what the backend's core composes,
//! under production metrics too (`launch_production`, which the visual
//! captures use): GTK's core then runs as GNOME, whose idiom presents the
//! settings as a dialog and an alert with a suppression checkbox as an
//! in-window dialog, so the shadow must run as GNOME as well
//! (`TestDriverExt::shadow_platform`). On a shadow left on the core's
//! defaults (macOS) the settings scene saw "window 2 closed natively" and
//! a click on the alert's destructive button went to an id GTK never had
//! (#51's settings and delete-toast scenes).
//!
//! GTK needs the main thread, so this file has its own harness. It runs on
//! Linux with a display (`xvfb-run`), and is skipped elsewhere.

fn main() {
    #[cfg(target_os = "linux")]
    {
        let display = ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
        if !display {
            println!("native shadow: skipped (no display)");
            return;
        }
        let mut failed = 0;
        for (name, case) in linux::CASES {
            match case() {
                Ok(()) => println!("test {name} ... ok"),
                Err(e) => {
                    failed += 1;
                    println!("test {name} ... FAILED\n{e}");
                }
            }
        }
        println!(
            "native shadow: {} passed, {failed} failed",
            linux::CASES.len() - failed
        );
        if failed > 0 {
            std::process::exit(1);
        }
    }
    #[cfg(not(target_os = "linux"))]
    println!("native shadow: GTK only (Linux)");
}

#[cfg(target_os = "linux")]
mod linux {
    use aluminium_core::components::content::{Form, Section};
    use aluminium_core::components::shell::{Alert, AlertAction, Settings, SettingsPane};
    use aluminium_core::prelude::*;
    use aluminium_core::{AlertStyle, Column};
    use aluminium_testkit::{run, DriverTarget, Locator, Scenario};
    use std::time::Duration;

    type CaseFn = fn() -> Result<(), String>;
    pub const CASES: &[(&str, CaseFn)] = &[
        (
            "the_settings_shortcut_opens_gnomes_dialog_on_both_sides",
            the_settings_shortcut_opens_gnomes_dialog_on_both_sides,
        ),
        (
            "a_click_on_a_suppression_alerts_destructive_button_reaches_gtk",
            a_click_on_a_suppression_alerts_destructive_button_reaches_gtk,
        ),
    ];

    /// The scenario on GTK with production metrics, as a visual capture
    /// runs it: every step's tree read compares nothing but structure
    /// and window state with the shadow.
    fn run_production(scenario: &Scenario) -> Result<(), String> {
        let driver = aluminium_testkit::native::launch_production(scenario.app())?;
        let mut target = DriverTarget::new(driver, scenario.app());
        target.settle = Duration::from_millis(250);
        target.compare = false;
        run(scenario, &mut target)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn the_settings_shortcut_opens_gnomes_dialog_on_both_sides() -> Result<(), String> {
        let scenario = Scenario::new("settings", || {
            App::new()
                .settings(|| {
                    Settings::new().pane(SettingsPane::new("General", Icon::Settings, || {
                        Form::new().section(
                            Section::untitled().field(Field::toggle("Confirm", signal(true))),
                        )
                    }))
                })
                .window(Window::new("Main", || Text::new("Main").into()).size(640.0, 480.0))
        })
        .key_with(Key::Character(','), Modifiers::CONTROL)
        .expect_shown("Close");
        run_production(&scenario)
    }

    /// #51's delete-toast path: the composed alert's destructive button,
    /// located by role in the shadow, is a widget GTK has. (In this small
    /// app the ids agree on either idiom; the settings case above is the
    /// one a default-platform shadow fails.)
    fn a_click_on_a_suppression_alerts_destructive_button_reaches_gtk() -> Result<(), String> {
        let scenario = Scenario::new("delete", || {
            App::new().window(
                Window::new("Main", || {
                    let deleted = signal(false);
                    Column::new()
                        .padding(16.0)
                        .child(Text::dynamic(move || {
                            if deleted.get() { "deleted" } else { "kept" }.to_string()
                        }))
                        .child(Button::new("Delete").on_click(move || {
                            Alert::new("Delete the note?")
                                .message("You can restore it from Trash.")
                                .style(AlertStyle::Warning)
                                .action(AlertAction::destructive("Delete"))
                                .action(AlertAction::cancel())
                                .suppression("Don't ask again", signal(false))
                                .on_choose(move |i| {
                                    if i == Some(0) {
                                        deleted.set(true);
                                    }
                                })
                                .show();
                        }))
                        .into()
                })
                .size(640.0, 480.0),
            )
        })
        .click("Delete")
        .expect_shown("Don't ask again")
        .click(Locator::Role(ButtonRole::Destructive))
        .expect_shown("deleted");
        run_production(&scenario)
    }
}

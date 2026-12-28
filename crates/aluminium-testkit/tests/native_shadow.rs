//! A native target's shadow composes what the backend's core composes,
//! under production metrics too (`launch_production`, which the visual
//! captures use): the backend's core then runs on its own platform, whose
//! idiom decides which widgets there are (a Windows sidebar ends in a
//! Settings button, GNOME presents the settings as a dialog), so the shadow
//! must run on it as well (`TestDriverExt::installed_metrics`). On a
//! shadow left on the core's defaults (macOS) the settings scene saw
//! "window 2 closed natively" and a click on the alert's destructive button
//! went to an id GTK never had (#51's settings and delete-toast scenes), and
//! on Windows every id after the Settings button was off by two (#75).
//!
//! AppKit and GTK need the main thread, so this file has its own harness. It
//! runs where the conformance scenarios do: with
//! `ALUMINIUM_CONFORMANCE=native` (CI's native jobs), or with the variable
//! unset and a display (on macOS that needs an unsandboxed shell).

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn main() {
    let display = !cfg!(target_os = "linux")
        || ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
    match std::env::var("ALUMINIUM_CONFORMANCE").as_deref() {
        // Asked for natively: a missing display must fail, not skip.
        Ok("native") => {}
        Err(_) if display => {}
        _ => {
            println!("native shadow: skipped (headless run or no display)");
            return;
        }
    }
    let mut failed = 0;
    for (name, case) in native::CASES {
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
        native::CASES.len() - failed
    );
    if failed > 0 {
        std::process::exit(1);
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn main() {
    println!("native shadow: no native backend here");
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod native {
    use aluminium_core::components::shell::{
        NavigationSplit, Settings, SettingsPane, Sidebar, SidebarItem, SidebarSection,
    };
    use aluminium_core::prelude::*;
    use aluminium_testkit::{DriverTarget, HeadlessTarget, TestDriverExt};

    type CaseFn = fn() -> Result<(), String>;
    pub const CASES: &[(&str, CaseFn)] = &[
        #[cfg(target_os = "macos")]
        (
            "a_small_switch_keeps_its_slot_through_a_scroller_change",
            a_small_switch_keeps_its_slot_through_a_scroller_change,
        ),
        #[cfg(target_os = "macos")]
        (
            "the_reference_follows_scroller_changes_but_checks_native_widths",
            the_reference_follows_scroller_changes_but_checks_native_widths,
        ),
        (
            "the_row_step_runs_after_layout_and_before_every_native_paint",
            row_step::runs_before_every_native_paint,
        ),
        (
            "the_ids_agree_where_the_platform_adds_a_widget",
            the_ids_agree_where_the_platform_adds_a_widget,
        ),
        (
            "a_capture_starts_before_any_timer_ticks",
            a_capture_starts_before_any_timer_ticks,
        ),
        (
            "a_capture_shows_the_alert_that_is_up",
            a_capture_shows_the_alert_that_is_up,
        ),
        // `Win32TestDriver` cannot hold a context menu yet (the expected
        // failure `context-menu-held`).
        #[cfg(not(target_os = "windows"))]
        (
            "a_capture_shows_the_context_menu_that_is_held",
            a_capture_shows_the_context_menu_that_is_held,
        ),
        #[cfg(target_os = "linux")]
        (
            "the_settings_shortcut_opens_gnomes_dialog_on_both_sides",
            linux::the_settings_shortcut_opens_gnomes_dialog_on_both_sides,
        ),
        #[cfg(target_os = "linux")]
        (
            "a_click_on_a_suppression_alerts_destructive_button_reaches_gtk",
            linux::a_click_on_a_suppression_alerts_destructive_button_reaches_gtk,
        ),
        #[cfg(target_os = "linux")]
        (
            "a_capture_waits_for_a_pending_layout",
            linux::a_capture_waits_for_a_pending_layout,
        ),
        #[cfg(target_os = "linux")]
        (
            "a_capture_of_a_squeezed_window_is_what_it_shows",
            linux::a_capture_of_a_squeezed_window_is_what_it_shows,
        ),
    ];

    #[cfg(target_os = "macos")]
    fn a_small_switch_keeps_its_slot_through_a_scroller_change() -> Result<(), String> {
        use aluminium_testkit::{
            examples::{scenario, Example},
            Locator, ScenarioTarget,
        };
        use objc2_app_kit::NSScrollerStyle;

        let gallery = scenario(Example::named("gallery-rs"));
        let mut driver = aluminium_testkit::native::launch(gallery.app())?;
        driver.driver.set_scroller_style(NSScrollerStyle::Overlay);
        let mut target = DriverTarget::new(driver, gallery.app());
        let id = Locator::test_id("controls.switch-off.small").resolve(&target.tree())?;
        let switch = target.driver.driver.view(id).unwrap();
        let before = switch.frame();
        assert_eq!(before.size, switch.fittingSize());
        assert!(target.tree().problems.is_empty());
        target
            .driver
            .driver
            .set_scroller_style(NSScrollerStyle::Legacy);
        target.wait(0);
        let after = switch.frame();
        assert_ne!(before.origin.x, after.origin.x);
        assert_eq!(before.size, after.size);
        let problems = target.tree().problems;
        if !problems.is_empty() {
            return Err(problems.join("\n"));
        }
        // The comparison must still detect both a misplaced and a resized switch.
        for resize in [false, true] {
            let mut wrong = after;
            if resize {
                wrong.size.width += 2.0;
            } else {
                wrong.origin.x += 2.0;
            }
            switch.setFrame(wrong);
            let problems = target.tree().problems;
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(
                problems[0].starts_with(&format!("{id} Switch: frame is ")),
                "{problems:?}"
            );
        }
        switch.setFrame(after);
        Ok(())
    }

    /// A style change after launch replaces the driver's metrics. The native
    /// and reference frames must still compare at their new widths.
    #[cfg(target_os = "macos")]
    fn the_reference_follows_scroller_changes_but_checks_native_widths() -> Result<(), String> {
        use aluminium_testkit::{Locator, ScenarioTarget};
        use objc2_app_kit::NSScrollerStyle;

        let scenario = aluminium_testkit::conformance::scenarios()
            .into_iter()
            .find(|s| s.name == "scroll-to-visible")
            .unwrap();
        let mut native = aluminium_testkit::native::launch(scenario.app())?;
        native.driver.set_scroller_style(NSScrollerStyle::Overlay);
        let mut target = DriverTarget::new(native, scenario.app());
        let jump = Locator::from("Jump").resolve(&target.tree())?;
        let button = target.driver.driver.view(jump).unwrap();
        let full = button.frame().size;
        for style in [NSScrollerStyle::Legacy, NSScrollerStyle::Overlay] {
            target.driver.driver.set_scroller_style(style);
            target.wait(0);
            let problems = target.tree().problems;
            if !problems.is_empty() {
                return Err(problems.join("\n"));
            }
            let width = button.frame().size.width;
            assert_eq!(width < full.width, style == NSScrollerStyle::Legacy);
        }

        // A stale native gutter with overlay metrics is still a fault.
        let mut wrong = full;
        wrong.width -= 17.0;
        button.setFrameSize(wrong);
        target.wait(0);
        let problems = target.tree().problems;
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with(&format!("{jump} Button: frame is ")),
            "{problems:?}"
        );
        Ok(())
    }

    /// A sidebar with settings: on Windows it ends in a Settings button,
    /// built before the content, so a reference on another platform numbers
    /// the content's widgets lower.
    fn the_ids_agree_where_the_platform_adds_a_widget() -> Result<(), String> {
        let app = || {
            App::new()
                .settings(|| {
                    Settings::new().pane(SettingsPane::new("General", Icon::Settings, || {
                        Text::new("General")
                    }))
                })
                .window(
                    Window::new("Main", || {
                        let place = signal(Some(0usize));
                        NavigationSplit::new(
                            move || {
                                Sidebar::new(place).section(
                                    SidebarSection::untitled()
                                        .item(SidebarItem::new(0, "Home"))
                                        .item(SidebarItem::new(1, "Work")),
                                )
                            },
                            || Text::new("the content"),
                        )
                        .into()
                    })
                    .size(900.0, 600.0),
                )
        };
        let driver = aluminium_testkit::native::launch_production(app())?;
        let target = DriverTarget::new(driver, app());
        let native = target.driver.core_order().ok_or("no core order")?;
        let reference = target.shadow.ui.core().document_order();
        if native != reference {
            return Err(format!(
                "the cores number their widgets differently:\nnative {native:?}\n\
                 reference {reference:?}"
            ));
        }
        // The case is only a test of that where the platform does add a
        // widget: there, a reference left on the core's default platform
        // numbers them otherwise. (The button is a drawn one on Windows, so
        // it is told by its effect on the ids, not by a widget kind.)
        let default = HeadlessTarget::new(app());
        let same = native == default.ui.core().document_order();
        if same == cfg!(target_os = "windows") {
            return Err(format!(
                "Windows alone adds a Settings button to the sidebar, but here the default \
                 platform numbers the widgets {}",
                if same { "the same" } else { "differently" }
            ));
        }
        Ok(())
    }

    /// No timer of the app's has ticked when a captured scene starts, however
    /// long the platform took to start: they are held from the launch.
    fn a_capture_starts_before_any_timer_ticks() -> Result<(), String> {
        let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = ticks.clone();
        let app = App::new().window(Window::new("Main", move || {
            let counted = counted.clone();
            interval(1, move || counted.set(counted.get() + 1)).detach();
            Text::new("Main").into()
        }));
        let (mut driver, _) = aluminium_testkit::native::launch_for_capture(app)?;
        if ticks.get() > 0 {
            return Err(format!("the timer ticked {} times", ticks.get()));
        }
        // It is a timer that ticks once it may.
        TestDriverExt::advance(&mut driver, 500);
        if ticks.get() == 0 {
            return Err("the timer never ticks, so this proves nothing".into());
        }
        Ok(())
    }

    /// The platform may draw an alert in a window of its own or inside the
    /// app's, outside what the app drew (libadwaita's `AdwAlertDialog`):
    /// either way a capture of the window shows it, and what it says can be
    /// read. The GTK alert scenes were once captured without their alert,
    /// and passed; the dark ones of macOS 26 had its white text on white.
    ///
    /// So this compares captures of alerts that differ in one text only, in
    /// the order of its words, which leaves the panel and every other widget
    /// where they were: the pictures must differ clearly, in one line, and
    /// title, message and button in that order from the top.
    fn a_capture_shows_the_alert_that_is_up() -> Result<(), String> {
        const TITLE: &str = "Keep or drop?";
        const MESSAGE: &str = "It all goes now.";
        const ACTION: &str = "Drop All";
        for appearance in [Appearance::Light, Appearance::Dark] {
            let case = || -> Result<(), String> {
                let base = capture_an_alert(appearance, TITLE, MESSAGE, ACTION)?;
                if base.pixels.as_chunks::<4>().0.iter().any(|p| p[3] < 255) {
                    return Err("the capture leaves out the window's background".into());
                }
                let mut above = 0;
                for (what, title, message, action) in [
                    ("title", "drop or Keep?", MESSAGE, ACTION),
                    ("message", TITLE, "now goes all It.", ACTION),
                    ("button", TITLE, MESSAGE, "All Drop"),
                ] {
                    let other = capture_an_alert(appearance, title, message, action)?;
                    let line = changed_line(&base, &other).map_err(|e| format!("{what}: {e}"))?;
                    if line.start < above {
                        return Err(format!(
                            "the {what} is at {line:?}, above the text before it"
                        ));
                    }
                    above = line.end;
                }
                Ok(())
            };
            case().map_err(|e| format!("{appearance:?}: {e}"))?;
        }
        Ok(())
    }

    /// The rows in which two captures differ by a legible amount. An error:
    /// they do not, or in more than a line of text.
    fn changed_line(
        one: &aluminium_testkit::visual::Image,
        other: &aluminium_testkit::visual::Image,
    ) -> Result<std::ops::Range<u32>, String> {
        if (one.width, one.height) != (other.width, other.height) {
            return Err("the captures differ in size".into());
        }
        let mut rows = Vec::new();
        for y in 0..one.height {
            for x in 0..one.width {
                let (a, b) = (one.pixel(x, y), other.pixel(x, y));
                if (0..3).any(|c| a[c].abs_diff(b[c]) >= 64) {
                    rows.push(y);
                }
            }
        }
        if rows.len() < 40 {
            return Err(format!(
                "its text is changed, but only {} pixels of the capture are: it cannot be read",
                rows.len()
            ));
        }
        let lines = rows[0]..rows[rows.len() - 1] + 1;
        if (lines.end - lines.start) as f32 > 30.0 * one.scale {
            return Err(format!(
                "more than one line of text changed: rows {lines:?}"
            ));
        }
        Ok(lines)
    }

    fn capture_an_alert(
        appearance: Appearance,
        title: &'static str,
        message: &'static str,
        action: &'static str,
    ) -> Result<aluminium_testkit::visual::Image, String> {
        use aluminium_core::components::shell::{Alert, AlertAction};
        use aluminium_testkit::{AlertResponse, Locator, Scenario};
        let scenario = Scenario::new("alert", move || {
            App::new().window(
                Window::new("Main", move || {
                    // Enough down the left that the capture does not count
                    // as blank without its alert.
                    Column::new()
                        .padding(16.0)
                        .gap(4.0)
                        .children((0..12).map(|_| View::from(Text::new("Left of the middle"))))
                        .child(Row::new().child(Button::new("Ask").test_id("ask").on_click(
                            move || {
                                Alert::new(title)
                                    .message(message)
                                    .action(AlertAction::destructive(action))
                                    .action(AlertAction::cancel())
                                    .show();
                            },
                        )))
                        .into()
                })
                .size(640.0, 480.0),
            )
        })
        .system_appearance(appearance)
        .respond_to_next_alert(AlertResponse::Hold)
        .click(Locator::test_id("ask"))
        .expect_alert(title);
        captured(&scenario)
    }

    /// The main window after `scenario`, as a visual scene captures it.
    fn captured(
        scenario: &aluminium_testkit::Scenario,
    ) -> Result<aluminium_testkit::visual::Image, String> {
        use aluminium_testkit::{run, Motion, ScenarioTarget};
        let (driver, _) = aluminium_testkit::native::launch_for_capture(scenario.app())?;
        let mut target = DriverTarget::new(driver, scenario.app());
        target.settle = std::time::Duration::from_millis(250);
        target.compare = false;
        run(scenario, &mut target).map_err(|e| e.to_string())?;
        target.capture(aluminium_core::WindowId(1), Motion::ComesToRest)
    }

    /// As for an alert: the items of a held context menu can be read in a
    /// capture, in both appearances. The dark menu of macOS 26 was once
    /// white on white.
    #[cfg(not(target_os = "windows"))]
    fn a_capture_shows_the_context_menu_that_is_held() -> Result<(), String> {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let case = || -> Result<(), String> {
                let base = capture_a_menu(appearance, "Keep or drop", "Move it all")?;
                let first = capture_a_menu(appearance, "drop or Keep", "Move it all")?;
                let first = changed_line(&base, &first).map_err(|e| format!("first item: {e}"))?;
                let last = capture_a_menu(appearance, "Keep or drop", "all it Move")?;
                let last = changed_line(&base, &last).map_err(|e| format!("last item: {e}"))?;
                if last.start < first.end {
                    return Err(format!("the items are at {first:?} and {last:?}"));
                }
                Ok(())
            };
            case().map_err(|e| format!("{appearance:?}: {e}"))?;
        }
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    fn capture_a_menu(
        appearance: Appearance,
        first: &'static str,
        last: &'static str,
    ) -> Result<aluminium_testkit::visual::Image, String> {
        use aluminium_testkit::{Locator, Scenario};
        let scenario = Scenario::new("context menu", move || {
            App::new().window(
                Window::new("Main", move || {
                    Column::new()
                        .padding(16.0)
                        .gap(4.0)
                        .child(Surface::new().height(40.0).test_id("card").context_menu(
                            move || {
                                Menu::new("")
                                    .item(MenuItem::new(first, || {}))
                                    .separator()
                                    .item(MenuItem::new(last, || {}))
                            },
                        ))
                        .children((0..12).map(|_| View::from(Text::new("Left of the middle"))))
                        .into()
                })
                .size(640.0, 480.0),
            )
        })
        .system_appearance(appearance)
        .hold_next_context_menu()
        .secondary_click(Locator::test_id("card"), 200.0, 12.0)
        .expect_context_menu(&[first, last]);
        captured(&scenario)
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::*;
        use aluminium_core::components::content::{Form, Section};
        use aluminium_core::components::shell::{Alert, AlertAction};
        use aluminium_core::AlertStyle;
        use aluminium_testkit::{run, AlertResponse, Scenario};
        use std::time::Duration;

        /// The scenario with production metrics, as a visual capture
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

        /// A resize queued while no frame can run, as on a stalled machine:
        /// GTK draws nothing of the window until it is laid out, so a
        /// capture must wait for that rather than for a fixed time (#80's
        /// first run: "the window painted nothing").
        pub fn a_capture_waits_for_a_pending_layout() -> Result<(), String> {
            use gtk4::glib;
            use gtk4::prelude::{Cast as _, WidgetExt as _};
            use std::time::Instant;
            let app = App::new().window(
                Window::new("Main", || {
                    let buttons =
                        ["One", "Two", "Three"].map(|title| View::from(Button::new(title)));
                    Column::new().padding(16.0).children(buttons).into()
                })
                .size(320.0, 200.0),
            );
            let mut driver = aluminium_testkit::native::launch_production(app)?;
            let window = driver
                .driver
                .window(aluminium_core::WindowId(1))
                .ok_or("no window")?;
            // The innermost widget: its resize marks everything above it, as
            // a toast appearing does.
            let mut inner: gtk4::Widget = window.upcast();
            while let Some(child) = inner.first_child() {
                inner = child;
            }
            let until = Instant::now() + Duration::from_millis(300);
            // Above the frame clock's priority: it starves every frame.
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                inner.queue_resize();
                if Instant::now() < until {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
            let image = TestDriverExt::capture(&mut driver, aluminium_core::WindowId(1))?;
            if image.is_blank() {
                return Err("the capture is blank".into());
            }
            if Instant::now() < until {
                return Err("the capture did not wait for the layout".into());
            }
            Ok(())
        }

        /// A window made smaller than its content needs, as a tiling window
        /// manager may: GTK keeps the content's size and lets it run over
        /// the edges. The capture is the part on screen, and no transparent
        /// rows or columns of what is not.
        pub fn a_capture_of_a_squeezed_window_is_what_it_shows() -> Result<(), String> {
            let app = App::new().window(
                Window::new("Main", || {
                    let lines = (0..20).map(|i| View::from(Text::new(format!("Line {i}"))));
                    Column::new().padding(16.0).children(lines).into()
                })
                .size(500.0, 480.0)
                .min_size(400.0, 440.0),
            );
            let (mut driver, _) = aluminium_testkit::native::launch_for_capture(app)?;
            let window = aluminium_core::WindowId(1);
            let native = driver.driver.window(window).ok_or("no window")?;
            let width = || gtk4::prelude::WidgetExt::width(&native);
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            // GTK answers the first request with its own minimum and gives
            // in to the next, so each differs from the one before.
            let mut heights = [240, 239].into_iter().cycle();
            while width() > 300 {
                if std::time::Instant::now() > deadline {
                    return Err(format!("the window stayed {} wide", width()));
                }
                let height = heights.next().unwrap_or(240);
                driver.driver.squeeze_window(window, 300, height)?;
                aluminium_core::inspect::BackendTestDriver::pump(
                    &mut driver,
                    Duration::from_millis(100),
                );
            }
            let image = TestDriverExt::capture(&mut driver, window)?;
            if image.width > 300 || image.height > 240 {
                return Err(format!(
                    "the window is 300x240, the capture {}x{}",
                    image.width, image.height
                ));
            }
            let clear = image.pixels.as_chunks::<4>().0;
            let clear = clear.iter().filter(|p| p[3] < 255).count();
            if clear > 0 {
                return Err(format!("{clear} pixels of the capture are see-through"));
            }
            Ok(())
        }

        pub fn the_settings_shortcut_opens_gnomes_dialog_on_both_sides() -> Result<(), String> {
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

        /// #51's delete-toast path: an alert with a suppression checkbox,
        /// answered with its destructive button, deletes. (It was drawn in
        /// the window until phase 5b-5, and its button found by role.)
        pub fn a_click_on_a_suppression_alerts_destructive_button_reaches_gtk() -> Result<(), String>
        {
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
            // The alert is GTK's own since phase 5b-5: its destructive
            // button is answered there, not found in the window. GNOME
            // sends Cancel first (`alert_order`), so Delete is button 1.
            .respond_to_next_alert(AlertResponse::Button(1))
            .click("Delete")
            .expect_shown("deleted");
            run_production(&scenario)
        }
    }

    /// The row step's dispatcher (`WAVE6.md` §2.1, `rows/step.rs`), empty
    /// until a backend's tables land, runs at the backend's points: on the
    /// first show, a native scroll (the wheel and the scroller) and a
    /// resize, each time after layout and before the paint that shows it. A
    /// request made while it runs is recorded and starts no second run.
    ///
    /// The test keeps one log of the runs (the core's probe) and the paints
    /// (the platform's own signal), each with what the platform's views said
    /// at that moment.
    mod row_step {
        use super::platform_driver::{resize, settle};
        use aluminium_core::prelude::*;
        use aluminium_core::protocol::WindowId;
        use aluminium_testkit::TestDriverExt;
        use std::cell::RefCell;

        const TITLE: &str = "Row step";
        /// The text that scrolls.
        const MARK: &str = "Marker";
        const MAIN: WindowId = WindowId(1);

        /// The platform's views, in its own units.
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        struct Now {
            /// The size of the window's content, zero before layout.
            size: (i32, i32),
            /// How far the content has scrolled.
            offset: i32,
        }

        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Entry {
            Run(Now),
            Paint(Now),
        }

        thread_local! {
            static LOG: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
        }

        fn log(entry: Entry) {
            LOG.with(|l| l.borrow_mut().push(entry));
        }

        fn entries(from: usize) -> Vec<Entry> {
            LOG.with(|l| l.borrow()[from..].to_vec())
        }

        fn runs(entries: &[Entry]) -> usize {
            let run = |e: &&Entry| matches!(e, Entry::Run(_));
            entries.iter().filter(run).count()
        }

        /// The first paint in `entries` that `shows` came after a run that
        /// saw the same.
        fn ran_before_the_paint(
            what: &str,
            entries: &[Entry],
            shows: impl Fn(&Now) -> bool,
        ) -> Result<(), String> {
            let brief: Vec<_> = entries.iter().take(40).collect();
            let paint = entries
                .iter()
                .position(|e| matches!(e, Entry::Paint(now) if shows(now)))
                .ok_or_else(|| format!("{what}: no paint shows it: {brief:?}"))?;
            let Entry::Paint(now) = entries[paint] else {
                unreachable!("found above");
            };
            if !entries[..paint].contains(&Entry::Run(now)) {
                return Err(format!(
                    "{what}: painted at {now:?} with no run before it: {brief:?}"
                ));
            }
            Ok(())
        }

        pub fn runs_before_every_native_paint() -> Result<(), String> {
            platform::watch_paints()?;
            let mut nested = None;
            let (sent, received) = std::sync::mpsc::channel();
            aluminium_core::rows::step::set_probe(Some(Box::new(
                move |step: &aluminium_core::rows::RowStep| {
                    let now = platform::now();
                    if now.size.0 > 0 && nested.is_none() {
                        nested = Some(step.run());
                        let _ = sent.send((nested, platform::shown()));
                        platform::laid_out();
                    }
                    log(Entry::Run(now));
                },
            )));
            let app = App::new().window(
                Window::new(TITLE, || {
                    let lines = (0..60).map(|i| Text::new(format!("Line {i}")).into());
                    let rows = Column::new()
                        .child(Text::new(MARK))
                        .children(lines.collect::<Vec<View>>());
                    Scroll::new(rows).grow().into()
                })
                .size(320.0, 200.0),
            );
            let launched = aluminium_testkit::native::launch(app);
            let result = launched.and_then(|mut driver| {
                settle(&mut driver);
                let first = received
                    .try_recv()
                    .map_err(|_| "no run saw the window laid out")?;
                if first != (Some(false), false) {
                    return Err(format!(
                        "the first run after layout, (what a run inside it returned, \
                         whether the window was on screen): {first:?}"
                    ));
                }
                drive(&mut driver)?;
                let step = driver.driver.core().row_step();
                if step.recorded_requests() != 1 {
                    return Err(format!(
                        "{} requests were recorded while it ran, not 1",
                        step.recorded_requests()
                    ));
                }
                let logged = runs(&entries(0));
                if step.runs() != logged as u64 {
                    return Err(format!(
                        "{} runs, {logged} seen by the probe: a run happened inside a run",
                        step.runs()
                    ));
                }
                Ok(())
            });
            aluminium_core::rows::step::set_probe(None);
            result
        }

        type Driver = aluminium_testkit::native::NativeDriver;

        fn drive(driver: &mut Driver) -> Result<(), String> {
            ran_before_the_paint("the first show", &entries(0), |now| now.size.0 > 0)?;
            let mut change = |what: &str,
                              act: &mut dyn FnMut(&mut Driver) -> Result<(), String>,
                              part: fn(&Now) -> i32| {
                let (from, before) = (entries(0).len(), platform::now());
                act(driver).map_err(|e| format!("{what}: {e}"))?;
                settle(driver);
                let after = platform::now();
                if part(&after) == part(&before) {
                    return Err(format!("{what} changed nothing: {before:?}"));
                }
                ran_before_the_paint(what, &entries(from), |now| part(now) != part(&before))
            };
            change(
                "the wheel",
                &mut |d| d.wheel(MAIN, (100.0, 100.0), -2),
                |now| now.offset,
            )?;
            change("the scroller", &mut |_| platform::scroller(), |now| {
                now.offset
            })?;
            change("a resize", &mut |d| resize(d, MAIN, 380.0, 260.0), |now| {
                now.size.1
            })?;
            platform::own_points()
        }

        #[cfg(target_os = "macos")]
        mod platform {
            use super::{entries, log, runs, Entry, Now};
            use objc2::rc::Retained;
            use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
            use objc2_app_kit::{
                NSApplication, NSScrollView, NSView, NSViewBoundsDidChangeNotification,
                NSViewFrameDidChangeNotification, NSWindow,
            };
            use objc2_foundation::{
                NSDate, NSDefaultRunLoopMode, NSNotification, NSNotificationCenter, NSPoint,
                NSRect, NSRunLoop, NSSize,
            };

            define_class!(
                /// Content of the window that AppKit draws again whenever the
                /// clip view moves or changes size, as rows on screen are,
                /// and that logs each draw.
                #[unsafe(super = NSView)]
                #[thread_kind = MainThreadOnly]
                #[name = "RowStepPaintProbe"]
                struct PaintProbe;

                impl PaintProbe {
                    #[unsafe(method(drawRect:))]
                    fn draw_rect(&self, _dirty: NSRect) {
                        log(Entry::Paint(now()));
                    }

                    /// The pointer goes through to what is under it.
                    #[unsafe(method(hitTest:))]
                    fn hit_test(&self, _point: NSPoint) -> *mut NSView {
                        std::ptr::null_mut()
                    }

                    #[unsafe(method(clipChanged:))]
                    fn clip_changed(&self, _: &NSNotification) {
                        self.setNeedsDisplay(true);
                    }
                }
            );

            /// AppKit's own `drawRect:` is the paint. The probe goes into the
            /// window with the first run that sees it laid out
            /// ([`laid_out`]).
            pub fn watch_paints() -> Result<(), String> {
                Ok(())
            }

            /// The window is laid out and not on screen yet.
            pub fn laid_out() {
                let mtm = MainThreadMarker::new().expect("the main thread");
                let content = window().and_then(|w| w.contentView()).expect("content");
                let clip = scroll().expect("a scroll view").contentView();
                let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(8.0, 8.0));
                // SAFETY: `NSView`'s designated initializer; the class has no
                // ivars to set.
                let probe: Retained<PaintProbe> =
                    unsafe { msg_send![PaintProbe::alloc(mtm), initWithFrame: frame] };
                content.addSubview(&probe);
                clip.setPostsBoundsChangedNotifications(true);
                clip.setPostsFrameChangedNotifications(true);
                // SAFETY: the selector is defined on `PaintProbe` and takes
                // the notification; the centre drops the observer when it
                // deallocates, and the names are immutable constants.
                unsafe {
                    for name in [
                        NSViewBoundsDidChangeNotification,
                        NSViewFrameDidChangeNotification,
                    ] {
                        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                            &probe,
                            sel!(clipChanged:),
                            Some(name),
                            Some(&clip),
                        );
                    }
                }
            }

            fn window() -> Option<Retained<NSWindow>> {
                let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
                let mut windows = app.windows().into_iter();
                windows.find(|w| w.title().to_string() == super::TITLE)
            }

            fn scroll_in(view: &NSView) -> Option<Retained<NSScrollView>> {
                view.subviews().into_iter().find_map(|v| {
                    let inside = scroll_in(&v);
                    v.downcast::<NSScrollView>().ok().or(inside)
                })
            }

            fn scroll() -> Option<Retained<NSScrollView>> {
                scroll_in(&*window()?.contentView()?)
            }

            pub fn shown() -> bool {
                window().is_some_and(|w| w.isVisible())
            }

            pub fn now() -> Now {
                let Some(scroll) = scroll() else {
                    return Now::default();
                };
                let (size, clip) = (scroll.frame().size, scroll.contentView().bounds());
                Now {
                    size: (size.width as i32, size.height as i32),
                    offset: clip.origin.y as i32,
                }
            }

            /// What a drag of the scroller's knob does.
            pub fn scroller() -> Result<(), String> {
                let scroll = scroll().ok_or("no scroll view")?;
                let clip = scroll.contentView();
                clip.scrollToPoint(NSPoint::new(0.0, clip.bounds().origin.y + 150.0));
                scroll.reflectScrolledClipView(&clip);
                Ok(())
            }

            /// Each of AppKit's points alone: the clip view's notifications,
            /// before the loop turns, and the loop's observer, with no batch
            /// and no scroll.
            pub fn own_points() -> Result<(), String> {
                let clip = scroll().ok_or("no scroll view")?.contentView();
                let from = entries(0).len();
                clip.scrollToPoint(NSPoint::new(0.0, clip.bounds().origin.y + 20.0));
                if runs(&entries(from)) != 1 {
                    return Err(format!(
                        "a scrolled clip view ran the step {} times, not once",
                        runs(&entries(from))
                    ));
                }
                let from = entries(0).len();
                let mut size = clip.frame().size;
                size.height -= 10.0;
                clip.setFrameSize(size);
                if runs(&entries(from)) == 0 {
                    return Err("a resized clip view did not run the step".into());
                }
                // What the notifications left to draw is drawn, so the turns
                // below have only the loop's own observer to run the step.
                turn_until_drawn(0.05)?;
                // Core Animation commits as the loop is about to wait, and as
                // a run of it ends without waiting, which a run whose time is
                // up already does.
                for (turn, seconds) in [("waits", 0.05), ("only polls", -1.0)] {
                    paint_probe()?.setNeedsDisplay(true);
                    let drawn = turn_until_drawn(seconds)?;
                    if !matches!(drawn.first(), Some(Entry::Run(_))) {
                        return Err(format!(
                            "a loop that {turn} drew before the step: {drawn:?}"
                        ));
                    }
                }
                Ok(())
            }

            fn paint_probe() -> Result<Retained<PaintProbe>, String> {
                let content = window().and_then(|w| w.contentView());
                let views = content.ok_or("no content")?.subviews();
                let probe = views.into_iter().find_map(|v| v.downcast().ok());
                probe.ok_or_else(|| "no paint probe".into())
            }

            /// Run the loop, `seconds` at a time, until AppKit has drawn the
            /// probe; what was logged meanwhile.
            fn turn_until_drawn(seconds: f64) -> Result<Vec<Entry>, String> {
                let from = entries(0).len();
                for _ in 0..200 {
                    let until = NSDate::dateWithTimeIntervalSinceNow(seconds);
                    // SAFETY: an immutable constant.
                    let mode = unsafe { NSDefaultRunLoopMode };
                    NSRunLoop::currentRunLoop().runMode_beforeDate(mode, &until);
                    let turn = entries(from);
                    if turn.iter().any(|e| matches!(e, Entry::Paint(_))) {
                        return Ok(turn);
                    }
                }
                Err("the loop never drew the content".into())
            }
        }

        #[cfg(target_os = "linux")]
        mod platform {
            use super::{log, Entry, Now};
            use gtk4::prelude::*;
            use std::cell::Cell;

            thread_local! {
                static PAINTED: Cell<bool> = const { Cell::new(false) };
            }

            /// GTK presents a window before it paints it: watch the `paint`
            /// phase of each new window's frame clock, in which its surface
            /// renders. (Not the surface's `render`: GTK's own handler
            /// claims that, and no later one hears it.)
            pub fn watch_paints() -> Result<(), String> {
                gtk4::init().map_err(|e| e.to_string())?;
                let toplevels = gtk4::Window::toplevels();
                toplevels.connect_items_changed(|list, position, _, added| {
                    for i in position..position + added {
                        let Some(window) = list.item(i).and_downcast::<gtk4::Window>() else {
                            continue;
                        };
                        window.connect_realize(|window| {
                            if window.title().as_deref() != Some(super::TITLE) {
                                return;
                            }
                            if let Some(clock) = window.frame_clock() {
                                clock.connect_paint(|_| {
                                    PAINTED.with(|p| p.set(true));
                                    log(Entry::Paint(now()));
                                });
                            }
                        });
                    }
                });
                Ok(())
            }

            fn scroll_in(widget: &gtk4::Widget) -> Option<gtk4::ScrolledWindow> {
                let mut child = widget.first_child();
                while let Some(w) = child {
                    child = w.next_sibling();
                    let found = w.clone().downcast::<gtk4::ScrolledWindow>().ok();
                    if let Some(scroll) = found.or_else(|| scroll_in(&w)) {
                        return Some(scroll);
                    }
                }
                None
            }

            fn scroll() -> Option<gtk4::ScrolledWindow> {
                gtk4::Window::list_toplevels().into_iter().find_map(|w| {
                    let window = w.downcast_ref::<gtk4::Window>()?;
                    let ours = window.title().as_deref() == Some(super::TITLE);
                    ours.then(|| scroll_in(&w)).flatten()
                })
            }

            /// Watched since [`watch_paints`].
            pub fn laid_out() {}

            pub fn shown() -> bool {
                PAINTED.with(Cell::get)
            }

            pub fn now() -> Now {
                scroll().map_or(Now::default(), |scroll| Now {
                    size: (scroll.width(), scroll.height()),
                    offset: scroll.vadjustment().value() as i32,
                })
            }

            /// What a drag of the scrollbar does.
            pub fn scroller() -> Result<(), String> {
                let adjustment = scroll().ok_or("no scroll view")?.vadjustment();
                adjustment.set_value(adjustment.value() + 150.0);
                Ok(())
            }

            pub fn own_points() -> Result<(), String> {
                Ok(())
            }
        }

        #[cfg(target_os = "windows")]
        mod platform {
            use super::{log, Entry, Now};
            use std::cell::Cell;
            use windows::core::BOOL;
            use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
            use windows::Win32::Graphics::Gdi::ClientToScreen;
            use windows::Win32::System::Threading::GetCurrentThreadId;
            use windows::Win32::UI::WindowsAndMessaging::{
                CallNextHookEx, EnumChildWindows, EnumThreadWindows, GetAncestor, GetClientRect,
                GetParent, GetWindowRect, InternalGetWindowText, IsWindowVisible, SendMessageW,
                SetWindowsHookExW, CWPSTRUCT, GA_ROOT, MSG, PM_REMOVE, SB_PAGEDOWN, WH_CALLWNDPROC,
                WH_GETMESSAGE, WM_PAINT, WM_VSCROLL,
            };

            thread_local! {
                static WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
                static MARKER: Cell<Option<HWND>> = const { Cell::new(None) };
            }

            /// A paint message for the test's window or one inside it is
            /// about to be handled.
            fn painting(hwnd: HWND) {
                // SAFETY: a plain query.
                let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
                if window() == Some(root) {
                    log(Entry::Paint(now()));
                }
            }

            /// `WM_PAINT` as the loop takes it from the queue.
            unsafe extern "system" fn taken(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
                if code >= 0 && w.0 as u32 == PM_REMOVE.0 {
                    // SAFETY: `l` is the message for this kind of hook.
                    let msg = unsafe { *(l.0 as *const MSG) };
                    if msg.message == WM_PAINT {
                        painting(msg.hwnd);
                    }
                }
                // SAFETY: the arguments as given.
                unsafe { CallNextHookEx(None, code, w, l) }
            }

            /// `WM_PAINT` as `UpdateWindow` sends it.
            unsafe extern "system" fn sent(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
                if code >= 0 {
                    // SAFETY: `l` is the call for this kind of hook.
                    let call = unsafe { *(l.0 as *const CWPSTRUCT) };
                    if call.message == WM_PAINT {
                        painting(call.hwnd);
                    }
                }
                // SAFETY: the arguments as given.
                unsafe { CallNextHookEx(None, code, w, l) }
            }

            pub fn watch_paints() -> Result<(), String> {
                // SAFETY: hooks on this thread only, for its lifetime.
                unsafe {
                    let thread = GetCurrentThreadId();
                    SetWindowsHookExW(WH_GETMESSAGE, Some(taken), None, thread)
                        .and_then(|_| SetWindowsHookExW(WH_CALLWNDPROC, Some(sent), None, thread))
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            }

            /// The window's text, read without sending it a message.
            fn text(hwnd: HWND) -> String {
                let mut text = [0u16; 64];
                // SAFETY: a window of this thread, and a buffer of its length.
                let n = unsafe { InternalGetWindowText(hwnd, &mut text) } as usize;
                String::from_utf16_lossy(&text[..n])
            }

            /// Sets the `Option<HWND>` behind `found` to the window with the
            /// text [`super::TITLE`] or [`super::MARK`].
            unsafe extern "system" fn named(hwnd: HWND, found: LPARAM) -> BOOL {
                if [super::TITLE, super::MARK].contains(&text(hwnd).as_str()) {
                    // SAFETY: `found` is the `Option<HWND>` passed below.
                    unsafe { *(found.0 as *mut Option<HWND>) = Some(hwnd) };
                }
                BOOL(1)
            }

            fn window() -> Option<HWND> {
                if WINDOW.with(Cell::get).is_none() {
                    let mut found: Option<HWND> = None;
                    // SAFETY: the callback writes only to `found`, which
                    // outlives the call.
                    unsafe {
                        let _ = EnumThreadWindows(
                            GetCurrentThreadId(),
                            Some(named),
                            LPARAM(&mut found as *mut Option<HWND> as isize),
                        );
                    }
                    WINDOW.with(|w| w.set(found));
                }
                WINDOW.with(Cell::get)
            }

            fn marker() -> Option<HWND> {
                let window = window()?;
                if MARKER.with(Cell::get).is_none() {
                    let mut found: Option<HWND> = None;
                    // SAFETY: as in `window`.
                    unsafe {
                        let _ = EnumChildWindows(
                            Some(window),
                            Some(named),
                            LPARAM(&mut found as *mut Option<HWND> as isize),
                        );
                    }
                    MARKER.with(|m| m.set(found));
                }
                MARKER.with(Cell::get)
            }

            /// Watched since [`watch_paints`].
            pub fn laid_out() {}

            pub fn shown() -> bool {
                // SAFETY: a plain query.
                window().is_some_and(|w| unsafe { IsWindowVisible(w) }.as_bool())
            }

            pub fn now() -> Now {
                let (Some(window), Some(marker)) = (window(), marker()) else {
                    return Now::default();
                };
                let (mut client, mut mark) = (RECT::default(), RECT::default());
                let mut origin = POINT::default();
                // SAFETY: queries on live windows of this thread, into
                // structures valid for writes.
                unsafe {
                    let _ = GetClientRect(window, &mut client);
                    let _ = GetWindowRect(marker, &mut mark);
                    let _ = ClientToScreen(window, &mut origin);
                }
                if mark.right == mark.left {
                    return Now::default(); // not laid out
                }
                Now {
                    size: (client.right, client.bottom),
                    offset: origin.y - mark.top,
                }
            }

            /// A click in the scroll bar's track.
            pub fn scroller() -> Result<(), String> {
                let marker = marker().ok_or("no marker")?;
                // SAFETY: what the scroll bar sends its live window.
                unsafe {
                    let scroll = GetParent(marker).map_err(|e| e.to_string())?;
                    let page = WPARAM(SB_PAGEDOWN.0 as usize);
                    SendMessageW(scroll, WM_VSCROLL, Some(page), None);
                }
                Ok(())
            }

            pub fn own_points() -> Result<(), String> {
                Ok(())
            }
        }
    }

    /// The parts of the drivers the row-step test needs, by platform.
    mod platform_driver {
        use aluminium_core::inspect::BackendTestDriver;
        use aluminium_core::protocol::WindowId;
        use aluminium_testkit::native::NativeDriver;
        use std::time::Duration;

        /// Let the loop turn until what was done is on screen.
        pub fn settle(driver: &mut NativeDriver) {
            #[cfg(target_os = "macos")]
            driver.driver.run_for(Duration::from_millis(150));
            #[cfg(not(target_os = "macos"))]
            driver.driver.pump(Duration::from_millis(150));
        }

        pub fn resize(
            driver: &mut NativeDriver,
            window: WindowId,
            width: f32,
            height: f32,
        ) -> Result<(), String> {
            driver.driver.resize_window(window, width, height)
        }
    }
}

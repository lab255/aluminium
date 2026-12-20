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
        (
            "the_row_step_runs_after_layout_and_before_the_first_paint",
            row_step::runs_after_layout_and_before_the_first_paint,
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
    /// until a backend's tables land, runs at the backend's point: after
    /// the first layout and before the first paint. A request made while it
    /// runs is recorded and starts no second run. The probe reads the
    /// platform's own state from inside the run.
    mod row_step {
        use aluminium_core::prelude::*;
        use std::cell::RefCell;
        use std::rc::Rc;

        const TITLE: &str = "Row step";

        /// What the probe saw at a run.
        #[derive(Clone, Copy, Debug, Default)]
        struct Seen {
            /// The window exists natively, with its content laid out (a
            /// child with a non-empty frame).
            laid_out: bool,
            /// The platform has painted it (or shows it, where showing
            /// paints).
            painted: bool,
            /// What a request made from inside the run returned.
            nested: Option<bool>,
        }

        pub fn runs_after_layout_and_before_the_first_paint() -> Result<(), String> {
            let seen: Rc<RefCell<Vec<Seen>>> = Rc::default();
            platform::watch_paints()?;
            let log = seen.clone();
            aluminium_core::rows::step::set_probe(Some(Box::new(
                move |step: &aluminium_core::rows::RowStep| {
                    let (laid_out, painted) = platform::state();
                    let mut entry = Seen {
                        laid_out,
                        painted,
                        nested: None,
                    };
                    if laid_out && log.borrow().iter().all(|s| !s.laid_out) {
                        entry.nested = Some(step.run());
                    }
                    log.borrow_mut().push(entry);
                },
            )));
            let app = App::new().window(
                Window::new(TITLE, || {
                    Column::new()
                        .padding(16.0)
                        .child(Text::new("Rows go here"))
                        .into()
                })
                .size(320.0, 200.0),
            );
            let launched = aluminium_testkit::native::launch(app);
            aluminium_core::rows::step::set_probe(None);
            let driver = launched?;
            let step = driver.driver.core().row_step();
            let seen = seen.borrow();
            let first = seen
                .iter()
                .position(|s| s.laid_out)
                .ok_or_else(|| format!("no run saw the window laid out: {seen:?}"))?;
            let at = seen[first];
            if at.painted {
                return Err(format!(
                    "the first run after layout came after the first paint: {seen:?}"
                ));
            }
            if at.nested != Some(false) {
                return Err(format!(
                    "a request made while the step ran started another run: {seen:?}"
                ));
            }
            if step.recorded_requests() != 1 {
                return Err(format!(
                    "{} requests were recorded while it ran, not 1",
                    step.recorded_requests()
                ));
            }
            if step.runs() != seen.len() as u64 {
                return Err(format!(
                    "{} runs, {} seen by the probe: a run happened inside a run",
                    step.runs(),
                    seen.len()
                ));
            }
            Ok(())
        }

        #[cfg(target_os = "macos")]
        mod platform {
            use objc2::MainThreadMarker;
            use objc2_app_kit::NSApplication;

            /// AppKit paints a window when it shows it: a hidden window has
            /// not been painted.
            pub fn watch_paints() -> Result<(), String> {
                Ok(())
            }

            pub fn state() -> (bool, bool) {
                let Some(mtm) = MainThreadMarker::new() else {
                    return (false, false);
                };
                let app = NSApplication::sharedApplication(mtm);
                let mut found = (false, false);
                for window in app.windows().iter() {
                    if window.title().to_string() != super::TITLE {
                        continue;
                    }
                    let laid_out = window.contentView().is_some_and(|view| {
                        view.subviews()
                            .iter()
                            .any(|v| v.frame().size.width > 0.0 && v.frame().size.height > 0.0)
                    });
                    found = (found.0 || laid_out, found.1 || window.isVisible());
                }
                found
            }
        }

        #[cfg(target_os = "linux")]
        mod platform {
            use gtk4::prelude::*;
            use std::cell::Cell;

            thread_local! {
                static PAINTED: Cell<bool> = const { Cell::new(false) };
            }

            /// GTK presents a window before it paints it: watch each new
            /// window's surface for its first `render`.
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
                            if let Some(surface) = window.surface() {
                                surface.connect_render(|_, _| {
                                    PAINTED.with(|p| p.set(true));
                                    false
                                });
                            }
                        });
                    }
                });
                Ok(())
            }

            pub fn state() -> (bool, bool) {
                let laid_out = gtk4::Window::list_toplevels().into_iter().any(|w| {
                    w.downcast_ref::<gtk4::Window>().is_some_and(|w| {
                        w.title().as_deref() == Some(super::TITLE)
                            && w.child().is_some_and(|c| c.width() > 0 && c.height() > 0)
                    })
                });
                (laid_out, PAINTED.with(Cell::get))
            }
        }

        #[cfg(target_os = "windows")]
        mod platform {
            use windows::core::BOOL;
            use windows::Win32::Foundation::{HWND, LPARAM, RECT};
            use windows::Win32::System::Threading::GetCurrentThreadId;
            use windows::Win32::UI::WindowsAndMessaging::{
                EnumChildWindows, EnumThreadWindows, GetWindowRect, GetWindowTextW, IsWindowVisible,
            };

            /// Win32 paints a window once it is visible: windows are created
            /// hidden and shown after the batch.
            pub fn watch_paints() -> Result<(), String> {
                Ok(())
            }

            unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
                let mut title = [0u16; 64];
                // SAFETY: a window of this thread, and a buffer of its length.
                let n = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
                if String::from_utf16_lossy(&title[..n]) == super::TITLE {
                    // SAFETY: `found` is the `Option<HWND>` passed below.
                    unsafe { *(found.0 as *mut Option<HWND>) = Some(hwnd) };
                }
                BOOL(1)
            }

            /// Sets the `bool` behind `laid_out` for a child with a frame.
            unsafe extern "system" fn sized(hwnd: HWND, laid_out: LPARAM) -> BOOL {
                let mut rect = RECT::default();
                // SAFETY: a live child window, and `laid_out` is the `bool`
                // passed below.
                unsafe {
                    if GetWindowRect(hwnd, &mut rect).is_ok()
                        && rect.right > rect.left
                        && rect.bottom > rect.top
                    {
                        *(laid_out.0 as *mut bool) = true;
                    }
                }
                BOOL(1)
            }

            pub fn state() -> (bool, bool) {
                let mut found: Option<HWND> = None;
                // SAFETY: the callback writes only to `found`, which outlives
                // the call.
                unsafe {
                    let _ = EnumThreadWindows(
                        GetCurrentThreadId(),
                        Some(each),
                        LPARAM(&mut found as *mut Option<HWND> as isize),
                    );
                }
                let Some(hwnd) = found else {
                    return (false, false);
                };
                let mut laid_out = false;
                // SAFETY: a live window of this thread; the callback writes
                // only to `laid_out`, which outlives the call.
                unsafe {
                    let _ = EnumChildWindows(
                        Some(hwnd),
                        Some(sized),
                        LPARAM(&mut laid_out as *mut bool as isize),
                    );
                    (laid_out, IsWindowVisible(hwnd).as_bool())
                }
            }
        }
    }
}

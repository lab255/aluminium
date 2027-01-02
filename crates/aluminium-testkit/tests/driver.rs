//! The generic driver runner: disposal and window state are read back from
//! the driver, and the driver and its shadow share one clock.

use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::prelude::*;
use aluminium_core::{Environment, NativeParent, WidgetId, WidgetKind, WindowId};
use aluminium_testkit::visual::Image;
use aluminium_testkit::{
    run, DriverTarget, Expect, HeadlessDriver, HeadlessTarget, Input, Locator, Motion, Scenario,
    ScenarioTarget, TestDriverExt, WindowAction, WindowReadback,
};
use std::time::{Duration, Instant};

/// Wraps the loopback driver, optionally misbehaving.
struct Faulty {
    inner: HeadlessDriver,
    /// Ignore close requests: the native window and its widgets live on.
    ignore_close: bool,
    /// Discard pointer presses, as a surface whose `mouseUp:` reports
    /// nothing. `NativeAction::Click` still works: a shortcut past the
    /// pointer would hide the fault.
    ignore_presses: bool,
    /// Dismiss every context menu whatever answer was armed.
    ignore_answers: bool,
    /// List the platform's context menus upside down.
    reverse_menus: bool,
    /// Ignore the mouse wheel.
    stuck: bool,
    /// Report every window as unverifiable.
    no_window_readback: bool,
    content_limit: Option<(f32, f32)>,
    /// Leave this widget out of the mounted native tree, as a backend that
    /// created it but never attached it to its window.
    unmounted: Option<WidgetId>,
    /// Report this widget's native frame this far below the shadow's, as a
    /// production capture may place it.
    shifted: Option<(WidgetId, f32)>,
    /// The pointer presses the driver received, in window coordinates.
    presses: Vec<(f32, f32)>,
    /// What each capture in turn shows, one shade a frame; the last one
    /// from then on. Empty: the driver renders nothing.
    frames: Vec<u8>,
    /// How many captures were taken.
    captures: usize,
    /// Report controls that animate whatever the environment holds.
    animates: bool,
    /// How long what a page does takes to reach the core, if not at once.
    page_late: Option<Duration>,
    /// What pages did that has not reached it yet.
    under_way: Vec<(Instant, Input)>,
    /// The web view the two below are about.
    page: Option<WidgetId>,
    /// When the first message to it was seen.
    posted: Option<Instant>,
    /// How long the page takes to have the messages posted to it, as while
    /// its process is busy.
    page_busy: Duration,
    /// The page gets one message more than was posted to it, this long
    /// after those.
    stray: Option<Duration>,
}

impl Faulty {
    fn new(app: App) -> Self {
        Faulty {
            inner: HeadlessDriver::new(app),
            ignore_close: false,
            ignore_presses: false,
            ignore_answers: false,
            reverse_menus: false,
            stuck: false,
            no_window_readback: false,
            content_limit: None,
            unmounted: None,
            shifted: None,
            presses: Vec::new(),
            frames: Vec::new(),
            captures: 0,
            animates: true,
            page_late: None,
            under_way: Vec::new(),
            page: None,
            posted: None,
            page_busy: Duration::ZERO,
            stray: None,
        }
    }
}

impl BackendTestDriver for Faulty {
    fn pump(&mut self, max: Duration) {
        self.inner.pump(max);
        while self
            .under_way
            .first()
            .is_some_and(|(at, _)| *at <= Instant::now())
        {
            let (_, input) = self.under_way.remove(0);
            self.inner.input(&input).unwrap();
        }
        let posted = self.page.and_then(|id| self.inner.web_messages(id));
        if posted.is_some_and(|posted| !posted.is_empty()) {
            self.posted.get_or_insert_with(Instant::now);
        }
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let mut snapshot = self.inner.snapshot(id)?;
        if let Some((shifted, dy)) = self.shifted {
            if shifted == id {
                snapshot.frame.y += dy;
            }
        }
        Some(snapshot)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.inner.perform(id, action);
    }
}

impl TestDriverExt for Faulty {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        if !(self.ignore_close && *action == WindowAction::RequestClose) {
            self.inner.perform_window(window, action);
        }
    }
    fn window_content_limit(&self, _: WindowId) -> Option<(f32, f32)> {
        self.content_limit
    }
    fn window(&self, window: WindowId) -> WindowReadback {
        if self.no_window_readback {
            WindowReadback::Unverifiable
        } else {
            self.inner.window(window)
        }
    }
    fn advance(&mut self, ms: u64) {
        self.inner.advance(ms);
    }
    fn input(&mut self, input: &Input) -> Result<(), String> {
        if let Input::PointerDown { x, y, .. } = input {
            self.presses.push((*x, *y));
        }
        match input {
            Input::PointerDown { .. } | Input::PointerUp { .. } if self.ignore_presses => Ok(()),
            Input::WebNavigate { .. }
            | Input::WebSetPageTitle { .. }
            | Input::WebPostFromPage { .. }
                if self.page_late.is_some() =>
            {
                let at = Instant::now() + self.page_late.unwrap();
                self.under_way.push((at, input.clone()));
                Ok(())
            }
            Input::RespondToNextContextMenu(_) if self.ignore_answers => {
                self.inner.input(&Input::RespondToNextContextMenu(None))
            }
            _ => self.inner.input(input),
        }
    }
    /// Moves the shifted widget 1000 points a notch.
    fn wheel(&mut self, _: WindowId, _: (f32, f32), notches: i32) -> Result<(), String> {
        if let Some((_, dy)) = self.shifted.as_mut().filter(|_| !self.stuck) {
            *dy += 1000.0 * notches as f32;
        }
        Ok(())
    }
    fn watch_context_menus(&mut self) -> Result<(), String> {
        self.inner.watch_context_menus()
    }
    fn opened_context_menu(&mut self) -> Result<Option<Vec<String>>, String> {
        let mut opened = self.inner.opened_context_menu()?;
        if let Some(items) = opened.as_mut().filter(|_| self.reverse_menus) {
            items.reverse();
        }
        Ok(opened)
    }
    fn web_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        let mut messages = self.inner.web_messages(id)?;
        let ready = self.posted.map(|at| at + self.page_busy);
        if ready.is_none_or(|at| Instant::now() < at) {
            messages.clear();
        } else if let (Some(ready), Some(after)) = (ready, self.stray) {
            if Instant::now() >= ready + after {
                messages.push("stray".into());
            }
        }
        Some(messages)
    }
    fn controls_animate(&self) -> bool {
        self.animates
    }
    fn capture(&mut self, _: WindowId) -> Result<Image, String> {
        let last = self.frames.len().checked_sub(1).ok_or("no pixels")?;
        let shade = self.frames[self.captures.min(last)];
        self.captures += 1;
        Ok(Image::filled(2, 2, [shade, shade, shade, 255]))
    }
    fn native_tree(&self, windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let mut tree = self.inner.native_tree(windows)?;
        tree.retain(|(id, _)| Some(*id) != self.unmounted);
        Some(tree)
    }
}

fn labelled() -> App {
    App::new().window(Window::new("w", || Text::new("still here").into()).size(480.0, 360.0))
}

fn close_scenario() -> Scenario {
    Scenario::new("close", labelled)
        .request_close()
        .expect_absent("still here")
        .snapshot("closed")
}

#[test]
fn an_honest_driver_passes_the_close_scenario() {
    let scenario = close_scenario();
    let mut driver = DriverTarget::new(Faulty::new(scenario.app()), scenario.app());
    let via_driver = run(&scenario, &mut driver).unwrap();
    let via_headless = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    assert_eq!(via_driver, via_headless);
    assert!(via_driver.snapshots[0].1.contains("480x360 closed"));
    assert_eq!(driver.retired().len(), 1);
}

/// Astra's reproduction: a backend that ignores the close request used to
/// pass, because the runner took window state and the set of live ids from
/// the shadow.
#[test]
fn a_backend_that_ignores_close_fails_the_close_scenario() {
    let scenario = close_scenario();
    let mut faulty = Faulty::new(scenario.app());
    faulty.ignore_close = true;
    let mut driver = DriverTarget::new(faulty, scenario.app());
    let error = run(&scenario, &mut driver).unwrap_err();
    assert_eq!(error.step, 0, "{error}");
    assert!(
        error
            .message
            .contains("window 1 is open natively, but the app closed it"),
        "{}",
        error.message
    );
    assert!(
        error
            .message
            .contains("#1 was destroyed by the app, but the backend still has it: Label"),
        "{}",
        error.message
    );
    // The driver itself still reports the widget and the open window.
    assert!(driver.driver.snapshot(WidgetId(1)).is_some());
}

#[test]
fn a_snapshot_fails_when_the_driver_cannot_read_windows_back() {
    let scenario = Scenario::new("unverifiable", labelled)
        .expect_text(Locator::nth(WidgetKind::Label, 0), "still here")
        .snapshot("initial");
    let mut faulty = Faulty::new(scenario.app());
    faulty.no_window_readback = true;
    let error = run(&scenario, &mut DriverTarget::new(faulty, scenario.app())).unwrap_err();
    assert_eq!(error.step, 1, "{error}");
    assert!(
        error
            .message
            .contains("cannot read window 1 back from the native window"),
        "{}",
        error.message
    );
    assert!(error.tree.contains("window 1 <state not read back>"));
}

/// A 50 ms timer that replaces a label with a button. With the public
/// default `settle` (50 ms), a click used to advance the loopback driver's
/// clock through the timer while the shadow kept the label, leaving a
/// `<missing native widget>` in the tree.
#[test]
fn the_driver_and_its_shadow_share_one_clock() {
    let app = || {
        App::new().window(Window::new("t", || {
            let ready = signal(false);
            let clicks = signal(0);
            let mut fired = false;
            interval(50, move || {
                if !fired {
                    fired = true;
                    ready.set(true);
                }
            })
            .detach();
            Column::new()
                .child(Button::new("poke").on_click(move || clicks.update(|c| *c += 1)))
                .child(Dyn::new(move || {
                    if ready.get() {
                        Button::new("ready").into()
                    } else {
                        Text::new("waiting").into()
                    }
                }))
                .into()
        }))
    };
    let scenario = Scenario::new("timer", app)
        .click("poke")
        .expect_text(Locator::nth(WidgetKind::Label, 0), "waiting")
        .snapshot("before")
        .wait(50)
        .expect("ready", Expect::Enabled(true))
        .snapshot("after");
    let mut driver = DriverTarget::new(HeadlessDriver::new(scenario.app()), scenario.app());
    assert_eq!(driver.settle, Duration::from_millis(50));
    let via_driver = run(&scenario, &mut driver).unwrap();
    let via_headless = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    assert_eq!(via_driver, via_headless);
    for (_, tree) in &via_driver.snapshots {
        assert!(!tree.contains("<missing native widget>"), "{tree}");
    }
    assert!(via_driver.snapshots[1].1.contains("Button #3 \"ready\""));
}

/// Astra's probe (round 2): a label shown only under reduced motion. A
/// visual capture puts the native side in reduced motion and not the
/// reference, so the native window has the label and the reference does
/// not. The tree used to take its widgets from the reference, so the
/// rendering (and the layout snapshot) left the native label out.
fn reduced_motion_probe() -> App {
    App::new().window(
        Window::new("w", || {
            let environment = use_environment();
            Column::new()
                .child(Text::new("Always"))
                .child(show(
                    move || environment().reduce_motion,
                    || Text::new("Dyn").into(),
                ))
                .into()
        })
        .size(320.0, 200.0),
    )
}

#[test]
fn the_tree_shows_a_widget_only_the_native_side_has() {
    let mut steady = Environment::default();
    steady.reduce_motion = true;
    let mut native = Faulty::new(reduced_motion_probe());
    native.input(&Input::SimulateEnvironment(steady)).unwrap();
    let mut target = DriverTarget::new(native, reduced_motion_probe());
    target.compare = false;
    let rendered = target.tree().render();
    assert!(rendered.contains("\"Always\""), "{rendered}");
    assert!(rendered.contains("\"Dyn\""), "{rendered}");
    // Where the tree is compared, the extra widget is a difference.
    target.compare = true;
    let problems = target.tree().problems;
    assert!(
        problems
            .iter()
            .any(|p| p.contains("a native widget the reference does not have")),
        "{problems:?}"
    );
}

#[test]
fn the_tree_shows_a_widget_the_native_side_never_mounted() {
    let mut native = Faulty::new(labelled());
    native.unmounted = Some(WidgetId(1));
    let target = DriverTarget::new(native, labelled());
    let tree = target.tree();
    assert!(
        tree.render().contains("<missing native widget> #1"),
        "{}",
        tree.render()
    );
    assert!(
        tree.problems
            .iter()
            .any(|p| p.contains("#1 Label: no native widget")),
        "{:?}",
        tree.problems
    );
}

/// A pointer click lands where the platform shows the widget: its native
/// frame and its native ancestors', not the shadow's layout, which a
/// production capture lets differ.
#[test]
fn a_pointer_click_lands_on_the_native_frame() {
    let app = || {
        App::new().window(
            Window::new("w", || {
                Column::new()
                    .padding(8.0)
                    .child(
                        Surface::new()
                            .test_id("row")
                            .on_pointer(|_| {})
                            .child(Text::new("Row")),
                    )
                    .into()
            })
            .size(480.0, 360.0),
        )
    };
    let scenario = Scenario::new("native-click", app).pointer_click(Locator::test_id("row"));
    let mut driver = Faulty::new(app());
    let mut target = DriverTarget::new(Faulty::new(app()), app());
    let row = Locator::test_id("row")
        .resolve(&target.shadow.tree())
        .expect("the row");
    driver.shifted = Some((row, 100.0));
    target.driver = driver;
    target.compare = false;
    let (_, shadow) = target
        .shadow
        .window_frame(row)
        .expect("the shadow places it");
    run(&scenario, &mut target).expect("the click runs");
    assert_eq!(
        target.driver.presses,
        [(
            (shadow.x + shadow.width / 2.0).round(),
            (shadow.y + 100.0 + shadow.height / 2.0).round()
        )],
        "the press is at the native frame's centre, at a whole point"
    );
}

/// The title-bar check holds a native window to its own inset: AppKit's
/// 32pt and GTK's 46/45pt bands pass (at least the 28pt minimum, with
/// the label below the band the platform reports, which the shadow lays
/// out with too), and a band under 28pt fails.
#[test]
fn the_title_bar_check_reads_the_native_inset() {
    let app = || {
        App::new().window(
            Window::new("Insets", || {
                SafeArea::new(Text::new("below").test_id("label")).into()
            })
            .style(WindowStyle::FullSizeContent)
            .size(420.0, 300.0),
        )
    };
    let scenario = Scenario::new("title-bar", app)
        .expect_clears_title_bar(Locator::test_id("label"), 28.0)
        .snapshot("insets");
    for top in [32.0, 46.0, 45.0] {
        let driver = HeadlessDriver::new(app()).with_title_bar(top);
        assert_eq!(driver.window_insets(WindowId(1)).map(|i| i.top), Some(top));
        let mut target = DriverTarget::new(driver, app());
        run(&scenario, &mut target).unwrap_or_else(|e| panic!("{top}pt: {e}"));
        let label = Locator::test_id("label")
            .resolve(&target.shadow.tree())
            .unwrap();
        let (_, frame) = target.shadow.window_frame(label).unwrap();
        assert!(
            frame.y >= top,
            "{top}pt: the shadow lays the label out at {}",
            frame.y
        );
    }
    let mut target = DriverTarget::new(HeadlessDriver::new(app()).with_title_bar(20.0), app());
    let error = run(&scenario, &mut target).unwrap_err().to_string();
    assert!(error.contains("at least 28pt"), "{error}");
    // A valid title bar with the label laid out under it (no safe area):
    // the label must clear the inset, not only the inset be tall enough.
    let under = || {
        App::new().window(
            Window::new("Insets", || Text::new("under").test_id("label").into())
                .style(WindowStyle::FullSizeContent)
                .size(420.0, 300.0),
        )
    };
    let overlapping = Scenario::new("title-bar overlapped", under)
        .expect_clears_title_bar(Locator::test_id("label"), 28.0);
    let mut target = DriverTarget::new(HeadlessDriver::new(under()).with_title_bar(32.0), under());
    let error = run(&overlapping, &mut target).unwrap_err().to_string();
    assert!(error.contains("to clear the top inset 32"), "{error}");
}

/// `expect_shown` wants a widget that is shown: a hidden label with the
/// text (a list's unused empty slot) fails, as it would on screen; a
/// visible one passes even beside a hidden twin; no match at all stays a
/// locator miss.
#[test]
fn expect_shown_ignores_hidden_widgets() {
    let app = |visible: bool| {
        move || {
            App::new().window(
                Window::new("w", move || {
                    Column::new()
                        .child(Text::new("No Notes").hidden(true))
                        .child(Text::new("No Notes").hidden(!visible))
                        .into()
                })
                .size(320.0, 200.0),
            )
        }
    };
    let shown = Scenario::new("shown", app(true)).expect_shown("No Notes");
    run(&shown, &mut HeadlessTarget::new(app(true)())).unwrap_or_else(|e| panic!("{e}"));
    let hidden = Scenario::new("hidden", app(false)).expect_shown("No Notes");
    let error = run(&hidden, &mut HeadlessTarget::new(app(false)())).unwrap_err();
    assert!(error.message.contains("is hidden"), "{error}");
    let missing = Scenario::new("missing", app(true)).expect_shown("Some Notes");
    let error = run(&missing, &mut HeadlessTarget::new(app(true)())).unwrap_err();
    assert!(error.message.starts_with("no widget matches"), "{error}");
}

/// A window whose "gone" label the app destroys on Remove's key equivalent;
/// `extra` widgets first shift every id after them (a native core that
/// numbers its widgets higher than the reference, as Win32's does).
fn removable(extra: usize) -> App {
    App::new().window(
        Window::new("w", move || {
            let shown = signal(true);
            let mut column = Column::new();
            for i in 0..extra {
                column = column.child(Text::new(format!("extra {i}")));
            }
            column
                .child(show(move || shown.get(), || Text::new("gone").into()))
                .child(
                    Button::new("Remove")
                        .shortcut(Shortcut::primary('r'))
                        .on_click(move || shown.set(false)),
                )
                .child(Text::new("kept"))
                .into()
        })
        .size(480.0, 360.0),
    )
}

/// WS-5D (#51, #53 on Win32): a driver that is neither compared with the
/// reference nor held to its ids may number widgets differently, so the ids
/// the reference retires can be live widgets natively. Retirement then comes
/// from the driver's own core: the label it destroyed is gone, and the
/// widgets that share the reference's retired id are not reported.
#[test]
fn an_uncompared_driver_retires_by_its_own_cores_ids() {
    let scenario = Scenario::new("remove", || removable(0))
        .key_with(Key::Character('r'), Modifiers::PRIMARY)
        .snapshot("removed");
    let mut target = DriverTarget::new(HeadlessDriver::new(removable(2)), scenario.app());
    target.compare = false;
    target.check_ids = false;
    run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        target.driver.snapshot(WidgetId(1)).is_some(),
        "the driver's #1 is one of its extra labels, still live"
    );
    assert_eq!(target.retired().len(), 1, "{:?}", target.retired());
    assert!(
        !target.retired().contains(&WidgetId(1)),
        "retired by the driver's ids, not the reference's: {:?}",
        target.retired()
    );
}

/// The same two apps without the opt-out: the reference's ids name other
/// widgets than the driver's, so the first step fails and says where.
#[test]
fn an_uncompared_driver_with_other_ids_than_the_reference_fails() {
    let scenario = Scenario::new("shifted", || removable(0)).expect_shown("kept");
    let mut target = DriverTarget::new(HeadlessDriver::new(removable(2)), scenario.app());
    target.compare = false;
    let error = run(&scenario, &mut target).expect_err("the ids differ");
    assert_eq!(error.step, 0);
    assert!(
        error.message.contains("their ids name different widgets")
            && error.message.contains("Window(WindowId(1))"),
        "{error}"
    );
}

/// An app with a widget only Windows has: its sidebar ends in a Settings
/// button, built before the content.
fn with_settings() -> App {
    use aluminium_core::components::shell::{
        NavigationSplit, Settings, SettingsPane, Sidebar, SidebarItem, SidebarSection,
    };
    App::new()
        .settings(|| {
            Settings::new().pane(SettingsPane::new("General", Icon::Settings, || {
                Text::new("General")
            }))
        })
        .window(
            Window::new("Main", || {
                let place = signal(Some(0usize));
                let count = signal(0u32);
                NavigationSplit::new(
                    move || {
                        let section = SidebarSection::untitled().item(SidebarItem::new(0, "Home"));
                        Sidebar::new(place).section(section)
                    },
                    move || {
                        Column::new()
                            .child(Button::new("Add").on_click(move || count.update(|n| *n += 1)))
                            .child(Text::dynamic(move || format!("count {}", count.get())))
                    },
                )
                .into()
            })
            .size(900.0, 600.0),
        )
}

/// Wave 4's reference kept the core's macOS defaults under a Win32 driver
/// in production mode, so every id after the Settings button was two off.
/// It now runs on the platform of the driver's core, whichever that is.
#[test]
fn the_reference_runs_on_the_drivers_platform() {
    use aluminium_core::headless::headless_capabilities;
    use aluminium_core::Platform;
    let order_on = |platform| {
        let driver =
            HeadlessDriver::on_platform(with_settings(), headless_capabilities(), platform);
        driver.core_order().expect("an order")
    };
    assert_ne!(
        order_on(Platform::Windows),
        order_on(Platform::MacOS),
        "the app has a Windows-only widget"
    );
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let scenario = Scenario::new("settings", with_settings)
            .click("Add")
            .expect_shown("count 1");
        let driver = HeadlessDriver::on_platform(scenario.app(), headless_capabilities(), platform);
        let mut target = DriverTarget::new(driver, scenario.app());
        target.compare = false;
        assert_eq!(
            target.driver.core_order().expect("an order"),
            target.shadow.ui.core().document_order(),
            "{platform:?}"
        );
        run(&scenario, &mut target).unwrap_or_else(|e| panic!("{platform:?}: {e}"));
    }
}

/// Everything headless that is laid out for a platform measures a
/// registered font as that platform's text stack does. GDI's line is the
/// font's Windows metrics: for Typable 0.301 (975/275) the same 18 pt at
/// 14 pt as the others', with its baseline 14 down; for a copy with 0.300's
/// taller ones (1150/450), 22 pt with its baseline 16 down.
#[test]
fn a_registered_font_is_measured_as_on_the_platform_laid_out_for() {
    use aluminium_core::fonts::fixture;
    use aluminium_core::fonts::{register_font, FontSource};
    use aluminium_core::headless::headless_capabilities;
    use aluminium_core::Platform;
    use aluminium_testkit::polish::{mount, no_clipped_text, Preset};
    let file = fixture::path(&fixture::file("Regular"));
    let typable = register_font("Platform Sans", FontSource::path(&file)).unwrap();
    // The same face with usWinAscent/usWinDescent (OS/2 bytes 74..78) 1150/450.
    let mut tall = std::fs::read(&file).unwrap();
    let os2 = (0..usize::from(u16::from_be_bytes([tall[4], tall[5]])))
        .map(|i| 12 + i * 16)
        .find(|&at| &tall[at..at + 4] == b"OS/2")
        .map(|at| u32::from_be_bytes(tall[at + 8..at + 12].try_into().unwrap()) as usize)
        .expect("an OS/2 table");
    tall[os2 + 74..os2 + 78].copy_from_slice(&[0x04, 0x7e, 0x01, 0xc2]);
    let tall = register_font("Platform Tall Sans", FontSource::bytes(tall)).unwrap();
    for (id, windows_line, windows_baseline) in [(typable, 18.0, 14.0), (tall, 22.0, 16.0)] {
        let view = move || -> View {
            Row::new()
                .child(
                    Text::new("Typable")
                        .font_family(FontFamily::Named(id))
                        .font_size(14.0),
                )
                .into()
        };
        let app = move || App::new().window(Window::new("Fonts", view));
        let height = |ui: &aluminium_core::headless::HeadlessUi| {
            ui.absolute_frame(ui.find_by_text("Typable").unwrap())
                .height
        };
        for (platform, preset, line, baseline) in [
            (Platform::MacOS, Preset::MacOS, 18.0, 14.15),
            (
                Platform::Windows,
                Preset::Windows,
                windows_line,
                windows_baseline,
            ),
            (Platform::Linux, Preset::Gnome, 18.0, 14.15),
        ] {
            let driver = HeadlessDriver::on_platform(app(), headless_capabilities(), platform);
            assert_eq!(height(driver.ui()), line, "{platform:?}, the driver");
            let target = DriverTarget::new(driver, app());
            assert_eq!(height(&target.shadow.ui), line, "{platform:?}, its shadow");
            // A polish layout adds its preset's label chrome to the frame.
            let layout = mount(preset, (400.0, 300.0), view);
            let node = layout.nodes.iter().find(|n| n.text == "Typable").unwrap();
            assert_eq!(node.text_box().height, line, "{platform:?}, measured");
            let frame = node.frame.height - node.metrics.chrome.height;
            assert_eq!(frame, line, "{platform:?}, laid out");
            assert_eq!(no_clipped_text(&layout), []);
            let ascent = node.first_baseline().unwrap() - node.text_box().y;
            assert!((ascent - baseline).abs() < 0.01, "{platform:?}: {ascent}");
        }
    }
}

/// The environment a harness holds the driver in is held in the reference
/// too, so a view that builds other widgets under it builds them on both.
#[test]
fn the_reference_is_held_in_the_drivers_environment() {
    struct Steady(HeadlessDriver);
    impl BackendTestDriver for Steady {
        fn pump(&mut self, max: Duration) {
            self.0.pump(max);
        }
        fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
            self.0.snapshot(id)
        }
        fn perform(&mut self, id: WidgetId, action: NativeAction) {
            self.0.perform(id, action);
        }
    }
    impl TestDriverExt for Steady {
        fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
            self.0.perform_window(window, action);
        }
        fn window(&self, window: WindowId) -> WindowReadback {
            self.0.window(window)
        }
        fn core_order(&self) -> Option<aluminium_testkit::CoreOrder> {
            self.0.core_order()
        }
        fn held_environment(&self) -> Option<Environment> {
            let mut steady = Environment::default();
            steady.reduce_motion = true;
            Some(steady)
        }
    }
    let mut driver = Steady(HeadlessDriver::new(reduced_motion_probe()));
    let steady = driver.held_environment().expect("held");
    driver.0.input(&Input::SimulateEnvironment(steady)).unwrap();
    let mut target = DriverTarget::new(driver, reduced_motion_probe());
    target.compare = false;
    let scenario = Scenario::new("steady", reduced_motion_probe).expect_shown("Dyn");
    run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
}

fn fruit() -> App {
    use aluminium_core::theme::{ControlStyle, ThemeScope};
    App::new().window(
        Window::new("w", || {
            let choice = signal(0usize);
            ThemeScope::control_style(
                ControlStyle::Themed,
                Column::new()
                    .child(
                        Select::new(["Apple", "Banana", "Apple"])
                            .bind(choice)
                            .test_id("fruit"),
                    )
                    .child(Surface::new().on_click(|| {}).test_id("plain")),
            )
            .into()
        })
        .size(480.0, 360.0),
    )
}

/// A `select` step on a themed drop-down that cannot be performed says why,
/// the same on both headless targets, and leaves no menu open.
#[test]
fn a_choice_a_themed_drop_down_cannot_take_fails() {
    use aluminium_testkit::RecordingTarget;
    for (target, index, why) in [
        ("fruit", 3, "index 3 out of range (3 items)"),
        ("fruit", 2, "an earlier one is \"Apple\" too"),
        ("plain", 0, "Surface"),
    ] {
        let scenario = Scenario::new("fruit", fruit).select(Locator::test_id(target), index);
        let mut headless = HeadlessTarget::new(fruit());
        let error = run(&scenario, &mut headless).expect_err(why);
        assert!(error.message.contains(why), "{error}");
        assert!(headless.ui.context_menu.is_none(), "a menu stayed open");
        let error = run(&scenario, &mut RecordingTarget::new(fruit())).expect_err(why);
        assert!(error.message.contains(why), "{error}");
    }
}

/// The error of choosing item `index` of the drop-down, which shows
/// "Apple" (item 0), on a driver misbehaving as `fault` says. Uncompared,
/// as a production capture runs.
fn choosing(index: usize, fault: impl Fn(&mut Faulty)) -> Result<(), String> {
    let scenario = Scenario::new("fruit", fruit).select(Locator::test_id("fruit"), index);
    let mut driver = Faulty::new(fruit());
    fault(&mut driver);
    let mut target = DriverTarget::new(driver, fruit());
    target.compare = false;
    let result = run(&scenario, &mut target);
    assert!(
        target.shadow.ui.context_menu.is_none(),
        "the reference's menu stayed open"
    );
    assert!(target.driver.presses.len() <= 1, "pressed more than once");
    result.map(drop).map_err(|e| e.message)
}

/// A menu that opened and from which nothing was chosen: the drop-down's
/// face does not show the choice, so the step fails instead of passing on
/// the shadow's word.
#[test]
fn a_drop_down_the_platform_did_not_choose_from_fails() {
    choosing(1, |_| {}).unwrap_or_else(|e| panic!("{e}"));
    let error = choosing(1, |d| d.ignore_answers = true).expect_err("nothing was chosen");
    assert!(
        error.contains("but the platform shows Some(\"Apple\")"),
        "{error}"
    );
}

/// Astra's mutations: a press the platform discards used to pass when the
/// item asked for was the one already shown (nothing changes either way),
/// and went unnoticed while the step took the driver's `Click` shortcut.
#[test]
fn a_drop_down_whose_press_is_discarded_fails() {
    choosing(0, |_| {}).unwrap_or_else(|e| panic!("{e}"));
    for index in [0, 1] {
        let error = choosing(index, |d| d.ignore_presses = true).expect_err("no menu opened");
        assert!(error.contains("opened no menu on the platform"), "{error}");
    }
}

/// Astra's mutation: a platform menu with its items in another order used
/// to pass, because the item was chosen by its title alone.
#[test]
fn a_drop_down_whose_menu_is_out_of_order_fails() {
    for index in [0, 1] {
        let fruit = || {
            use aluminium_core::theme::{ControlStyle, ThemeScope};
            App::new().window(Window::new("w", || {
                let choice = signal(0usize);
                let select = Select::new(["Apple", "Banana", "Cherry"]).bind(choice);
                ThemeScope::control_style(ControlStyle::Themed, select.test_id("fruit")).into()
            }))
        };
        let scenario = Scenario::new("fruit", fruit).select(Locator::test_id("fruit"), index);
        let mut driver = Faulty::new(fruit());
        driver.reverse_menus = true;
        let mut target = DriverTarget::new(driver, fruit());
        target.compare = false;
        let error = run(&scenario, &mut target).expect_err("reversed");
        assert!(
            error
                .message
                .contains("lists [\"Cherry\", \"Banana\", \"Apple\"] on the platform"),
            "{error}"
        );
    }
}

/// The press lands at the centre of where the platform shows the control.
#[test]
fn a_drop_down_is_pressed_where_the_platform_shows_it() {
    let mut driver = Faulty::new(fruit());
    let mut target = DriverTarget::new(Faulty::new(fruit()), fruit());
    let id = Locator::test_id("fruit")
        .resolve(&target.shadow.tree())
        .expect("the drop-down");
    driver.shifted = Some((id, 100.0));
    target.driver = driver;
    target.compare = false;
    let (_, shadow) = target.shadow.window_frame(id).expect("placed");
    let scenario = Scenario::new("fruit", fruit).select(Locator::test_id("fruit"), 1);
    // The loopback driver hit-tests its real layout, so nothing opens there.
    run(&scenario, &mut target).expect_err("the press is 100pt below the control");
    assert_eq!(
        target.driver.presses,
        [(
            shadow.x + shadow.width / 2.0,
            shadow.y + 100.0 + shadow.height / 2.0
        )]
    );
}

/// A drop-down below the visible part of its scroll view (`theme-rs`'s
/// density, on Windows) is scrolled to before it is pressed, as a user
/// must; a press where it is would land on nothing.
#[test]
fn a_drop_down_out_of_view_is_scrolled_to() {
    use aluminium_core::theme::{ControlStyle, ThemeScope};
    let app = || {
        App::new().window(
            Window::new("w", || {
                let choice = signal(0usize);
                let select = Select::new(["Apple", "Banana"]).bind(choice);
                Scroll::new(ThemeScope::control_style(
                    ControlStyle::Themed,
                    Column::new().child(select.test_id("fruit")),
                ))
                .into()
            })
            .size(480.0, 360.0),
        )
    };
    let choose = |stuck| {
        let mut target = DriverTarget::new(Faulty::new(app()), app());
        target.compare = false;
        let id = Locator::test_id("fruit")
            .resolve(&target.shadow.tree())
            .expect("the drop-down");
        target.driver.shifted = Some((id, 2000.0));
        target.driver.stuck = stuck;
        let scenario = Scenario::new("fruit", app).select(Locator::test_id("fruit"), 1);
        let result = run(&scenario, &mut target).map(drop).map_err(|e| e.message);
        (result, target.driver.presses.len())
    };
    assert_eq!(choose(false), (Ok(()), 1));
    let (result, presses) = choose(true);
    let error = result.expect_err("it never came into view");
    assert!(error.contains("the wheel does not bring it in"), "{error}");
    assert_eq!(presses, 0);
}

/// A drawn slider below the visible part of its scroll view (`gallery-rs`, on
/// Windows) is scrolled to, and the press sets it in the reference too.
#[test]
fn a_drawn_slider_out_of_view_is_set_in_both() {
    use aluminium_core::theme::{ControlStyle, ThemeScope};
    let app = || {
        App::new().window(
            Window::new("w", || {
                let level = signal(0.2);
                let slider = Slider::new(0.0, 1.0).bind(level).test_id("level");
                let rows = Column::new()
                    .child(Column::new().height(900.0))
                    .child(slider)
                    .child(Text::dynamic(move || format!("{:.1}", level.get())));
                Scroll::new(ThemeScope::control_style(ControlStyle::Themed, rows)).into()
            })
            .size(480.0, 360.0),
        )
    };
    let scenario = Scenario::new("level", app)
        .set_value(Locator::test_id("level"), 0.8)
        .expect_shown("0.8");
    let mut target = DriverTarget::new(HeadlessDriver::new(app()), app());
    run(&scenario, &mut target).expect("the same in both");
}

/// Astra's reproduction: a driver with a 14pt body font and a builder that
/// adds a label for it. The reference kept the default 13pt, so it had one
/// label where the driver had two, under other ids.
#[test]
fn the_reference_builds_with_the_drivers_body_font() {
    use aluminium_core::headless::headless_capabilities;
    use aluminium_core::theme::TextRole;
    use aluminium_core::{DefaultMetrics, PlatformMetrics};
    struct Body14;
    impl PlatformMetrics for Body14 {
        fn control_metrics(
            &self,
            kind: WidgetKind,
            size: aluminium_core::ControlSize,
        ) -> aluminium_core::ControlMetrics {
            DefaultMetrics.control_metrics(kind, size)
        }
        fn body_font(&self) -> aluminium_core::TextStyle {
            aluminium_core::TextStyle::new(14.0)
        }
        fn system_color(
            &self,
            color: aluminium_core::SystemColor,
            appearance: aluminium_core::Appearance,
        ) -> aluminium_core::Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
    }
    let app = || {
        App::new().window(Window::new("w", || {
            let large = use_theme().type_style(TextRole::Body).size >= 14.0;
            let mut column = Column::new();
            if large {
                column = column.child(Text::new("large"));
            }
            column.child(Text::new("always")).into()
        }))
    };
    let metrics = std::rc::Rc::new(Body14);
    let driver = HeadlessDriver::with_metrics(app(), headless_capabilities(), metrics);
    let mut target = DriverTarget::new(driver, app());
    target.compare = false;
    let order = target.driver.core_order().expect("an order");
    assert_eq!(order.iter().map(|(_, ids)| ids.len()).sum::<usize>(), 2);
    assert_eq!(order, target.shadow.ui.core().document_order());
    let scenario = Scenario::new("body", app).expect_shown("large");
    run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
}

/// The capture of a driver showing `frames`: its shade, its source and how
/// many frames were taken.
fn captured(frames: Vec<u8>) -> (u8, Option<String>, usize) {
    let mut driver = Faulty::new(labelled());
    driver.frames = frames;
    let mut target = DriverTarget::new(driver, labelled());
    let image = target.capture(WindowId(1), Motion::ComesToRest).unwrap();
    (image.pixels[0], image.source, target.driver.captures)
}

/// A control animating past the settle time (AppKit's switch, 0.8 s) is
/// captured once it is at rest, not in the middle of its slide.
#[test]
fn a_capture_waits_for_the_window_to_come_to_rest() {
    // At rest already: the frames that show it, no more.
    assert_eq!(captured(vec![9]), (9, None, 5));
    // Sliding for 40 frames, holding one shade for a moment on the way.
    let mut slide: Vec<u8> = (0..40).collect();
    slide.splice(20..20, [20, 20]);
    slide.push(200);
    let (shade, source, _) = captured(slide);
    assert_eq!((shade, source), (200, None));
    // Where nothing animates, one frame: the wait would cost a slow runner
    // the seconds after which a toast dismisses itself.
    let mut driver = Faulty::new(labelled());
    driver.frames = vec![1, 2, 3];
    driver.animates = false;
    let mut target = DriverTarget::new(driver, labelled());
    let image = target.capture(WindowId(1), Motion::ComesToRest).unwrap();
    assert_eq!(image.pixels[0], 1);
    assert_eq!(target.driver.captures, 1);
}

/// Astra's reproduction: two shades in turn, so that the last frame before
/// the limit equals the baseline. Such a window has no pixels to compare
/// (natively the scene is `NOT CAPTURED`, which fails every run), unless
/// the scene file says that it keeps moving.
#[test]
fn a_window_that_never_rests_is_captured_only_where_the_scene_says_so() {
    let frames = || (0..=255).map(|n| 1 + n % 2).collect::<Vec<u8>>();
    let capture = |text: &str| {
        let steps = aluminium_testkit::visual::scenes::parse(text).unwrap();
        let scenario = aluminium_testkit::visual::scenes::apply(
            Scenario::new("moving", labelled),
            &steps[0].1,
        )
        .capture("moving");
        let mut driver = Faulty::new(labelled());
        driver.frames = frames();
        let mut target = DriverTarget::new(driver, labelled());
        let mut report = run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(target.driver.captures, 121);
        report.captures.remove(0)
    };
    let undeclared = capture("scene s\n  wait 1\n");
    assert_eq!(undeclared.image, None);
    let why = undeclared.no_image.unwrap_or_default();
    assert!(why.contains("never came to rest"), "{why}");

    let declared = capture("scene s\n  continuous-motion\n  wait 1\n");
    let image = declared.image.expect("captured in motion");
    assert_eq!(image.source.as_deref(), Some("(still changing)"));
}

/// Below 600 points wide the app builds another tree, as Notes collapses
/// its sidebar in a compact window.
fn breakpoint() -> App {
    App::new().window(
        Window::new("Breakpoint", || {
            let size = aluminium_core::responsive::use_window_size();
            Column::new()
                .child(Text::new("Always"))
                .child(show(
                    move || size.get().width < 600.0,
                    || Text::new("Compact").into(),
                ))
                .into()
        })
        .size(800.0, 500.0),
    )
}

/// A platform that keeps a window on its screen: moved to a display of
/// another scale, the window is made smaller (Windows on a 1024 × 768
/// runner screen at 2x: 1000 points are 2000 pixels).
struct Clamping(HeadlessDriver);
impl BackendTestDriver for Clamping {
    fn pump(&mut self, max: Duration) {
        self.0.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.0.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.0.perform(id, action);
    }
}
impl TestDriverExt for Clamping {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        self.0.perform_window(window, action);
    }
    fn window(&self, window: WindowId) -> WindowReadback {
        self.0.window(window)
    }
    fn core_order(&self) -> Option<aluminium_testkit::CoreOrder> {
        self.0.core_order()
    }
    fn window_scale(&self, window: WindowId) -> f32 {
        self.0.window_scale(window)
    }
    fn input(&mut self, input: &Input) -> Result<(), String> {
        self.0.input(input)?;
        if let Input::Scale { window, scale } = input {
            let fits = 1024.0 / scale;
            self.0.perform_window(
                *window,
                &WindowAction::Resize {
                    width: fits.min(800.0),
                    height: 384.0,
                },
            );
        }
        Ok(())
    }
}

/// The Notes 2x step (#97): a scale change after which the platform made
/// the window smaller must leave the reference with the same window, so
/// both build the compact tree and their ids name the same widgets.
#[test]
fn the_reference_takes_the_size_the_platform_gives_after_a_scale_change() {
    let mut target = DriverTarget::new(Clamping(HeadlessDriver::new(breakpoint())), breakpoint());
    target.compare = false;
    let scenario = Scenario::new("scaled", breakpoint)
        .scale(2.0)
        .expect_shown("Compact")
        .capture("scaled");
    let report = run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
    let layout = &report.captures[0].layout;
    assert!(layout.contains("512x384"), "{layout}");
    let window = &target.shadow.ui.windows[&WindowId(1)];
    assert_eq!(
        (window.width, window.height, window.scale),
        (512.0, 384.0, 2.0)
    );
}

/// Cells in as many columns as the window has room for, each row matched by
/// its place: a change of the width builds some cells again, not all.
fn wrapping() -> App {
    use aluminium_core::use_window_size;
    App::new().window(
        Window::new("Swatches", || {
            let size = use_window_size();
            let columns = memo(move || if size.get().width < 1060.0 { 3 } else { 4 });
            Dyn::new(move || {
                let cells: Vec<usize> = (0..12).collect();
                let rows = cells.chunks(columns.get()).map(|row| {
                    let row = row.iter().map(|i| Text::new(format!("cell {i}")).into());
                    Row::new().children(row.collect::<Vec<View>>()).into()
                });
                Column::new().children(rows.collect::<Vec<View>>()).into()
            })
            .into()
        })
        .size(1100.0, 720.0),
    )
}

/// The kit playground on CI's 1024-point screens: the platform opens the
/// window narrower than the app asks for, after its core built the app. The
/// reference takes the same way there, so their ids name the same widgets.
/// Built at either size alone, or not told, it is refused.
#[test]
fn an_uncompared_reference_takes_the_size_the_platform_opened_a_window_at() {
    let clamped = || {
        let mut driver = HeadlessDriver::new(wrapping());
        let (width, height) = (1024.0, 661.0);
        driver.perform_window(WindowId(1), &WindowAction::Resize { width, height });
        driver
    };
    let scenario = Scenario::new("opened", wrapping).capture("opened");
    let mut target = DriverTarget::uncompared(clamped(), wrapping());
    let report = run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
    let layout = &report.captures[0].layout;
    assert!(layout.contains("1024x661"), "{layout}");

    let mut untold = DriverTarget::new(clamped(), wrapping());
    untold.compare = false;
    let error = run(&scenario, &mut untold).expect_err("the reference is wider");
    assert!(
        error.message.contains("their ids name different widgets"),
        "{error}"
    );
    // One that builds other widgets is refused at the platform's size too.
    let mut other = DriverTarget::uncompared(clamped(), removable(0));
    assert!(run(&scenario, &mut other).is_err());
    // A compared run still reports the size.
    let mut compared = DriverTarget::new(clamped(), wrapping());
    let error = run(&scenario, &mut compared).expect_err("compared");
    assert!(error.message.contains("content size"), "{error}");
}

fn opened_at(
    scenario: &Scenario,
    room: (f32, f32),
    (width, height): (f32, f32),
) -> DriverTarget<Faulty> {
    let mut driver = Faulty::new(scenario.app());
    driver.content_limit = Some(room);
    driver.perform_window(WindowId(1), &WindowAction::Resize { width, height });
    DriverTarget::new(driver, scenario.app())
}

#[test]
fn a_compared_opening_can_fill_either_or_both_sides_of_the_work_area() {
    let scenario = Scenario::new("opened", wrapping).snapshot("opened");
    for (room, actual) in [
        ((1024., 800.), (1024., 720.)),
        ((1280., 661.), (1100., 661.)),
        ((1024., 661.), (1024., 661.)),
        ((1023.5, 660.5), (1024., 661.)),
    ] {
        let mut target = opened_at(&scenario, room, actual);
        run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
    }
}

#[test]
fn a_reduced_side_must_fill_the_work_area_with_only_rounding() {
    let scenario = Scenario::new("opened", wrapping).snapshot("opened");
    for (room, actual) in [
        ((1280., 800.), (1024., 720.)),
        ((1024., 800.), (1024., 719.)),
        ((1280., 661.), (1099., 661.)),
        ((1024., 661.), (1023., 661.)),
        ((1024., 661.), (1024., 660.)),
        ((1024., 661.), (1101., 661.)),
        ((1024., 661.), (1084., 661.)),
        ((1024., 661.), (1029., 661.)),
        ((1024., 661.), (1028., 661.)),
        ((1023.49, 661.), (1024., 661.)),
        ((1024., 660.49), (1024., 661.)),
        ((1024., 661.), (1024., 666.)),
        ((1., 1.), (300., 200.)),
    ] {
        let mut target = opened_at(&scenario, room, actual);
        let error = run(&scenario, &mut target).expect_err("wrong opening size");
        assert!(
            error.message.contains("content size"),
            "{room:?} {actual:?}: {error}"
        );
    }
}

#[test]
fn a_resize_at_step_zero_keeps_the_ids_from_opening_and_cannot_hide_a_wrong_size() {
    use aluminium_testkit::examples::{scenario, Example};
    let mut theme = scenario(Example::named("theme-rs"));
    theme.steps.truncate(1);
    let mut target = opened_at(&theme, (1024., 800.), (1024., 720.));
    run(&theme, &mut target).unwrap_or_else(|e| panic!("{e}"));

    // Windows 2025 on a 1024x768 desktop with a 48-pixel taskbar.
    let mut tracked = opened_at(&theme, (1028., 681.), (1028., 681.));
    run(&theme, &mut tracked).unwrap_or_else(|e| panic!("{e}"));

    let mut wrong = opened_at(&theme, (1024., 800.), (1024., 719.));
    let error = run(&theme, &mut wrong).expect_err("height changed too");
    assert!(error.message.contains("content size"), "{error}");
}

#[test]
fn an_opening_mismatch_reports_the_limit_and_keeps_its_classification() {
    let scenario = Scenario::new("opened", labelled).snapshot("opened");
    let mut target = opened_at(&scenario, (420., 320.), (420., 319.));
    let error = run(&scenario, &mut target).expect_err("height below the limit");
    assert!(error.message.contains("reported limit 420x320"), "{error}");
    assert_eq!(error.kind.to_string(), "mismatch window1.size");
}

/// The loop goes idle long before a busy page has a message: the step waits
/// for the page, and still counts one too many.
#[test]
fn web_messages_are_waited_for() {
    let app = || {
        App::new().window(
            Window::new("Web", || {
                let handle = WebViewHandle::new();
                let post = handle.clone();
                Column::new()
                    .child(Button::new("Post").on_click(move || {
                        post.post_message("hello");
                    }))
                    .child(WebView::new("about:blank").handle(&handle))
                    .into()
            })
            .size(480.0, 360.0),
        )
    };
    let page = || Locator::nth(WidgetKind::WebView, 0);
    let scenario = Scenario::new("web messages", app)
        .expect_web_messages(page(), &[])
        .click("Post")
        .expect_web_messages(page(), &["hello"]);
    let run_with = |page_busy, stray| {
        let mut driver = Faulty::new(scenario.app());
        (driver.page_busy, driver.stray) = (page_busy, stray);
        let mut target = DriverTarget::new(driver, scenario.app());
        target.driver.page = Some(page().resolve(&target.shadow.tree()).unwrap());
        run(&scenario, &mut target).map_err(Box::new)
    };
    // Longer than the look for one too many.
    let busy = Duration::from_millis(400);
    run_with(Duration::ZERO, None).unwrap();
    run_with(busy, None).unwrap();
    let error = run_with(busy, Some(Duration::from_millis(50))).unwrap_err();
    assert_eq!(error.step, 2, "{error}");
    assert!(error.message.contains("stray"), "{error}");
}

/// What a page reports can reach the app after the step that caused it: the
/// step waits, and still fails where it never comes.
#[test]
fn what_a_page_reports_is_waited_for() {
    let app = || {
        App::new().window(
            Window::new("Web", || {
                let last = signal(String::from("none"));
                Column::new()
                    .child(Text::dynamic(move || format!("web {}", last.get())))
                    .child(
                        WebView::new("about:blank")
                            .on_navigated(move |url| last.set(format!("navigated {url}")))
                            .on_title_changed(move |t| last.set(format!("title {t}")))
                            .on_message(move |m| last.set(format!("message {m}"))),
                    )
                    .into()
            })
            .size(480.0, 360.0),
        )
    };
    let page = || Locator::nth(WidgetKind::WebView, 0);
    let steps = [
        Scenario::new("message", app)
            .web_post_from_page(page(), "ping")
            .expect_shown("web message ping"),
        Scenario::new("navigation", app)
            .web_navigate(page(), "about:blank?page")
            .expect_shown("web navigated about:blank?page"),
        Scenario::new("title", app)
            .web_set_page_title(page(), "Page")
            .expect_shown("web title Page"),
    ];
    for scenario in &steps {
        let run_with = |late, wait| {
            let mut driver = Faulty::new(scenario.app());
            driver.page_late = Some(late);
            let mut target = DriverTarget::new(driver, scenario.app());
            target.page_wait = wait;
            run(scenario, &mut target).map_err(Box::new)
        };
        let (soon, long) = (Duration::from_millis(100), Duration::from_secs(10));
        // The tree is wrong when the step ends and right a little later:
        // that passes on purpose.
        run_with(soon, long).unwrap();
        let error = run_with(long, soon).unwrap_err();
        assert_eq!(
            (error.step, error.kind.to_string().as_str()),
            (0, "mismatch #1.text")
        );
    }
}

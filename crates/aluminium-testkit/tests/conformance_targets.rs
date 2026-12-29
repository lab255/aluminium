//! The conformance scenarios on the headless targets: they pass, every
//! target agrees after every step, and the expected-failure lists are
//! well formed. The native run itself is `tests/conformance.rs`.

use aluminium_core::inspect::{CellsSnapshot, NativeAction};
use aluminium_core::{WidgetId, WindowId};
use aluminium_testkit::conformance::{self, scenario_names, scenarios, PLATFORMS};
use aluminium_testkit::{
    run, DriverTarget, Field, HeadlessDriver, HeadlessTarget, Input, RecordingTarget, Scenario,
    ScenarioTarget, Step, Tree, WindowAction,
};

/// Forwards every step to two targets and requires identical trees after
/// each one.
struct Lockstep<A, B> {
    a: A,
    b: B,
}

impl<A: ScenarioTarget, B: ScenarioTarget> Lockstep<A, B> {
    fn agree(&self, after: &str) -> Result<(), String> {
        let (a, b) = (self.a.tree().render(), self.b.tree().render());
        if a == b {
            Ok(())
        } else {
            Err(format!(
                "targets disagree after {after}\n--- first\n{a}--- second\n{b}"
            ))
        }
    }
}

impl<A: ScenarioTarget, B: ScenarioTarget> ScenarioTarget for Lockstep<A, B> {
    fn tree(&self) -> Tree {
        self.a.tree()
    }
    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        self.a.perform(id, action)?;
        self.b.perform(id, action)?;
        self.agree(&format!("{action:?} on {id}"))
    }
    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        self.a.window_action(window, action)?;
        self.b.window_action(window, action)?;
        self.agree(&format!("{action:?}"))
    }
    fn wait(&mut self, ms: u64) {
        self.a.wait(ms);
        self.b.wait(ms);
    }
    fn input(&mut self, input: &Input) -> Result<(), String> {
        self.a.input(input)?;
        self.b.input(input)?;
        self.agree(&format!("{input:?}"))
    }
    fn clipboard(&self) -> Result<Option<String>, String> {
        let (a, b) = (self.a.clipboard()?, self.b.clipboard()?);
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on the clipboard: {a:?} and {b:?}"
            ))
        }
    }
    fn window_frame(
        &self,
        id: WidgetId,
    ) -> Result<(aluminium_core::WindowId, aluminium_core::Rect), String> {
        let (a, b) = (self.a.window_frame(id)?, self.b.window_frame(id)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!("targets place {id} at {a:?} and {b:?}"))
        }
    }
    fn window_insets(
        &self,
        window: aluminium_core::WindowId,
    ) -> Result<aluminium_core::WindowInsets, String> {
        let (a, b) = (self.a.window_insets(window)?, self.b.window_insets(window)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on {window:?}'s insets: {a:?} and {b:?}"
            ))
        }
    }
    fn scrolled_into_view(&self, id: WidgetId) -> Result<bool, String> {
        let (a, b) = (
            self.a.scrolled_into_view(id)?,
            self.b.scrolled_into_view(id)?,
        );
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on {id} scrolled into view: {a} and {b}"
            ))
        }
    }
    fn web_messages(&self, id: WidgetId) -> Result<Vec<String>, String> {
        let (a, b) = (self.a.web_messages(id)?, self.b.web_messages(id)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on {id}'s page messages: {a:?} and {b:?}"
            ))
        }
    }
    fn wait_for_web_messages(
        &mut self,
        id: WidgetId,
        at_least: usize,
    ) -> Result<Vec<String>, String> {
        self.a.wait_for_web_messages(id, at_least)?;
        self.b.wait_for_web_messages(id, at_least)?;
        self.web_messages(id)
    }
    fn wait_for_pages(&mut self) {
        self.a.wait_for_pages();
        self.b.wait_for_pages();
    }
    fn web_failures(&mut self, id: WidgetId, at_least: u32) -> Result<u32, String> {
        let (a, b) = (
            self.a.web_failures(id, at_least)?,
            self.b.web_failures(id, at_least)?,
        );
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on {id}'s load failures: {a} and {b}"
            ))
        }
    }
    fn context_menu_items(&self, window: WindowId) -> Result<Option<Vec<String>>, String> {
        let (a, b) = (
            self.a.context_menu_items(window)?,
            self.b.context_menu_items(window)?,
        );
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on the context menu: {a:?} and {b:?}"
            ))
        }
    }
    fn alert_titles(&self, window: WindowId) -> Result<Vec<String>, String> {
        let (a, b) = (self.a.alert_titles(window)?, self.b.alert_titles(window)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on the alerts shown: {a:?} and {b:?}"
            ))
        }
    }
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        let (a, b) = (self.a.opened_urls()?, self.b.opened_urls()?);
        if a == b {
            Ok(a)
        } else {
            Err(format!("targets disagree on opened URLs: {a:?} and {b:?}"))
        }
    }
    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let (a, b) = (self.a.read_field(id, field)?, self.b.read_field(id, field)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!("targets disagree on {id} {field}: {a:?} and {b:?}"))
        }
    }
    fn cells(&self, id: WidgetId) -> Result<CellsSnapshot, String> {
        let (a, b) = (self.a.cells(id)?, self.b.cells(id)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!("targets disagree on {id}'s cells: {a:?} and {b:?}"))
        }
    }
    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        let (a, b) = (self.a.cell_text(id)?, self.b.cell_text(id)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!(
                "targets disagree on {id}'s cell text: {a:?} and {b:?}"
            ))
        }
    }
}

fn each(check: impl Fn(&Scenario) -> Result<(), String>) {
    let failures: Vec<String> = scenarios()
        .iter()
        .filter_map(|s| check(s).err().map(|e| format!("{}: {e}", s.name)))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn every_scenario_passes_headless() {
    each(|scenario| {
        run(scenario, &mut HeadlessTarget::for_scenario(scenario))
            .map(drop)
            .map_err(|e| e.to_string())
    });
}

/// The recorder (whose log the coverage test reads) models every input
/// exactly as the headless reference does. It has no accessibility dump,
/// so the accessibility steps are left out here; they read state and
/// change nothing. Nor does it model a table's rows (it keeps no row
/// store, so none are built): the table scenarios (`conformance/tables.rs`)
/// are left out too.
#[test]
fn recorder_agrees_with_headless_after_every_step() {
    each(|scenario| {
        if scenario.name.starts_with("table-") {
            return Ok(());
        }
        let mut without_a11y = scenario.clone();
        without_a11y
            .steps
            .retain(|step| !matches!(step, Step::A11y { .. }));
        let mut both = Lockstep {
            a: HeadlessTarget::for_scenario(scenario),
            b: RecordingTarget::for_scenario(scenario),
        };
        both.agree("init")?;
        run(&without_a11y, &mut both)
            .map(drop)
            .map_err(|e| e.to_string())
    });
}

/// The generic driver runner, over the loopback driver and with its
/// comparison on, reports exactly what the headless runner reports,
/// accessibility dumps and capture layouts included (neither has pixels;
/// each says why in its own words, which is not compared).
#[test]
fn driver_runner_matches_headless_runner() {
    let comparable = |mut report: aluminium_testkit::Report| {
        for capture in &mut report.captures {
            capture.no_image = capture.no_image.as_ref().map(|_| String::new());
        }
        report
    };
    each(|scenario| {
        let mut driver = DriverTarget::new(HeadlessDriver::for_scenario(scenario), scenario.app());
        let via_driver = comparable(run(scenario, &mut driver).map_err(|e| e.to_string())?);
        let via_headless = comparable(
            run(scenario, &mut HeadlessTarget::for_scenario(scenario))
                .map_err(|e| e.to_string())?,
        );
        if via_driver == via_headless {
            Ok(())
        } else {
            Err(format!(
                "driver and headless reports differ:\n{via_driver:#?}\n{via_headless:#?}"
            ))
        }
    });
}

/// Every scenario that compares accessibility trees produces a dump that
/// parses in the normalized format.
#[test]
fn headless_accessibility_dumps_parse() {
    each(|scenario| {
        let report = run(scenario, &mut HeadlessTarget::for_scenario(scenario))
            .map_err(|e| e.to_string())?;
        for (name, dump) in report.a11y {
            let tree = aluminium_testkit::a11y::A11yTree::parse(&dump)
                .map_err(|e| format!("{name}: {e}\n{dump}"))?;
            if tree.render() != dump {
                return Err(format!(
                    "{name}: the headless dump is not in canonical form\n{dump}---\n{}",
                    tree.render()
                ));
            }
        }
        Ok(())
    });
}

/// Every platform's list parses and names only real scenarios, on every
/// OS (the native run additionally fails on an entry that passes).
#[test]
fn expected_failure_lists_are_well_formed() {
    let names = scenario_names();
    for platform in PLATFORMS {
        let list = conformance::expected_failures(platform).unwrap();
        assert!(
            list.unknown(&names).is_empty(),
            "expected-fail/{platform}.txt names unknown scenarios: {:?}",
            list.unknown(&names)
        );
    }
    // The native visual scenes in the same files.
    let scenes = aluminium_testkit::visual::scenes::names().unwrap();
    assert_eq!(
        aluminium_testkit::visual::list_problems(&scenes),
        Vec::<String>::new()
    );
}

/// A GTK-like driver for the `pointer` scenario: positions arrive with
/// float error, a press is followed by a Move at its position, there is
/// no way to cancel the pointer, and (when `drop_moves`) moves are
/// discarded.
struct PointerDriver {
    inner: HeadlessDriver,
    drop_moves: bool,
}

impl aluminium_core::inspect::BackendTestDriver for PointerDriver {
    fn pump(&mut self, max: std::time::Duration) {
        self.inner.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<aluminium_core::inspect::WidgetSnapshot> {
        self.inner.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.inner.perform(id, action);
    }
}

impl aluminium_testkit::TestDriverExt for PointerDriver {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        self.inner.perform_window(window, action);
    }
    fn window(&self, window: WindowId) -> aluminium_testkit::WindowReadback {
        self.inner.window(window)
    }
    fn advance(&mut self, ms: u64) {
        self.inner.advance(ms);
    }
    fn input(&mut self, input: &Input) -> Result<(), String> {
        const ERROR: f32 = 0.000_004;
        match input.clone() {
            Input::PointerMove { .. } if self.drop_moves => Ok(()),
            Input::PointerMove {
                window,
                x,
                y,
                modifiers,
            } => self.inner.input(&Input::PointerMove {
                window,
                x: x - ERROR,
                y: y - ERROR,
                modifiers,
            }),
            // As GTK does: a Move at the press position, with the button
            // held, right after the Down.
            Input::PointerDown {
                window,
                x,
                y,
                press,
            } => {
                self.inner.input(&Input::PointerDown {
                    window,
                    x: x - ERROR,
                    y: y - ERROR,
                    press,
                })?;
                self.inner.input(&Input::PointerMove {
                    window,
                    x: x - ERROR,
                    y: y - ERROR,
                    modifiers: aluminium_core::Modifiers::NONE,
                })
            }
            Input::PointerCancel { .. } => aluminium_testkit::native::hooks::refuse_unified(input),
            other => self.inner.input(&other),
        }
    }
}

fn pointer_failure(drop_moves: bool) -> conformance::Failure {
    let scenario = scenarios()
        .into_iter()
        .find(|s| s.name == "pointer")
        .unwrap();
    let driver = PointerDriver {
        inner: HeadlessDriver::new(scenario.app()),
        drop_moves,
    };
    let error = run(&scenario, &mut DriverTarget::new(driver, scenario.app())).unwrap_err();
    conformance::Failure::of_error(&error)
}

/// Astra (round 2): pointer positions are compared with a 0.01 pt
/// tolerance, so GTK's float error passes and the failure names its first
/// real difference (the extra Move after a press, step 2); a backend that
/// drops a move must then fail differently from that, and match no
/// platform's entry, instead of hiding behind it. (GTK no longer has the
/// extra Move since WS-6 Phase D, so Linux lists no pointer entry; when a
/// list has one, a GTK-like failure must match it.)
#[test]
fn the_pointer_entry_accepts_float_error_but_not_a_dropped_move() {
    let linux = conformance::expected_failures("linux").unwrap();
    let gtk_like = pointer_failure(false);
    if let Some(entry) = linux.entries.get("pointer") {
        assert!(gtk_like.matches(entry), "{gtk_like:?} vs {entry:?}");
    }
    let dropped = pointer_failure(true);
    assert_ne!(
        dropped, gtk_like,
        "a dropped move fails differently from float error and an extra Move"
    );
    for platform in PLATFORMS {
        if let Some(entry) = conformance::expected_failures(platform)
            .unwrap()
            .entries
            .get("pointer")
        {
            assert!(
                !dropped.matches(entry),
                "a dropped move matches {platform}'s entry: {dropped:?}"
            );
        }
    }
    assert_eq!(
        conformance::pointer_coordinate(49.999_996_f32),
        "50",
        "within the tolerance"
    );
    assert_eq!(conformance::pointer_coordinate(49.98_f64), "49.98");
}

/// The toolbar scenario's search step on a backend that does not declare
/// `toolbars` (Win32, the composed toolbar) types into the composed search
/// field through the normal text path, not the native-toolbar driver
/// method, and the app sees the search; through a driver too.
#[test]
fn a_composed_toolbar_search_is_typed_into_as_text() {
    let toolbar = scenarios()
        .into_iter()
        .find(|s| s.name == "toolbar")
        .expect("the toolbar scenario");
    let mut caps = toolbar.reference_capabilities();
    caps.toolbars = false;
    let app = toolbar.clone();
    let search = Scenario::new("composed-search", move || app.app())
        .type_in_toolbar_search("Search", "abc")
        .expect_shown("toolbar search abc");
    let mut target = HeadlessTarget::with_capabilities(search.app(), caps);
    run(&search, &mut target).unwrap_or_else(|e| panic!("{e}"));
    let driver = HeadlessDriver::with_capabilities(search.app(), caps);
    let mut target = DriverTarget::new(driver, search.app());
    run(&search, &mut target).unwrap_or_else(|e| panic!("{e}"));
    // With native toolbars the step stays the native item's.
    let mut target = HeadlessTarget::for_scenario(&toolbar);
    run(&toolbar, &mut target).unwrap_or_else(|e| panic!("{e}"));
}

/// A plain `cargo test` never takes over the screen of whoever runs it.
#[test]
fn a_native_run_has_to_be_asked_for() {
    use aluminium_testkit::native::asked_for;
    assert_eq!(asked_for(None), Ok(false));
    assert_eq!(asked_for(Some("headless")), Ok(false));
    assert_eq!(asked_for(Some("native")), Ok(true));
    assert!(asked_for(Some("nativ")).is_err());
}

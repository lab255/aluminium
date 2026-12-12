//! The conformance scenarios on the headless targets: they pass, every
//! target agrees after every step, and the expected-failure lists are
//! well formed. The native run itself is `tests/conformance.rs`.

use aluminium_core::inspect::NativeAction;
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
    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let (a, b) = (self.a.read_field(id, field)?, self.b.read_field(id, field)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!("targets disagree on {id} {field}: {a:?} and {b:?}"))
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
        run(scenario, &mut HeadlessTarget::new(scenario.app()))
            .map(drop)
            .map_err(|e| e.to_string())
    });
}

/// The recorder (whose log the coverage test reads) models every input
/// exactly as the headless reference does. It has no accessibility dump,
/// so the accessibility steps are left out here; they read state and
/// change nothing.
#[test]
fn recorder_agrees_with_headless_after_every_step() {
    each(|scenario| {
        let mut without_a11y = scenario.clone();
        without_a11y
            .steps
            .retain(|step| !matches!(step, Step::A11y { .. }));
        let mut both = Lockstep {
            a: HeadlessTarget::new(scenario.app()),
            b: RecordingTarget::new(scenario.app()),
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
        let mut driver = DriverTarget::new(HeadlessDriver::new(scenario.app()), scenario.app());
        let via_driver = comparable(run(scenario, &mut driver).map_err(|e| e.to_string())?);
        let via_headless = comparable(
            run(scenario, &mut HeadlessTarget::new(scenario.app())).map_err(|e| e.to_string())?,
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
        let report =
            run(scenario, &mut HeadlessTarget::new(scenario.app())).map_err(|e| e.to_string())?;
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
}

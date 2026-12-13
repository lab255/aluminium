//! Golden snapshots and cross-target checks for every Rust example.
//!
//! Re-bless after an intended change with
//! `ALUMINIUM_BLESS=1 cargo test -p aluminium-testkit --test examples`,
//! then review the snapshot diff.

use aluminium_core::inspect::NativeAction;
use aluminium_core::{WidgetId, WindowId};
use aluminium_testkit::examples::{bespoke_scenario, scenario, Example, ALL};
use aluminium_testkit::{
    check_golden, run, DriverTarget, HeadlessDriver, HeadlessTarget, Input, RecordingTarget,
    Scenario, ScenarioTarget, Tree, WindowAction,
};

fn scenario_for(example: &Example) -> Scenario {
    scenario(*example)
}

/// Check every example, then fail once with all mismatches, so one run
/// reports (or blesses) everything.
fn for_each_example(check: impl Fn(&Example) -> Result<(), String>) {
    let failures: Vec<String> = ALL.iter().filter_map(|e| check(e).err()).collect();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Examples with a hand-written scenario: the design review's eight, plus
/// WS-2A's `theme-rs`. Any other example is picked up automatically with
/// the default scenario; it only needs its golden files blessed (see
/// docs/TESTING.md).
const REVIEWED_EXAMPLES: [&str; 9] = [
    "calc-rs",
    "colors-rs",
    "counter-rs",
    "crud-rs",
    "gallery-rs",
    "temperature-rs",
    "theme-rs",
    "tictactoe-rs",
    "todo-rs",
];

#[test]
fn every_example_on_disk_is_compiled_in() {
    let mut on_disk: Vec<String> =
        std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with("-rs") || name.starts_with("showcase-"))
            .collect();
    on_disk.sort();
    let compiled: Vec<&str> = ALL.iter().map(|e| e.name).collect();
    assert_eq!(compiled, on_disk);
}

#[test]
fn the_reviewed_examples_have_bespoke_scenarios() {
    for name in REVIEWED_EXAMPLES {
        let example = ALL
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("example {name} is missing"));
        assert!(
            bespoke_scenario(*example).is_some(),
            "{name} lost its scenario"
        );
    }
}

#[test]
fn example_scenarios_pass_and_match_snapshots() {
    for_each_example(|example| {
        let scenario = scenario_for(example);
        let report =
            run(&scenario, &mut HeadlessTarget::new(scenario.app())).map_err(|e| e.to_string())?;
        let mut text = String::new();
        for (name, tree) in report.snapshots {
            text.push_str(&format!("## {name}\n{tree}\n"));
        }
        check_golden(&format!("{}.scenario.txt", example.short_name()), &text)
    });
}

/// `log` spelt the same on every host. A role item's shortcut (Quit,
/// Undo, …) is the platform's default and differs by design, so it is
/// written `<role default>`; the app's own shortcuts are kept, with the
/// primary modifier spelt as on macOS.
fn host_independent(log: &str) -> String {
    primary_as_on_macos(&role_shortcuts_elided(log))
}

/// `log` with the shortcut of every menu item that has a role replaced by
/// `<role default>`.
fn role_shortcuts_elided(log: &str) -> String {
    const SHORTCUT: &str = "shortcut: ";
    const ENABLED: &str = ", enabled: ";
    let mut out = String::with_capacity(log.len());
    let mut rest = log;
    while let Some(at) = rest.find(SHORTCUT) {
        let (head, tail) = rest.split_at(at + SHORTCUT.len());
        out.push_str(head);
        let value_end = tail.find(ENABLED).unwrap_or(tail.len());
        let item_end = tail.find("action: ").unwrap_or(tail.len());
        if tail[..item_end].contains("role: Some(") {
            out.push_str("<role default>");
        } else {
            out.push_str(&tail[..value_end]);
        }
        rest = &tail[value_end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn role_shortcuts_are_elided() {
    let log = "Item { title: \"Quit\", shortcut: Some(Shortcut { key: Character('q'), modifiers: Modifiers(8) }), enabled: true, role: Some(Quit), action: false }, \
               Item { title: \"New\", shortcut: Some(Shortcut { key: Character('n'), modifiers: Modifiers(8) }), enabled: true, role: None, action: true }";
    let expected = "Item { title: \"Quit\", shortcut: <role default>, enabled: true, role: Some(Quit), action: false }, \
               Item { title: \"New\", shortcut: Some(Shortcut { key: Character('n'), modifiers: Modifiers(8) }), enabled: true, role: None, action: true }";
    assert_eq!(role_shortcuts_elided(log), expected);
}

/// `log` with every `Modifiers(n)` spelt as on macOS, so one golden
/// serves every host: `Modifiers::PRIMARY` resolves at compile time to
/// Command (`META`) on macOS and to `CONTROL` elsewhere, so off macOS the
/// two flags are swapped back.
fn primary_as_on_macos(log: &str) -> String {
    if cfg!(target_os = "macos") {
        return log.to_owned();
    }
    const CONTROL: u8 = 1 << 1;
    const META: u8 = 1 << 3;
    let mut out = String::with_capacity(log.len());
    let mut rest = log;
    while let Some(at) = rest.find("Modifiers(") {
        let (head, tail) = rest.split_at(at + "Modifiers(".len());
        out.push_str(head);
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        match tail[..digits].parse::<u8>() {
            Ok(bits) => {
                let swapped = (bits & !(CONTROL | META))
                    | if bits & CONTROL != 0 { META } else { 0 }
                    | if bits & META != 0 { CONTROL } else { 0 };
                out.push_str(&swapped.to_string());
            }
            Err(_) => out.push_str(&tail[..digits]),
        }
        rest = &tail[digits..];
    }
    out.push_str(rest);
    out
}

#[test]
fn primary_is_spelt_as_on_macos() {
    let log = "a Modifiers(2) b Modifiers(3) c Modifiers(8) d Modifiers(0)";
    let expected = if cfg!(target_os = "macos") {
        log
    } else {
        "a Modifiers(8) b Modifiers(9) c Modifiers(2) d Modifiers(0)"
    };
    assert_eq!(primary_as_on_macos(log), expected);
}

#[test]
fn mutation_streams_match_goldens() {
    for_each_example(|example| {
        let scenario = scenario_for(example);
        let mut recorder = RecordingTarget::new(scenario.app());
        run(&scenario, &mut recorder).map_err(|e| e.to_string())?;
        let log = format!(
            "# Mutation stream of {}: init, then its scenario.\n{}",
            example.name,
            host_independent(recorder.log())
        );
        check_golden(&mutations_golden(example, HOST), &log)
    });
}

/// Examples whose mutation stream depends on the host: a standard menu
/// bar's shortcuts come from `MenuRole::shortcut` and `Modifiers::PRIMARY`,
/// which differ on Apple platforms (Command and Command-Q there, Control
/// and no Quit shortcut elsewhere). Each has a golden per host family.
const HOST_DEPENDENT_STREAMS: [&str; 1] = ["gallery-rs"];

/// The host family, as `MenuRole::shortcut` decides it.
const HOST: &str = if cfg!(any(target_os = "macos", target_os = "ios")) {
    "apple"
} else {
    "other"
};

fn mutations_golden(example: &Example, host: &str) -> String {
    if HOST_DEPENDENT_STREAMS.contains(&example.name) {
        format!("{}.mutations.{host}.txt", example.short_name())
    } else {
        format!("{}.mutations.txt", example.short_name())
    }
}

/// A host-dependent stream's goldens differ only in the menu bar, so a
/// change blessed on one host and not the other fails on every host.
#[test]
fn host_dependent_goldens_differ_only_in_the_menu_bar() {
    let snapshots = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    for example in ALL
        .iter()
        .filter(|e| HOST_DEPENDENT_STREAMS.contains(&e.name))
    {
        let read = |host| {
            let path = snapshots.join(mutations_golden(example, host));
            std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
                .lines()
                .filter(|line| !line.starts_with("SetMenuBar "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(read("apple"), read("other"), "{}", example.name);
    }
}

/// Layout at the window's minimum size, its default size, and a large
/// size. Each size is a fresh app resized once from its default, so the
/// snapshots do not depend on each other.
#[test]
fn layout_snapshots_at_three_window_sizes() {
    for_each_example(|example| {
        let spec = &example.app().windows[0];
        let sizes = [
            ("minimum", spec.min_width, spec.min_height),
            ("default", spec.width, spec.height),
            ("large", 1280.0, 900.0),
        ];
        let mut text = String::new();
        for (name, width, height) in sizes {
            let mut target = HeadlessTarget::new(example.app());
            target.window_action(WindowId(1), &WindowAction::Resize { width, height })?;
            text.push_str(&format!(
                "## {name} {width}x{height}\n{}\n",
                target.tree().render()
            ));
        }
        check_golden(&format!("{}.layout.txt", example.short_name()), &text)
    });
}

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
}

/// The recorder's mirror must never drift from the headless reference.
#[test]
fn recorder_agrees_with_headless_after_every_step() {
    for_each_example(|example| {
        let scenario = scenario_for(example);
        let mut both = Lockstep {
            a: HeadlessTarget::new(scenario.app()),
            b: RecordingTarget::new(scenario.app()),
        };
        both.agree("init")?;
        run(&scenario, &mut both)
            .map(drop)
            .map_err(|e| e.to_string())
    });
}

/// The generic driver runner, over the loopback driver, produces exactly
/// what the headless runner produces.
#[test]
fn driver_runner_matches_headless_runner() {
    for_each_example(|example| {
        let scenario = scenario_for(example);
        // The public default settle: actions must not move either clock.
        let mut driver = DriverTarget::new(HeadlessDriver::new(scenario.app()), scenario.app());
        let via_driver = run(&scenario, &mut driver).map_err(|e| e.to_string())?;
        let via_headless =
            run(&scenario, &mut HeadlessTarget::new(scenario.app())).map_err(|e| e.to_string())?;
        if via_driver == via_headless {
            Ok(())
        } else {
            Err(format!(
                "{}: driver and headless snapshots differ",
                example.name
            ))
        }
    });
}

/// The examples' free-running clocks are frozen unless a test asks
/// otherwise, so a replay cannot depend on when an example's clock first
/// ticks (a native replay runs wall-clock time, its shadow virtual time).
/// The timer still starts; only its callback is inert. No example has a
/// clock since the gallery was rebuilt (WS-11 C1), so this drives the
/// examples' `interval` (the shim's) from a window of its own.
#[test]
fn example_clocks_are_frozen_by_default() {
    use aluminium_core::{signal, App, Text, Window};
    use aluminium_testkit::examples::shim::interval;
    let ticks = |ui: &aluminium_core::headless::HeadlessUi| {
        ui.widgets
            .values()
            .map(|w| w.text.clone())
            .find(|t| t.starts_with("ticks: "))
            .expect("the clock is shown")
    };
    let app = || {
        App::new().window(Window::new("Clock", || {
            let count = signal(0u32);
            interval(1_000, move || count.update(|c| *c += 1)).detach();
            Text::dynamic(move || format!("ticks: {}", count.get())).into()
        }))
    };

    let mut frozen = aluminium_core::headless::HeadlessUi::new(app());
    frozen.advance_timers(2_500);
    assert_eq!(ticks(&frozen), "ticks: 0");

    aluminium_testkit::examples::unfreeze_timers();
    let mut running = aluminium_core::headless::HeadlessUi::new(app());
    aluminium_testkit::examples::freeze_timers();
    running.advance_timers(2_500);
    assert_ne!(ticks(&running), "ticks: 0");
}

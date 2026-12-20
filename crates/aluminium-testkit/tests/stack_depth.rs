//! The deepest scenes build and mount on a 1 MB stack (wave 6 S1).
//!
//! Windows gives a program's main thread 1 MB of stack, and a debug build's
//! frames are large: in wave 5 one more `StateStyle` in `ComponentStyle`
//! overflowed it while building a `ThemeScope` in a `Page` (PR #102).
//! Building a view must stay well inside that on every platform, so this
//! test builds and mounts, headless, each on a thread of its own with a
//! fixed [`STACK`]:
//!
//! * every polish case (`tests/polish_native.rs`: each reference scene,
//!   clean and with each seeded fault) under each of the three presets,
//!   read back through the `HeadlessDriver` and checked as that runner
//!   checks it;
//! * every visual scene of every example (`tests/visual/scenes`): each
//!   example's first window, the gallery's pages, showcase-notes' main
//!   window and its states, showcase-settings and theme-rs.
//!
//! A thread that runs out of stack aborts the whole test program ("thread
//! '…' has overflowed its stack"), naming the scene in the thread's name.
//! A scene passes only when every step passed, so it reached the state its
//! steps drive it to: a step that fails early (a page never selected) would
//! leave the deep view unbuilt and its stack unmeasured. A failed step or a
//! panic on the scene's thread fails the test. CI runs it in the debug build on macOS, Linux and
//! Windows (`cargo test --workspace`).
//!
//! `ALUMINIUM_STACK_KB` runs the threads with another size, to measure how
//! much a scene needs (the smallest size that passes), and
//! `ALUMINIUM_STACK_SCENES` picks scenes by a substring of their thread
//! names (`polish metrics+OffPlatformMetric (windows)`, `scene gallery.forms`):
//!
//! ```sh
//! cargo test -p aluminium-testkit --test stack_depth
//! ALUMINIUM_STACK_KB=256 ALUMINIUM_STACK_SCENES=gallery cargo test -p aluminium-testkit --test stack_depth
//! ```

use aluminium_core::View;
use aluminium_testkit::polish::{self, native, scenes, scenes::Fault, MountOptions, Preset};
use aluminium_testkit::visual;
use aluminium_testkit::{run, DriverTarget, HeadlessDriver};
use std::rc::Rc;

/// The stack every scene is built on: Windows' main thread.
const STACK: usize = 1024 * 1024;

fn stack() -> usize {
    std::env::var("ALUMINIUM_STACK_KB")
        .ok()
        .and_then(|kb| kb.parse::<usize>().ok())
        .map_or(STACK, |kb| kb * 1024)
}

/// The polish reference scenes (`tests/polish_native.rs`' `SCENES`).
fn content(name: &str, fault: Fault) -> Box<dyn Fn() -> View> {
    match name {
        "settings" => Box::new(scenes::settings(fault)),
        "confirm" => Box::new(scenes::confirm(fault)),
        "stack" => Box::new(scenes::stack(fault)),
        "grouped" => Box::new(scenes::grouped(fault)),
        "content_stacked" => Box::new(scenes::content_stacked(fault)),
        "content_grouped" => Box::new(scenes::content_grouped(fault)),
        "content_columns" => Box::new(scenes::content_columns(fault)),
        "metrics" => Box::new(scenes::metrics(fault)),
        other => panic!("no scene {other}"),
    }
}

/// Every polish case: each clean scene, then each seeded fault on its
/// scene (`tests/polish_native.rs`' `cases`). `metrics+OffPlatformMetric`
/// is the case that overflowed in PR #102.
const POLISH_CASES: [(&str, Fault); 14] = [
    ("settings", Fault::None),
    ("confirm", Fault::None),
    ("stack", Fault::None),
    ("grouped", Fault::None),
    ("content_stacked", Fault::None),
    ("content_grouped", Fault::None),
    ("content_columns", Fault::None),
    ("metrics", Fault::None),
    ("settings", Fault::MisalignedLabel),
    ("settings", Fault::OffScaleGap(7)),
    ("settings", Fault::OffScaleHorizontalGap),
    ("content_stacked", Fault::StackedControlOffset),
    ("settings", Fault::MisalignedBaseline),
    ("metrics", Fault::OffPlatformMetric),
];

/// Run `body` on a thread named `name` with [`stack`] bytes of stack.
/// An overflow aborts the program; a panic is returned as an error.
fn on_small_stack(
    name: String,
    body: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let thread = std::thread::Builder::new()
        .name(name)
        .stack_size(stack())
        .spawn(body)
        .expect("spawn a scene thread");
    match thread.join() {
        Ok(result) => result,
        Err(panic) => Err(panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "panicked".into())),
    }
}

fn filter() -> Option<String> {
    std::env::var("ALUMINIUM_STACK_SCENES")
        .ok()
        .filter(|f| !f.is_empty())
}

fn wanted(name: &str) -> bool {
    filter().is_none_or(|f| name.contains(f.as_str()))
}

#[test]
fn polish_cases_mount_on_a_1mb_stack() {
    if std::env::var_os("ALUMINIUM_STACK_KB").is_none() {
        return; // MEASURE: run as a child only
    }
    let mut ran = 0;
    for preset in Preset::ALL {
        for (scene, fault) in POLISH_CASES {
            let name = match fault {
                Fault::None => format!("polish {scene} ({preset})"),
                fault => format!("polish {scene}+{fault:?} ({preset})"),
            };
            if !wanted(&name) {
                continue;
            }
            ran += 1;
            let result = on_small_stack(name.clone(), move || {
                let build = Rc::new(content(scene, fault));
                let options = MountOptions::new(preset, scenes::SIZE);
                let layout = native::mount_on_heuristic(
                    options,
                    move || build(),
                    |app| Ok(HeadlessDriver::new(app)),
                )?;
                // As tests/polish_native.rs checks it, so its assertions
                // run on the same stack too.
                let _ = polish::check_layout(&layout);
                let _ = polish::pixel_grid(&layout);
                Ok(())
            });
            // A polish case always mounts headless: a failure is a defect.
            if let Err(e) = result {
                panic!("{name}: {e}");
            }
        }
    }
    eprintln!("stack depth: {ran} polish cases on {} KB", stack() / 1024);
}

/// Run `scene` on a [`stack`]-sized thread: `Ok` only when every step
/// passed, so the scene reached the state its steps drive it to (a step
/// that fails early would leave the deep page unbuilt). A step's failure
/// and a panic on the thread are both errors.
fn scene_on_small_stack(scene: visual::scenes::Scene) -> Result<(), String> {
    let name = format!("scene {}", scene.name());
    on_small_stack(name, move || {
        let scenario = scene.scenario();
        let mut target = DriverTarget::new(HeadlessDriver::new(scenario.app()), scenario.app());
        run(&scenario, &mut target)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

#[test]
fn example_scenes_mount_on_a_1mb_stack() {
    if std::env::var_os("ALUMINIUM_STACK_KB").is_none() {
        return; // MEASURE: run as a child only
    }
    let all = visual::scenes::all().expect("the visual scene registry loads");
    let mut ran = 0;
    let mut failures = Vec::new();
    for scene in all {
        let name = format!("scene {}", scene.name());
        if !wanted(&name) {
            continue;
        }
        ran += 1;
        if let Err(e) = scene_on_small_stack(scene) {
            failures.push(format!("{name}: {e}"));
        }
    }
    assert!(ran > 0 || filter().is_some(), "no example scene ran");
    assert!(
        failures.is_empty(),
        "{} of {ran} example scenes did not reach their final state on {} KB:\n{}",
        failures.len(),
        stack() / 1024,
        failures.join("\n")
    );
    eprintln!("stack depth: {ran} example scenes on {} KB", stack() / 1024);
}

/// A scene whose step fails does not pass the guard: the page it was
/// meant to reach was never built, so its stack was never measured.
#[test]
fn a_scene_with_a_failing_step_fails_the_guard() {
    let parsed = visual::scenes::parse(
        "scene broken\n  focus label \"No such widget\"\n  expect-shown \"Count: 0\"\n",
    )
    .expect("the scene parses");
    let (state, steps) = parsed.into_iter().next().expect("one scene");
    let broken = visual::scenes::Scene {
        example: "counter-rs",
        state: Some(state),
        steps,
    };
    assert!(scene_on_small_stack(broken).is_err());
    // The same example with no steps reaches its (initial) state.
    let fine = visual::scenes::Scene {
        example: "counter-rs",
        state: None,
        steps: Vec::new(),
    };
    assert_eq!(scene_on_small_stack(fine), Ok(()));
}

/// A panic on a scene's thread is an error, not a pass.
#[test]
fn a_panic_on_the_scene_thread_fails_the_guard() {
    let result = on_small_stack("panics".into(), || panic!("on purpose"));
    assert_eq!(result, Err("on purpose".to_string()));
}

/// MEASURE (throwaway): bisect each group's smallest passing stack in child
/// processes, print it past libtest's capture, and keep the 1 MB verdict.
#[test]
fn zz_measure_and_guard() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().unwrap();
    let run = |test: &str, kb: usize, scenes: &str| -> bool {
        Command::new(&exe)
            .args(["--exact", test, "--test-threads=1", "-q"])
            .env("ALUMINIUM_STACK_KB", kb.to_string())
            .env("ALUMINIUM_STACK_SCENES", scenes)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    const P: &str = "polish_cases_mount_on_a_1mb_stack";
    const E: &str = "example_scenes_mount_on_a_1mb_stack";
    let groups = [
        (P, "polish "),
        (P, "polish metrics+OffPlatformMetric"),
        (E, "scene gallery"),
        (E, "scene gallery.kit"),
        (E, "scene showcase-notes"),
        (E, "scene showcase-settings"),
        (E, "scene theme"),
        (E, ""),
    ];
    let os = std::env::consts::OS;
    let mut report = String::new();
    let mut all_1mb = true;
    for (test, scenes) in groups {
        let at_1mb = run(test, 1024, scenes);
        all_1mb &= at_1mb;
        let (mut lo, mut hi) = (32usize, 4096usize);
        let line = if !run(test, hi, scenes) {
            format!("STACK-MEASURE {os} [{scenes}] fails even at {hi} KB; at 1024 KB: {at_1mb}\n")
        } else {
            while hi - lo > 32 {
                let mid = (lo + hi) / 2 / 32 * 32;
                if run(test, mid, scenes) {
                    hi = mid
                } else {
                    lo = mid
                }
            }
            format!("STACK-MEASURE {os} [{scenes}] passes at {hi} KB, fails at {lo} KB; at 1024 KB: {at_1mb}\n")
        };
        let _ = std::io::stderr().write_all(line.as_bytes());
        report += &line;
    }
    assert!(all_1mb, "a scene overflowed a 1 MB stack:\n{report}");
}

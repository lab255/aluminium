//! Visual snapshots (`DESIGN_SYSTEM.md` §9.2, `docs/TESTING.md`).
//!
//! Each scene runs in a child process of this binary (AppKit and GTK need
//! the main thread, and a crash must fail only its scene), on the native
//! backend through `DriverTarget`, ending in a `Step::Capture`. The parent
//! compares every capture with `tests/visual/baselines/<runner image>/`,
//! layout first, and writes an HTML report.
//!
//! ```sh
//! ALUMINIUM_VISUAL=native cargo test -p aluminium-testkit --test visual
//! ALUMINIUM_VISUAL=native ALUMINIUM_BLESS=1 ALUMINIUM_RUNNER_IMAGE=macos-15-arm64 \
//!     cargo test -p aluminium-testkit --test visual      # write baselines
//! ALUMINIUM_VISUAL=native cargo test -p aluminium-testkit --test visual -- --tune
//! ```
//!
//! | Variable | Meaning |
//! |---|---|
//! | `ALUMINIUM_VISUAL` | `native` (needs a display), `headless` (the default: layouts only, compared with `baselines/headless-<os>/`) or `off` |
//! | `ALUMINIUM_RUNNER_IMAGE` | the native baseline directory's name (CI: the pinned image) |
//! | `ALUMINIUM_VISUAL_REPORT` | where the report goes (default `target/visual-report`) |
//! | `ALUMINIUM_VISUAL_GATE` | `1`: exit 1 when a scene differs or has no baseline, or no scene was compared with one; `0`: report differences only. Unset, headless runs gate and native ones do not |
//! | `ALUMINIUM_VISUAL_REVISION` | the commit captured, recorded in the report's `manifest.txt` for `tests/visual/bless-headless.sh` (CI sets it) |
//! | `ALUMINIUM_BLESS` | `1`: write every capture as the new baseline (and, in a full headless run, delete the baselines of no scene) |
//! | `ALUMINIUM_VISUAL_SCALE` | a backing scale (`2`) every scene's window is moved to before its steps: a report-only run into `<image>@<scale>x` with no baselines, for the scale review (a 1x display renders 1x pixels on macOS) |
//!
//! Arguments filter scenes by substring; `--list` lists them; `--repeat N`
//! captures them N times and fails unless every run's layouts are
//! identical to the first's and, natively, its pixels within the
//! tolerance (it lists the ones that are not bit-identical); `--tune` runs
//! the tolerance calibration (an unchanged scene captured ten times must
//! pass against its first capture; a one-point padding change must fail on
//! both layout and pixels).

use aluminium_core::Appearance;
use aluminium_testkit::polish::scenes::{self, Fault};
use aluminium_testkit::visual::{self, Capture, Image, Outcome, Tolerance};
use aluminium_testkit::{
    run, DriverTarget, HeadlessDriver, Scenario, ScenarioTarget, TestDriverExt,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

const CHILD_VAR: &str = "ALUMINIUM_VISUAL_CHILD";
const OUT_VAR: &str = "ALUMINIUM_VISUAL_OUT";
const CHILD_TIMEOUT: Duration = Duration::from_secs(90);
/// How the reason starts for a scene that took all of that.
const HUNG: &str = "hung";
/// How long a native window gets to settle after each step.
const NATIVE_SETTLE: Duration = Duration::from_millis(250);
/// Repeat runs in `--tune`.
const TUNE_RUNS: usize = 10;

fn main() {
    std::process::exit(match std::env::var(CHILD_VAR) {
        Ok(scene) => child(&scene),
        Err(_) => parent(),
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Native,
    Headless,
    Off,
}

fn mode() -> Mode {
    match std::env::var("ALUMINIUM_VISUAL").as_deref() {
        Ok("native") => Mode::Native,
        Ok("off") => Mode::Off,
        _ => Mode::Headless,
    }
}

/// A scene: what to build, and in which appearance.
struct SceneSpec {
    name: String,
    build: Rc<dyn Fn() -> Scenario>,
    appearance: Appearance,
    /// Why a native run on this platform skips it (`headless-only "why"
    /// <platform>…`), if it does.
    headless_only: Option<String>,
}

fn spec(name: impl Into<String>, build: fn() -> Scenario, appearance: Appearance) -> SceneSpec {
    SceneSpec {
        name: name.into(),
        build: Rc::new(build),
        appearance,
        headless_only: None,
    }
}

fn settings() -> Scenario {
    settings_with(Fault::None)
}

fn settings_padded() -> Scenario {
    settings_with(Fault::OnePointPadding)
}

fn settings_with(fault: Fault) -> Scenario {
    let (w, h) = scenes::SIZE;
    Scenario::new("settings", move || {
        aluminium_core::App::new()
            .window(aluminium_core::Window::new("Settings", scenes::settings(fault)).size(w, h))
    })
}

/// Every scene: each example's scenes from the registry
/// (`visual::scenes`: every example's initial window, and the named
/// states in `tests/visual/scenes/<example>.scenes`) in light and dark,
/// and the polish settings scene in light. Each is captured at the
/// runner's own backing scale (recorded in the PNG): a simulated
/// `Step::Scale` relays out the core but cannot make a 1x display render
/// 2x pixels, so scale variants would only duplicate the 1x captures
/// (2x and 1.5x are deferred to wave 5). An error: the registry is
/// malformed.
fn scenes() -> Result<Vec<SceneSpec>, String> {
    let mut all = Vec::new();
    for scene in visual::scenes::all()? {
        let scene = Rc::new(scene);
        for (suffix, appearance) in [("light", Appearance::Light), ("dark", Appearance::Dark)] {
            let scene = scene.clone();
            all.push(SceneSpec {
                name: format!("{}.{suffix}", scene.name()),
                headless_only: aluminium_testkit::conformance::current_platform()
                    .and_then(|p| scene.headless_only(p))
                    .map(str::to_string),
                build: Rc::new(move || scene.scenario()),
                appearance,
            });
        }
    }
    all.push(spec("settings.light", settings, Appearance::Light));
    Ok(all)
}

/// The calibration scenes, run only by `--tune`.
fn tune_scenes() -> Vec<SceneSpec> {
    vec![
        spec("tune.settings", settings, Appearance::Light),
        spec("tune.settings-padded", settings_padded, Appearance::Light),
    ]
}

/// Astra's probe (round 2): a label shown only under reduced motion,
/// which a native capture holds (`steady_for_capture`) and this probe's
/// shadow does not (`run_native` takes it back to the default). The layout recorded must come from the native tree,
/// so it has the label.
fn reduced_motion_probe() -> Scenario {
    use aluminium_core::prelude::*;
    Scenario::new("probe", || {
        App::new().window(
            Window::new("Probe", || {
                let environment = use_environment();
                Column::new()
                    .padding(16.0)
                    .child(Text::new("Always"))
                    .child(show(
                        move || environment().reduce_motion,
                        || Text::new("Dyn").into(),
                    ))
                    .into()
            })
            .size(320.0, 200.0),
        )
    })
}

const PROBE: &str = "probe.reduced-motion";

/// Run [`reduced_motion_probe`] natively and check its layout lists the
/// native-only label, and that its header records the accent the backend
/// resolved where the backend can tell (AppKit and Win32; GTK's theme
/// gives no accent).
fn native_tree_probe(actual: &Path) -> Result<(), String> {
    let dir = actual.join("probe");
    spawn(PROBE, &dir)?;
    let capture = read_capture(&dir, PROBE).ok_or("the child wrote nothing")?;
    if !capture.layout.contains("\"Dyn\"") {
        return Err(format!(
            "the layout lacks the label only the native side has:\n{}",
            capture.layout
        ));
    }
    let resolves_accent = cfg!(any(target_os = "macos", target_os = "windows"));
    if resolves_accent && !capture.layout.starts_with("platform accent #") {
        return Err(format!(
            "the header does not record the resolved accent:\n{}",
            capture.layout
        ));
    }
    Ok(())
}

fn find(name: &str) -> Result<Option<SceneSpec>, String> {
    Ok(scenes()?
        .into_iter()
        .chain(tune_scenes())
        .chain([spec(PROBE, reduced_motion_probe, Appearance::Light)])
        .find(|s| s.name == name))
}

/// The scenario a scene runs: its steps, then the capture.
fn scenario(spec: &SceneSpec) -> Scenario {
    let mut s = (spec.build)();
    s.name = spec.name.clone();
    s.capture(spec.name.clone())
}

/// Run a scene on `target`: the requested appearance (and the
/// [`variant_scale`]) first, then the scene, so that whatever its steps
/// open is drawn in that appearance, as for a user whose system is dark.
/// (AppKit keeps the picture of a context menu from its opening: switched
/// afterwards, the dark scene had a light menu.) The switch is a scenario
/// of its own, so a step keeps its number in both appearances and at
/// every scale, which the expected-failure lists name.
#[allow(clippy::result_large_err)] // as `run`, whose result it returns
fn run_scene(
    spec: &SceneSpec,
    scenario: &Scenario,
    target: &mut impl ScenarioTarget,
) -> Result<aluminium_testkit::Report, aluminium_testkit::ScenarioError> {
    let scale = variant_scale().ok().flatten();
    if spec.appearance != Appearance::Light || scale.is_some() {
        let mut switch = (spec.build)();
        switch.name = spec.name.clone();
        switch.steps.clear();
        if spec.appearance != Appearance::Light {
            switch = switch.system_appearance(spec.appearance);
        }
        if let Some(scale) = scale {
            switch = switch.scale(scale);
        }
        run(&switch, target)?;
    }
    run(scenario, target)
}

/// `ALUMINIUM_VISUAL_SCALE`: the backing scale of a scale-review run, or
/// `None` for the gated run at the display's own scale.
fn variant_scale() -> Result<Option<f32>, String> {
    match std::env::var("ALUMINIUM_VISUAL_SCALE") {
        Err(_) => Ok(None),
        Ok(text) if text.trim().is_empty() => Ok(None),
        Ok(text) => match text.trim().parse::<f32>() {
            Ok(scale) if (1.0..=4.0).contains(&scale) => Ok(Some(scale)),
            _ => Err(format!(
                "ALUMINIUM_VISUAL_SCALE={text:?}: use a backing scale from 1 to 4"
            )),
        },
    }
}

// ---- the child -------------------------------------------------------------

fn child(name: &str) -> i32 {
    let spec = match find(name) {
        Ok(Some(spec)) => spec,
        Ok(None) => {
            eprintln!("no scene {name}");
            return 2;
        }
        Err(e) => {
            eprintln!("visual scenes: {e}");
            return 2;
        }
    };
    let out = PathBuf::from(std::env::var(OUT_VAR).unwrap_or_else(|_| ".".into()));
    let scenario = scenario(&spec);
    // A step's failure is recorded for the parent, which checks it against
    // the platform's expected-failure list.
    let record = |e: aluminium_testkit::ScenarioError| {
        let _ = std::fs::create_dir_all(&out);
        let _ = std::fs::write(
            out.join(format!("{name}.failure.txt")),
            visual::failure_record(&e),
        );
        e.to_string()
    };
    let report = match mode() {
        Mode::Native => run_native(&spec, &scenario).and_then(|r| r.map_err(record)),
        _ => {
            let driver = HeadlessDriver::for_scenario(&scenario);
            scenario
                .check_capabilities(driver.capabilities())
                .and_then(|()| {
                    let mut target = DriverTarget::new(driver, scenario.app());
                    run_scene(&spec, &scenario, &mut target).map_err(record)
                })
        }
    };
    match report {
        Ok(report) => {
            for capture in &report.captures {
                if let Err(e) = write_capture(&out, capture) {
                    eprintln!("{e}");
                    return 1;
                }
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// The run's report, or its step failure; `Err` when the driver cannot
/// start.
type NativeRun =
    Result<Result<aluminium_testkit::Report, aluminium_testkit::ScenarioError>, String>;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn run_native(spec: &SceneSpec, scenario: &Scenario) -> NativeRun {
    // Production metrics (the platform's text measurer and measured
    // control metrics), as a user sees the app. Its frames are not the
    // headless reference's, so nothing is compared with the shadow: the
    // layout recorded is the native one.
    // Deterministic (DESIGN_SYSTEM.md §9.2): reduced motion and the core's
    // timers held, the accent pinned or recorded. Opaque materials come
    // from the child's environment (`spawn`).
    let (driver, accent) = aluminium_testkit::native::launch_for_capture(scenario.app())?;
    scenario.check_capabilities(driver.capabilities())?;
    let mut target = DriverTarget::uncompared(driver, scenario.app());
    target.settle = NATIVE_SETTLE;
    if scenario.name == PROBE {
        // The shadow is held at reduced motion too, so it would show the
        // probe's label as well. Take it back to the default environment:
        // the label is then the native side's alone, and only a layout
        // built from the native tree has it.
        target.check_ids = false;
        target
            .shadow
            .ui
            .set_environment(aluminium_core::Environment::default());
    }
    let result = run_scene(spec, scenario, &mut target);
    drop(target);
    Ok(result.map(|mut report| {
        for capture in &mut report.captures {
            capture.layout = format!("{accent}\n{}", capture.layout);
        }
        report
    }))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn run_native(_: &SceneSpec, _: &Scenario) -> NativeRun {
    Err("this platform has no native backend".into())
}

fn write_capture(dir: &Path, capture: &Capture) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(
        dir.join(format!("{}.layout.txt", capture.name)),
        &capture.layout,
    )
    .map_err(|e| e.to_string())?;
    match &capture.image {
        Some(image) => image.save(&dir.join(format!("{}.png", capture.name)))?,
        None => std::fs::write(
            dir.join(format!("{}.no-image.txt", capture.name)),
            capture.no_image.clone().unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?,
    }
    Ok(())
}

fn read_capture(dir: &Path, name: &str) -> Option<Capture> {
    let layout = std::fs::read_to_string(dir.join(format!("{name}.layout.txt"))).ok()?;
    let image = Image::load(&dir.join(format!("{name}.png"))).ok();
    let no_image = std::fs::read_to_string(dir.join(format!("{name}.no-image.txt"))).ok();
    Some(Capture {
        name: name.to_string(),
        layout,
        image,
        no_image,
    })
}

/// Run one scene in a child process, writing its capture into `out`.
fn spawn(name: &str, out: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .env(CHILD_VAR, name)
        .env(OUT_VAR, out)
        // Materials are drawn as their opaque fallback (DESIGN_SYSTEM.md
        // §9.2): AppKit reads the flag; GTK and Win32 draw no material.
        .env("ALUMINIUM_TEST_OPAQUE_MATERIALS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => {
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    use std::io::Read;
                    let _ = pipe.read_to_string(&mut stderr);
                }
                return if status.success() {
                    Ok(())
                } else {
                    // The reason comes first and the tree after it; a crash
                    // says why at the end.
                    let lines: Vec<&str> = stderr.lines().collect();
                    let shown = if lines.len() > 20 {
                        let (head, tail) = (&lines[..10], &lines[lines.len() - 10..]);
                        [head, &["…"], tail].concat()
                    } else {
                        lines
                    };
                    // The run's log shows the first line alone.
                    let reason = shown.iter().find(|line| !line.starts_with("aluminium: "));
                    let reason: String = reason.unwrap_or(&"").chars().take(400).collect();
                    Err(format!(
                        "exited with {status}: {reason}\n{}",
                        shown.join("\n")
                    ))
                };
            }
            None if started.elapsed() > CHILD_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{HUNG} (killed after {}s)",
                    CHILD_TIMEOUT.as_secs()
                ));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

// ---- the parent ------------------------------------------------------------

/// Every output a run writes, relative to its directory and without the
/// extension: each scene's captures, the probe's, and each calibration
/// run's (what `visual::reset_output_dir` may delete from a directory
/// without the marker).
fn outputs(all: &[SceneSpec]) -> Vec<String> {
    let mut out: Vec<String> = all.iter().map(|s| s.name.clone()).collect();
    out.extend(all.iter().map(|s| format!("{}.failure", s.name)));
    out.push(format!("probe/{PROBE}"));
    for run in 0..TUNE_RUNS {
        out.extend(tune_scenes().iter().map(|s| format!("run{run}/{}", s.name)));
    }
    out
}

fn target_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

fn parent() -> i32 {
    let mut args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("--") || ["--list", "--tune", "--repeat"].contains(&a.as_str()))
        .collect();
    let repeat = match args.iter().position(|a| a == "--repeat") {
        None => None,
        Some(at) => match args.get(at + 1).and_then(|n| n.parse::<usize>().ok()) {
            Some(n) if n >= 2 => {
                args.drain(at..at + 2);
                Some(n)
            }
            _ => {
                eprintln!("visual snapshots: --repeat needs a number of runs, 2 or more");
                return 2;
            }
        },
    };
    let mode = mode();
    let gate = std::env::var("ALUMINIUM_VISUAL_GATE").ok();
    let gate = match visual::gates(mode == Mode::Headless, gate.as_deref()) {
        Ok(gate) => gate,
        Err(e) => {
            eprintln!("visual snapshots: {e}");
            return 2;
        }
    };
    let all = match scenes() {
        Ok(all) => all,
        Err(e) => {
            eprintln!("visual scenes: {e}");
            return 2;
        }
    };
    if args.iter().any(|a| a == "--list") {
        for s in all {
            println!("{}: test", s.name);
        }
        return 0;
    }
    if mode == Mode::Off {
        println!("visual snapshots: off (ALUMINIUM_VISUAL=off)");
        return 0;
    }
    // Headless layouts do not depend on the runner image, only on the
    // platform compiled for (the default metrics follow its layout table).
    let image = match mode {
        Mode::Headless => Ok(format!("headless-{}", std::env::consts::OS)),
        _ => visual::runner_image(),
    };
    let image = match image {
        Ok(image) => image,
        Err(e) => {
            eprintln!("visual snapshots: {e}");
            return 2;
        }
    };
    // A scale-review run: its own output directory and no baselines, so
    // every scene is `new`, and nothing is gated or blessed.
    let scale = match variant_scale() {
        Ok(scale) => scale,
        Err(e) => {
            eprintln!("visual snapshots: {e}");
            return 2;
        }
    };
    let (image, gate) = match scale {
        Some(scale) => (format!("{image}@{scale}x"), false),
        None => (image, gate),
    };
    if scale.is_some() && std::env::var_os("ALUMINIUM_BLESS").is_some() {
        eprintln!("visual snapshots: a scale-review run keeps no baselines (ALUMINIUM_BLESS)");
        return 2;
    }
    let actual = target_dir().join("visual").join(&image);
    if let Err(e) = visual::reset_output_dir(&actual, &outputs(&all)) {
        eprintln!("visual snapshots: {e}");
        return 2;
    }
    if args.iter().any(|a| a == "--tune") {
        return tune(&actual);
    }
    let every_name: Vec<String> = all.iter().map(|s| s.name.clone()).collect();
    let filters: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let chosen: Vec<SceneSpec> = all
        .into_iter()
        .filter(|s| filters.is_empty() || filters.iter().any(|f| s.name.contains(f.as_str())))
        .collect();
    if let Some(runs) = repeat {
        return repeated(&chosen, &actual, runs);
    }
    println!(
        "visual snapshots ({:?}) on {image}: {} scenes",
        mode,
        chosen.len()
    );
    let tolerance = Tolerance::default();
    let baselines = visual::baseline_dir(&image);
    let bless = std::env::var_os("ALUMINIUM_BLESS").is_some();
    let mut results = Vec::new();
    let mut errors = 0;
    // Natively, the scenes this platform cannot capture yet.
    let expected = match (mode, aluminium_testkit::conformance::current_platform()) {
        (Mode::Native, Some(platform)) => match visual::expected_failures(platform) {
            Ok(list) => list,
            Err(e) => {
                eprintln!("visual scenes: {e}");
                return 2;
            }
        },
        _ => Default::default(),
    };
    // Every platform's list, in every run: an entry must not outlive its
    // scene until that platform's native job next runs.
    let names = match visual::scenes::names() {
        Ok(names) => names,
        Err(e) => {
            eprintln!("visual scenes: {e}");
            return 2;
        }
    };
    for problem in visual::list_problems(&names) {
        println!("EXPECTED-FAILURE LIST: {problem}");
        errors += 1;
    }
    // A baseline nothing compares any more would look like coverage.
    if filters.is_empty() && scale.is_none() {
        for file in visual::orphans(&baselines, &every_name, mode == Mode::Native) {
            let path = baselines.join(&file);
            if bless {
                match std::fs::remove_file(&path) {
                    Ok(()) => println!("{file}: deleted, the baseline of no scene"),
                    Err(e) => {
                        println!("{file}: could not delete: {e}");
                        errors += 1;
                    }
                }
            } else {
                println!("{file}: ORPHAN BASELINE: {} is no scene's", path.display());
                errors += usize::from(gate);
            }
        }
    }
    if mode == Mode::Native {
        match native_tree_probe(&actual) {
            Ok(()) => println!("native tree probe: ok"),
            Err(e) => {
                println!("native tree probe: FAILED: {e}");
                errors += 1;
            }
        }
    }
    let mut hung = visual::HungInARow::default();
    let mut stopped: Option<String> = None;
    // Every requested scene gets a row: one that produced no capture is a
    // `NotCaptured` result, in the report like the others.
    for spec in &chosen {
        if let Some(why) = &stopped {
            let why = format!("not run: {why}");
            results.push(visual::SceneResult::not_captured(&spec.name, why));
            continue;
        }
        let entry = visual::listed(&expected, &spec.name);
        // A headless-only scene is not run natively, and says so: a row
        // of its own in the report, counted apart from the captures. An
        // expected-failure entry for it would never be checked.
        if let (Mode::Native, Some(why)) = (mode, &spec.headless_only) {
            if let Some(entry) = entry {
                println!(
                    "{}: EXPECTED-FAILURE LIST: a headless-only scene is never run natively; \
                     remove the entry ({entry})",
                    spec.name
                );
                errors += 1;
            }
            let result = visual::SceneResult::skipped(&spec.name, why);
            println!(
                "{}: {}: {}",
                spec.name,
                result.outcome.label(),
                result.outcome.detail()
            );
            results.push(result);
            continue;
        }
        let record = actual.join(format!("{}.failure.txt", spec.name));
        let _ = std::fs::remove_file(&record);
        let capture = match spawn(&spec.name, &actual) {
            Err(e) => Err(e),
            Ok(()) => read_capture(&actual, &spec.name)
                .ok_or_else(|| "the child wrote nothing".to_string()),
        };
        let hangs = matches!(&capture, Err(e) if e.starts_with(HUNG));
        stopped = hung.stops(&spec.name, hangs);
        let capture = match capture {
            Ok(capture) => capture,
            Err(e) => {
                let record = std::fs::read_to_string(&record).ok();
                let outcome = visual::uncaptured(entry, record.as_deref(), e);
                println!(
                    "{}: {}: {}",
                    spec.name,
                    outcome.label(),
                    first_line(&outcome.detail())
                );
                let mut result = visual::SceneResult::not_captured(&spec.name, outcome.detail());
                result.outcome = outcome;
                results.push(result);
                continue;
            }
        };
        if let Some(entry) = entry {
            let outcome = Outcome::UnexpectedPass(entry.to_string());
            println!("{}: {}: {}", spec.name, outcome.label(), outcome.detail());
            results.push(visual::SceneResult {
                capture,
                baseline: None,
                outcome,
            });
            continue;
        }
        // Natively every scene renders: a capture with no pixels is the
        // driver's capture failing, with its reason, never a scene to
        // compare (or one to blame on its baseline).
        if mode == Mode::Native && capture.image.is_none() {
            let why = format!(
                "no pixels: {}",
                capture
                    .no_image
                    .as_deref()
                    .unwrap_or("the driver gave no reason")
            );
            println!("{}: NOT CAPTURED: {why}", spec.name);
            results.push(visual::SceneResult {
                capture,
                baseline: None,
                outcome: Outcome::NotCaptured(why),
            });
            continue;
        }
        if bless {
            if let Err(e) = visual::bless(&capture, &baselines) {
                println!("{}: could not bless: {e}", spec.name);
                errors += 1;
            } else {
                println!("{}: blessed into {}", spec.name, baselines.display());
            }
            continue;
        }
        let result = visual::compare(capture, &baselines, &tolerance);
        println!(
            "{}: {} {}",
            spec.name,
            result.outcome.label(),
            first_line(&result.outcome.detail())
        );
        results.push(result);
    }
    if !bless {
        let dir = std::env::var_os("ALUMINIUM_VISUAL_REPORT")
            .map(PathBuf::from)
            .unwrap_or_else(|| target_dir().join("visual-report"));
        match visual::report::write(
            &dir,
            &format!("Visual snapshots: {image}"),
            &tolerance,
            &results,
        ) {
            Ok(path) => {
                println!("report: {}", path.display());
                let revision = std::env::var("ALUMINIUM_VISUAL_REVISION")
                    .ok()
                    .filter(|r| !r.trim().is_empty())
                    .unwrap_or_else(|| "unknown".into());
                let manifest = visual::manifest(revision.trim(), &every_name, &results);
                if let Err(e) = std::fs::write(dir.join(visual::MANIFEST), manifest) {
                    println!("could not write the report's manifest: {e}");
                    errors += 1;
                }
            }
            Err(e) => {
                println!("could not write the report: {e}");
                errors += 1;
            }
        }
    }
    let failed = results.iter().filter(|r| r.outcome.failed()).count();
    let broken = results.iter().filter(|r| r.outcome.broken()).count();
    let listed: Vec<&visual::SceneResult> = results
        .iter()
        .filter(|r| matches!(r.outcome, Outcome::ExpectedFailure { .. }))
        .collect();
    for (owner, _) in expected.by_owner() {
        let scenes: Vec<&str> = listed
            .iter()
            .map(|r| r.capture.name.as_str())
            .filter(|name| {
                visual::listed(&expected, name).is_some_and(|e| e.owners.iter().any(|o| o == owner))
            })
            .collect();
        if !scenes.is_empty() {
            println!("expected failures of {owner}: {}", scenes.join(", "));
        }
    }
    let expected = listed.len();
    let skipped = results
        .iter()
        .filter(|r| matches!(r.outcome, Outcome::Skipped(_)))
        .count();
    println!(
        "visual snapshots: {} scenes, {failed} failed, {broken} not captured or blank, \
         {expected} expected failures, {skipped} skipped as headless-only (differences {})",
        results.len(),
        if gate {
            "fail this run"
        } else {
            "are report-only: ALUMINIUM_VISUAL_GATE=1 fails on them"
        }
    );
    if let Some(why) = &stopped {
        println!("visual snapshots: STOPPED: {why}. The scenes after them did not run.");
        errors += 1;
    }
    let fails = visual::run_fails(&results, errors, bless, gate);
    let differs = |r: &visual::SceneResult| r.outcome.failed() || r.outcome == Outcome::New;
    if fails && mode == Mode::Headless && results.iter().any(differs) {
        println!(
            "If the change is meant, re-bless every platform's baselines and have the diff \
             approved: docs/TESTING.md, \"Re-blessing the headless baselines\"."
        );
    }
    i32::from(fails)
}

/// Capture `scenes` `runs` times; every run's layouts must be the first
/// run's, byte for byte, and natively its pixels within the tolerance of
/// the first run's ([`visual::repeated`]). Pixels that differ within the
/// tolerance are listed too: a steady capture is bit-identical, and noise
/// is fixed in the capture, not absorbed by the tolerance.
fn repeated(scenes: &[SceneSpec], actual: &Path, runs: usize) -> i32 {
    let names: Vec<String> = scenes.iter().map(|s| s.name.clone()).collect();
    let found = match visual::repeated(&names, actual, runs, &Tolerance::default(), spawn) {
        Ok(found) => found,
        Err(e) => {
            println!("{e}");
            return 1;
        }
    };
    for line in found.different.iter().chain(&found.inexact) {
        println!("{line}");
    }
    println!(
        "visual repeat: {runs} runs of {} scenes, {} captures differ from the first run, \
         {} more are within the tolerance but not identical",
        names.len(),
        found.different.len(),
        found.inexact.len()
    );
    i32::from(!found.different.is_empty() || names.is_empty())
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

/// The calibration: [`TUNE_RUNS`] captures of an unchanged scene must all
/// pass against the first; the scene with a one-point wider page margin
/// must fail the layout check, and its pixels must fail against the
/// unchanged capture too (compared directly, bypassing layout).
fn tune(actual: &Path) -> i32 {
    let tolerance = Tolerance::default();
    let mut ok = true;
    let mut captures = Vec::new();
    for run in 0..TUNE_RUNS {
        let dir = actual.join(format!("run{run}"));
        if let Err(e) = spawn("tune.settings", &dir) {
            println!("run {run}: not captured: {e}");
            return 1;
        }
        captures.push(read_capture(&dir, "tune.settings").expect("a capture"));
    }
    let Some(first) = captures[0].image.clone() else {
        println!(
            "no pixels: {}",
            captures[0].no_image.clone().unwrap_or_default()
        );
        return 1;
    };
    for (run, capture) in captures.iter().enumerate().skip(1) {
        let same_layout = capture.layout == captures[0].layout;
        let d = visual::diff(&first, capture.image.as_ref().expect("pixels"), &tolerance);
        println!(
            "unchanged run {run}: layout {}, {}{}",
            if same_layout { "same" } else { "DIFFERENT" },
            d.summary(),
            if d.failed {
                " -> FAIL (must pass)"
            } else {
                " -> pass"
            }
        );
        ok &= same_layout && !d.failed;
    }
    let dir = actual.join("padded");
    if let Err(e) = spawn("tune.settings-padded", &dir) {
        println!("padded: not captured: {e}");
        return 1;
    }
    let padded = read_capture(&dir, "tune.settings-padded").expect("a capture");
    let layout_differs = padded.layout != captures[0].layout;
    let d = visual::diff(&first, padded.image.as_ref().expect("pixels"), &tolerance);
    println!(
        "one-point padding: layout {}, {}{}",
        if layout_differs {
            "differs (layout failure, as it must)"
        } else {
            "SAME (must differ)"
        },
        d.summary(),
        if d.failed {
            " -> pixels fail, as they must"
        } else {
            " -> PIXELS PASS (must fail)"
        }
    );
    ok &= layout_differs && d.failed;
    let mut results = vec![visual::SceneResult {
        capture: padded.clone(),
        baseline: Some(first.clone()),
        outcome: Outcome::Pixels(d),
    }];
    results.extend(captures.iter().skip(1).map(|c| visual::SceneResult {
        capture: c.clone(),
        baseline: Some(first.clone()),
        outcome: Outcome::Pixels(visual::diff(&first, c.image.as_ref().unwrap(), &tolerance)),
    }));
    for (i, r) in results.iter_mut().enumerate() {
        r.capture.name = if i == 0 {
            "padded".into()
        } else {
            format!("unchanged-{i}")
        };
    }
    let dir = target_dir().join("visual-tune-report");
    if let Ok(path) =
        visual::report::write(&dir, "Visual tolerance calibration", &tolerance, &results)
    {
        println!("report: {}", path.display());
    }
    println!("calibration: {}", if ok { "ok" } else { "FAILED" });
    if ok {
        0
    } else {
        1
    }
}

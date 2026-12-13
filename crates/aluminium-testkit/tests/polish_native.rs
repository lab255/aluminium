//! The polish assertions on a layout read back from a backend
//! (`DESIGN_SYSTEM.md` §9.1: "they run headless on every PR and natively
//! in the conformance job").
//!
//! Each case mounts a reference scene (`polish::scenes`) under the host
//! platform's preset, reads its layout back from the test driver
//! (`polish::native::mount_on_heuristic`: frames, visibility, scale and the
//! native tree from the driver, props and tags from a headless shadow) and
//! runs every assertion on it (`check_layout`, and `pixel_grid` at the
//! window's own scale):
//!
//! * a clean scene must pass, except for the findings in [`KNOWN`], each
//!   matched exactly as often as listed;
//! * each seeded fault must fail its assertion and add nothing else but
//!   the knock-on effects it has by construction. Among them the WS-7
//!   Phase D acceptance cases: a form label misaligned by 2pt fails
//!   `form_columns_align`, an off-scale gap fails `spacing_on_scale`.
//!
//! ```sh
//! ALUMINIUM_POLISH=native cargo test -p aluminium-testkit --test polish_native
//! cargo test -p aluminium-testkit --test polish_native        # headless
//! ```
//!
//! | `ALUMINIUM_POLISH` | Meaning |
//! |---|---|
//! | `native` | each case in a child process on the native backend (AppKit and GTK need the main thread, and a crash fails only its case), under the host's preset; needs a display |
//! | unset or `headless` | the same cases in process through the `HeadlessDriver`, under each of the three presets: the same readback path, so `cargo test --workspace` checks it anywhere |
//! | `off` | nothing |
//!
//! Arguments filter cases by substring; `--list` lists them.

use aluminium_testkit::polish::{self, native, scenes, scenes::Fault, Preset, Violation};
use aluminium_testkit::HeadlessDriver;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHILD_VAR: &str = "ALUMINIUM_POLISH_CHILD";
const PRESET_VAR: &str = "ALUMINIUM_POLISH_PRESET";
const CHILD_TIMEOUT: Duration = Duration::from_secs(90);
/// A violation line on a child's stdout: `VIOLATION\t<assertion>\t<message>`.
const LINE: &str = "VIOLATION";

/// A criterion a child could not judge: `PENDING\t<criterion>\t<reason>`
/// (see `polish::pending_criteria`). The parent lists each one after its
/// pass/fail count, so it is never a silent pass.
const PENDING: &str = "PENDING";

/// The distinct pending criteria this run met, with their reasons.
static PENDING_SEEN: std::sync::Mutex<std::collections::BTreeSet<(String, String)>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

fn note_pending(criterion: &str, reason: &str) {
    PENDING_SEEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((criterion.to_string(), reason.to_string()));
}

fn main() {
    std::process::exit(match std::env::var(CHILD_VAR) {
        Ok(case) => child(&case),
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
    match std::env::var("ALUMINIUM_POLISH").as_deref() {
        Ok("native") => Mode::Native,
        Ok("off") => Mode::Off,
        _ => Mode::Headless,
    }
}

/// The scenes read back natively: the layout scenes. (The commands scene
/// is checked headless in `tests/polish.rs`: a backend without native
/// toolbars composes its toolbar from widgets, so its ids would not be the
/// headless shadow's.)
const SCENES: [&str; 8] = [
    "settings",
    "confirm",
    "stack",
    "grouped",
    "content_stacked",
    "content_grouped",
    "content_columns",
    "metrics",
];

fn content(name: &str, fault: Fault) -> Box<dyn Fn() -> aluminium_core::View> {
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

/// Each fault, its scene and the assertion that must catch it, natively
/// too. The first two are WS-7 Phase D's acceptance cases.
const FAULTS: [(Fault, &str, &str); 6] = [
    (Fault::MisalignedLabel, "settings", "form_columns_align"),
    (Fault::OffScaleGap(7), "settings", "spacing_on_scale"),
    (Fault::OffScaleHorizontalGap, "settings", "spacing_on_scale"),
    (
        Fault::StackedControlOffset,
        "content_stacked",
        "form_columns_align",
    ),
    (Fault::MisalignedBaseline, "settings", "baselines_align"),
    (
        Fault::OffPlatformMetric,
        "metrics",
        "metric_matches_platform",
    ),
];

/// The violations a fault may add besides its own, by construction (as in
/// `tests/polish.rs`): a label that moves also moves a gap.
fn knock_on(fault: Fault) -> &'static [&'static str] {
    match fault {
        Fault::MisalignedLabel => &["spacing_on_scale"],
        _ => &[],
    }
}

/// A [`KNOWN`] count: any number of times, none included.
const ANY: usize = usize::MAX;

/// Findings the clean scenes produce on a read-back layout today:
/// `(preset, scene or "*" for every scene, assertion, a substring of the
/// message, how many times or [`ANY`])`, each with its reason and owner. Natively the host's preset's
/// entries apply; headless, all three. A native run must find exactly what
/// the headless readback finds for its preset: a difference is the
/// backend's.
const KNOWN: &[(&str, &str, &str, &str, usize)] = &[
    // Every backend's test driver in heuristic mode (`native::launch`,
    // and the HeadlessDriver) lays out with the core's DefaultMetrics:
    // AppKit's regular control sizes (24pt fields and switches, 27pt
    // buttons, 19pt check box rows) whatever the platform, so frames
    // match the headless reference. Under Fluent's 32pt and Adwaita's
    // 34pt minimum hit target and control height every control is short.
    // Not a backend defect: production metrics (each backend's measured
    // `PlatformMetrics`, WS-5 / WS-6 Phase D) size them; a production-mode
    // native polish run would replace these lines. Owner: WS-7 (harness).
    (
        "windows",
        "*",
        "hit_targets",
        "below the minimum hit target 32",
        ANY,
    ),
    (
        "gnome",
        "*",
        "hit_targets",
        "below the minimum hit target 34",
        ANY,
    ),
    (
        "windows",
        "metrics",
        "metric_matches_platform",
        "gives a control 32 tall",
        1,
    ),
    (
        "gnome",
        "metrics",
        "metric_matches_platform",
        "gives a control 34 tall",
        1,
    ),
    // As in tests/polish.rs: the core's default (AppKit) metrics make a
    // check box row one line tall, 19pt at the 13pt body font, against
    // macOS's 20pt minimum hit target (DESIGN_SYSTEM.md §6.1, recalled,
    // not measured). The measured metrics (WS-4 Phase D) or the measured
    // target (WS-9) moves.
    (
        "macos",
        "settings",
        "hit_targets",
        "\"Send me product news\"",
        1,
    ),
    ("macos", "stack", "hit_targets", "\"Show previews\"", 1),
    // As in tests/polish.rs: `SecondaryLabel` text is 3.84:1 on the window
    // background through the core's static stand-ins, under WCAG AA.
    // WS-9 Phase C / WS-2.
    (
        "macos",
        "settings",
        "contrast",
        "\"Your address is never shown",
        1,
    ),
    (
        "windows",
        "settings",
        "contrast",
        "\"Your address is never shown",
        1,
    ),
    (
        "gnome",
        "settings",
        "contrast",
        "\"Your address is never shown",
        1,
    ),
];

/// Every case: each clean scene, then each fault.
fn cases() -> Vec<(String, &'static str, Fault, Option<&'static str>)> {
    let mut all: Vec<_> = SCENES
        .iter()
        .map(|s| (s.to_string(), *s, Fault::None, None))
        .collect();
    for (fault, scene, assertion) in FAULTS {
        all.push((format!("{scene}+{fault:?}"), scene, fault, Some(assertion)));
    }
    all
}

/// Mount a case's scene on `launch`'s driver under `preset` and run every
/// assertion on the read-back layout.
fn check_on<D: aluminium_testkit::TestDriverExt>(
    preset: Preset,
    scene: &str,
    fault: Fault,
    launch: impl FnOnce(aluminium_core::App) -> Result<D, String>,
) -> Result<Vec<Violation>, String> {
    let build = std::rc::Rc::new(content(scene, fault));
    let options = polish::MountOptions::new(preset, scenes::SIZE);
    let layout = native::mount_on_heuristic(options, move || build(), launch)?;
    if std::env::var_os(CHILD_VAR).is_some() {
        // What the backend reported, so a run's log shows the readback is
        // the platform's (the display's scale, the native content size).
        for w in &layout.windows {
            println!(
                "WINDOW\twindow {} read back {}x{} at {}x",
                w.id.0, w.width, w.height, w.scale
            );
        }
    }
    for p in polish::pending_criteria(&layout) {
        if std::env::var_os(CHILD_VAR).is_some() {
            println!("{PENDING}\t{}\t{}", p.criterion, p.reason);
        } else {
            note_pending(p.criterion, &p.reason);
        }
    }
    let mut all = polish::check_layout(&layout);
    all.extend(polish::pixel_grid(&layout));
    Ok(all)
}

// ---- the child (native) ----------------------------------------------------

fn child(case: &str) -> i32 {
    let Some((_, scene, fault, _)) = cases().into_iter().find(|c| c.0 == case) else {
        eprintln!("no case {case}");
        return 2;
    };
    let preset = match std::env::var(PRESET_VAR).as_deref() {
        Ok("windows") => Preset::Windows,
        Ok("gnome") => Preset::Gnome,
        _ => Preset::MacOS,
    };
    match check_native(preset, scene, fault) {
        Ok(violations) => {
            for v in violations {
                println!("{LINE}\t{}\t{}", v.assertion, v.message.replace('\n', " "));
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn check_native(preset: Preset, scene: &str, fault: Fault) -> Result<Vec<Violation>, String> {
    check_on(preset, scene, fault, aluminium_testkit::native::launch)
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn check_native(_: Preset, _: &str, _: Fault) -> Result<Vec<Violation>, String> {
    Err("this platform has no native backend".into())
}

/// Run a case in a child process and collect its violations.
fn spawn(case: &str, preset: Preset) -> Result<Vec<Violation>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .env(CHILD_VAR, case)
        .env(PRESET_VAR, preset.name())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Drain stdout as the child writes, so a full pipe cannot block it.
    let mut stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut out);
        out
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if started.elapsed() > CHILD_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("hung (killed after {}s)", CHILD_TIMEOUT.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut pipe, &mut stderr);
        }
        let tail: Vec<&str> = stderr.lines().rev().take(15).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        return Err(format!("exited with {status}:\n{}", tail.join("\n")));
    }
    for line in out.lines().filter_map(|l| l.strip_prefix("WINDOW\t")) {
        println!("  {case}: {line}");
    }
    for line in out.lines().filter_map(|l| l.strip_prefix("PENDING\t")) {
        if let Some((criterion, reason)) = line.split_once('\t') {
            note_pending(criterion, reason);
        }
    }
    Ok(out
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            (parts.next()? == LINE).then_some(())?;
            let assertion = parts.next()?;
            let message = parts.next()?.to_string();
            Some(Violation {
                assertion: known_assertion(assertion),
                message,
            })
        })
        .collect())
}

/// An assertion name as the `&'static str` a [`Violation`] holds.
fn known_assertion(name: &str) -> &'static str {
    const ALL: [&str; 13] = [
        "spacing_on_scale",
        "window_margin",
        "form_columns_align",
        "baselines_align",
        "leading_edges_align",
        "no_clipped_text",
        "hit_targets",
        "pixel_grid",
        "button_order",
        "contrast",
        "metric_matches_platform",
        "command_reachability",
        "polish",
    ];
    ALL.iter().copied().find(|a| *a == name).unwrap_or("polish")
}

// ---- the parent ------------------------------------------------------------

/// The host platform's preset.
fn host_preset() -> Preset {
    if cfg!(target_os = "windows") {
        Preset::Windows
    } else if cfg!(target_os = "linux") {
        Preset::Gnome
    } else {
        Preset::MacOS
    }
}

/// Check a clean case's violations against [`KNOWN`].
fn matches_known(preset: Preset, scene: &str, violations: &[Violation]) -> Result<(), String> {
    let known: Vec<_> = KNOWN
        .iter()
        .filter(|k| k.0 == preset.name() && (k.1 == scene || k.1 == "*"))
        .collect();
    let mut seen = vec![0usize; known.len()];
    let mut unexplained = Vec::new();
    for v in violations {
        match known
            .iter()
            .position(|k| v.assertion == k.2 && v.message.contains(k.3))
        {
            Some(i) => seen[i] += 1,
            None => unexplained.push(v.to_string()),
        }
    }
    let mut problems = Vec::new();
    if !unexplained.is_empty() {
        problems.push(format!(
            "unexpected violations:\n  {}",
            unexplained.join("\n  ")
        ));
    }
    for (k, n) in known.iter().zip(&seen) {
        if k.4 != ANY && *n != k.4 {
            problems.push(format!(
                "the known finding {k:?} occurred {n} times, not {} (fixed? update its line)",
                k.4
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// Check a fault case against its clean scene's violations.
fn caught(
    preset: Preset,
    scene: &str,
    fault: Fault,
    assertion: &str,
    before: &[Violation],
    after: &[Violation],
) -> Result<(), String> {
    let is_known = |v: &Violation| {
        KNOWN.iter().any(|k| {
            k.0 == preset.name()
                && (k.1 == scene || k.1 == "*")
                && v.assertion == k.2
                && v.message.contains(k.3)
        })
    };
    let new: Vec<&Violation> = after
        .iter()
        .filter(|v| !before.contains(v) && !is_known(v))
        .collect();
    if !new.iter().any(|v| v.assertion == assertion) {
        return Err(format!(
            "{fault:?} was not caught by {assertion}; new violations: {new:#?}"
        ));
    }
    let extra: Vec<String> = new
        .iter()
        .filter(|v| v.assertion != assertion && !knock_on(fault).contains(&v.assertion))
        .map(|v| v.to_string())
        .collect();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!("{fault:?} also failed:\n  {}", extra.join("\n  ")))
    }
}

fn parent() -> i32 {
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("--") || a == "--list")
        .collect();
    if args.iter().any(|a| a == "--list") {
        for (name, ..) in cases() {
            println!("{name}: test");
        }
        return 0;
    }
    let mode = mode();
    if mode == Mode::Off {
        println!("polish native: off (ALUMINIUM_POLISH=off)");
        return 0;
    }
    if mode == Mode::Native && !aluminium_testkit::native::AVAILABLE {
        eprintln!("polish native: this platform has no native backend");
        return 1;
    }
    let presets: Vec<Preset> = match mode {
        Mode::Native => vec![host_preset()],
        _ => Preset::ALL.to_vec(),
    };
    let wanted = |name: &str| args.is_empty() || args.iter().any(|a| name.contains(a.as_str()));
    let (mut passed, mut failed) = (0usize, 0usize);
    for preset in presets {
        let run = |scene: &str, fault: Fault, name: &str| match mode {
            Mode::Native => spawn(name, preset),
            _ => check_on(preset, scene, fault, |app| Ok(HeadlessDriver::new(app))),
        };
        let mut clean: std::collections::HashMap<&str, Vec<Violation>> = Default::default();
        for (name, scene, fault, assertion) in cases() {
            if !wanted(&name) {
                continue;
            }
            let label = format!(
                "{} {name} ({preset})",
                if mode == Mode::Native {
                    "native"
                } else {
                    "headless"
                }
            );
            let result = run(scene, fault, &name).and_then(|violations| match assertion {
                None => {
                    let r = matches_known(preset, scene, &violations);
                    clean.insert(scene, violations);
                    r
                }
                Some(assertion) => {
                    let before = match clean.get(scene) {
                        Some(before) => before.clone(),
                        None => run(scene, Fault::None, scene)?,
                    };
                    caught(preset, scene, fault, assertion, &before, &violations)
                }
            });
            match result {
                Ok(()) => {
                    passed += 1;
                    println!("test {label} ... ok");
                }
                Err(e) => {
                    failed += 1;
                    println!("test {label} ... FAILED\n{e}");
                }
            }
        }
    }
    println!("polish native: {passed} passed, {failed} failed");
    for (criterion, reason) in PENDING_SEEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
    {
        println!("polish native: pending {criterion}: {reason}");
    }
    i32::from(failed > 0)
}

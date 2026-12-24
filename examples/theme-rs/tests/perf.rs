//! The playground's cost per interaction, headless (W6-P): mount, every
//! parameter change, every preset switch and every tab, through
//! `HeadlessUi` and `handle_event` as `playground.rs`'s
//! `moving_any_control_patches_and_never_rebuilds` drives them.
//!
//! Ignored by default (timings mean something only in a release build):
//!
//! ```text
//! cargo test --release -p theme-rs --test perf -- --ignored --nocapture
//! ```
//!
//! Times are this thread's CPU time (see [`Instant`]), not wall time. The
//! CI budget lives in the criterion bench (`aluminium-testkit`'s
//! `wave6` bench, group `kit`); this prints the whole table.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod playground;

use aluminium::headless::HeadlessUi;
use aluminium::{Event, Key, Modifiers, WidgetId, WidgetKind};
use playground::{Param, PRESETS, SECTIONS};
use std::time::Duration;

/// This thread's CPU time on Unix: on a machine shared with other builds,
/// wall time mostly measures the wait for a core. Wall time elsewhere.
#[derive(Clone, Copy)]
struct Instant(Duration);

impl Instant {
    #[cfg(unix)]
    fn now() -> Self {
        #[repr(C)]
        struct Timespec {
            sec: i64,
            nsec: std::ffi::c_long,
        }
        extern "C" {
            fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
        }
        #[cfg(target_os = "macos")]
        const CLOCK_THREAD_CPUTIME_ID: i32 = 16;
        #[cfg(not(target_os = "macos"))]
        const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
        let mut t = Timespec { sec: 0, nsec: 0 };
        // SAFETY: `t` is a valid, writable timespec for the call.
        let ok = unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut t) } == 0;
        assert!(ok, "clock_gettime");
        Instant(Duration::new(t.sec as u64, t.nsec as u32))
    }

    #[cfg(not(unix))]
    fn now() -> Self {
        use std::sync::OnceLock;
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        Instant(START.get_or_init(std::time::Instant::now).elapsed())
    }

    fn elapsed(self) -> Duration {
        Self::now().0 - self.0
    }
}

fn id(ui: &HeadlessUi, test_id: &str) -> WidgetId {
    ui.find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no widget with test id {test_id:?}"))
}

fn params() -> impl Iterator<Item = &'static Param> {
    SECTIONS.iter().flat_map(|(_, params)| params.iter())
}

fn deliver(ui: &mut HeadlessUi, event: Event) {
    let batch = ui.core().handle_event(event);
    ui.apply_mutations(batch);
}

/// The event that moves `control` to a different value (as in
/// `playground.rs`).
fn nudge(ui: &HeadlessUi, control: WidgetId, key: &str, round: usize) -> Event {
    let w = ui.widget(control);
    match w.kind {
        WidgetKind::Slider => {
            let value = if (w.value - w.min).abs() > (w.max - w.value).abs() {
                w.min
            } else {
                w.max
            };
            Event::ValueChanged { id: control, value }
        }
        WidgetKind::Select if key == "kit.contrast" => Event::SelectionChanged {
            id: control,
            index: if w.selected == 2 { 1 } else { 2 },
        },
        WidgetKind::Select => Event::SelectionChanged {
            id: control,
            index: (w.selected + 1) % w.items.len().saturating_sub(1).max(1),
        },
        WidgetKind::Switch => Event::Toggled {
            id: control,
            value: !w.checked,
        },
        WidgetKind::TextInput => Event::TextChanged {
            id: control,
            // The field keeps what was typed (the core sends no text
            // back), so alternate by round rather than by its text.
            text: match (key, round % 2) {
                ("kit.name", 0) => "Test kit".into(),
                ("kit.name", _) => "Other kit".into(),
                ("kit.accent", 0) => "#D6336C".into(),
                ("kit.accent", _) => "#1C7ED6".into(),
                (_, 0) => "#2B8A3E".into(),
                _ => "#E8590C".into(),
            },
        },
        WidgetKind::Surface => Event::KeyDown {
            id: control,
            key: if w.selected == 0 { Key::End } else { Key::Home },
            modifiers: Modifiers::NONE,
        },
        other => panic!("{key}: unexpected control kind {other:?}"),
    }
}

fn open_tab(ui: &mut HeadlessUi, title: &str) {
    ui.choose_menu_item(&["View", title])
        .unwrap_or_else(|e| panic!("View > {title}: {e:?}"));
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Mean, median and worst of `samples`, with the worst's name. On a busy
/// machine the median is the steadier figure.
fn summary(name: &str, samples: &[(String, Duration)]) {
    let total: Duration = samples.iter().map(|s| s.1).sum();
    let worst = samples.iter().max_by_key(|s| s.1).expect("samples");
    let mut sorted: Vec<Duration> = samples.iter().map(|s| s.1).collect();
    sorted.sort_unstable();
    println!(
        "{name:<34} mean {:>8.2} ms  median {:>8.2} ms  worst {:>8.2} ms ({})",
        ms(total) / samples.len() as f64,
        ms(sorted[sorted.len() / 2]),
        ms(worst.1),
        worst.0
    );
}

/// Every parameter nudged `rounds` times, in the window's current tab.
fn parameter_changes(ui: &mut HeadlessUi, rounds: usize, offset: usize) -> Vec<(String, Duration)> {
    let mut keys: Vec<String> = params().map(|p| format!("kit.{}", p.key())).collect();
    keys.push("kit.name".into());
    // `PERF_KEYS=kit.accent,kit.name`: only those (for a profile).
    if let Ok(only) = std::env::var("PERF_KEYS") {
        keys.retain(|k| only.split(',').any(|o| o == k));
    }
    let mut samples = Vec::new();
    for round in 0..rounds {
        for key in &keys {
            let control = id(ui, key);
            let event = nudge(ui, control, key, round + offset);
            let start = Instant::now();
            deliver(ui, event);
            samples.push((key.clone(), start.elapsed()));
        }
    }
    samples
}

/// The fastest and the median of `n` runs of `f`, in ms: on a machine
/// shared with other builds the fastest run is the closest to the cost.
fn mean_ms(n: u32, mut f: impl FnMut()) -> String {
    let mut runs: Vec<f64> = (0..n)
        .map(|_| {
            let start = Instant::now();
            f();
            ms(start.elapsed())
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    format!("{:>7.3}/{:>7.3}", runs[0], runs[runs.len() / 2])
}

/// Builds every built-in kit from scratch for `PERF_SECONDS` (default 5),
/// for a profiler to attach to.
#[test]
#[ignore = "a loop for profiling: run in release with --ignored"]
fn cold_build_loop() {
    use aluminium::theme::kit::{BuildCache, DesignKit};
    let seconds = std::env::var("PERF_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    DesignKit::set_build_cache(BuildCache::Off);
    let os = playground::platform();
    let end = std::time::Instant::now() + Duration::from_secs(seconds);
    while std::time::Instant::now() < end {
        for kit in [
            DesignKit::aluminium(),
            DesignKit::graphite(),
            DesignKit::sorbet(),
            DesignKit::paper(),
            DesignKit::fluent(),
        ] {
            std::hint::black_box(kit.build_for(os));
        }
    }
    DesignKit::set_build_cache(BuildCache::default());
}

#[test]
#[ignore = "timings: run in release with --ignored --nocapture"]
fn kit_costs() {
    use aluminium::theme::DesignKit;
    let os = playground::platform();
    println!("\nfastest/median ms of 40 runs");
    for (name, kit) in [
        ("Aluminium", DesignKit::aluminium()),
        ("Graphite", DesignKit::graphite()),
        ("Sorbet", DesignKit::sorbet()),
        ("Paper", DesignKit::paper()),
        ("Fluent", DesignKit::fluent()),
    ] {
        // A fresh value each time: what a slider step builds.
        let mut step = 0.0f32;
        let build = mean_ms(40, || {
            step += 1.0;
            let mut k = kit.clone();
            k.neutral.hue = (k.neutral.hue + step) % 360.0;
            std::hint::black_box(k.build_for(os));
        });
        let cached = mean_ms(40, || {
            std::hint::black_box(kit.build_for(os));
        });
        let validate = mean_ms(40, || {
            std::hint::black_box(kit.validate_for(os));
        });
        let theme = kit.build_for(os);
        let issues = mean_ms(40, || {
            std::hint::black_box(theme.contrast_issues(os));
        });
        let table = mean_ms(40, || {
            std::hint::black_box(playground::contrast_table(&theme, os));
        });
        println!(
            "{name:<10} build (new value) {build}  build (same value) {cached}  \
             validate {validate}  contrast_issues {issues}  contrast_table {table}"
        );
    }
}

#[test]
#[ignore = "timings: run in release with --ignored --nocapture"]
fn playground_costs() {
    let rounds = std::env::var("PERF_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let mut mounts = Vec::new();
    // `PERF_MOUNTS=n`: how many mounts to time (10 at most by default).
    let mounts_wanted = std::env::var("PERF_MOUNTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(rounds.min(10));
    for i in 0..mounts_wanted {
        let start = Instant::now();
        let ui = HeadlessUi::new(playground::app());
        mounts.push((format!("mount {i}"), start.elapsed()));
        drop(ui);
    }
    let mut ui = HeadlessUi::new(playground::app());
    // Warm-up: one pass, unmeasured.
    let _ = parameter_changes(&mut ui, 1, 0);
    let changes = parameter_changes(&mut ui, rounds, 1);
    let preset = id(&ui, "kit.preset");
    let mut presets = Vec::new();
    for _ in 0..rounds {
        for index in [1, 2, 3, 4, 0] {
            let start = Instant::now();
            ui.select(preset, index);
            presets.push((PRESETS[index].to_string(), start.elapsed()));
        }
    }
    let mut tabs = Vec::new();
    for _ in 0..rounds {
        for title in ["Tokens", "Type", "Contrast", "Preview"] {
            let start = Instant::now();
            open_tab(&mut ui, title);
            tabs.push((title.to_string(), start.elapsed()));
        }
    }
    open_tab(&mut ui, "Contrast");
    let contrast_changes = parameter_changes(&mut ui, rounds, 1 + rounds);
    open_tab(&mut ui, "Preview");

    println!();
    summary("mount", &mounts);
    summary("parameter change (Preview tab)", &changes);
    summary("parameter change (Contrast tab)", &contrast_changes);
    summary("preset switch", &presets);
    summary("tab switch", &tabs);
    println!("\nper parameter (Preview tab), mean ms:");
    let mut per: Vec<(String, f64, usize)> = Vec::new();
    for (key, d) in &changes {
        match per.iter_mut().find(|p| &p.0 == key) {
            Some(p) => {
                p.1 += ms(*d);
                p.2 += 1;
            }
            None => per.push((key.clone(), ms(*d), 1)),
        }
    }
    for (key, total, n) in per {
        println!("  {key:<28} {:>8.2}", total / n as f64);
    }
}

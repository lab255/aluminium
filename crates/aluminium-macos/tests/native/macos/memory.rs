//! What the shell keeps: each scenario makes and removes one thing many
//! times in one process, and reports what the memory grew by.
//!
//! Too long for every run: `ALU_MEMORY=1 cargo test -p aluminium-macos
//! --test native memory::` runs it, `ALU_MEMORY_ROUNDS` sets the rounds.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::content::{BuildRows, Cell, List, ListRow, Table, TableColumn};
use aluminium_core::components::shell::{use_toasts, Alert, AlertAction, Toast};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::runtime::{open_window, WindowHandle};
use aluminium_core::view::Dyn;
use aluminium_macos::MacosTestDriver;
use objc2::rc::autoreleasepool;

use super::common::{driver, find_text, footprint};

pub const TESTS: &[(&str, fn())] = &[
    ("memory::text_changes", text_changes),
    ("memory::native_controls", native_controls),
    ("memory::themed_controls", themed_controls),
    ("memory::pickers", pickers),
    ("memory::lists", lists),
    ("memory::tables", tables),
    ("memory::web_views", web_views),
    ("memory::theme_changes", theme_changes),
    ("memory::windows", windows),
    ("memory::popovers", popovers),
    ("memory::toasts", toasts),
    ("memory::alerts", alerts),
    ("memory::whole_apps", whole_apps),
    ("memory::list_sizes", list_sizes),
];

/// Whether this run asked for the scenarios; else they are not listed.
pub fn wanted() -> bool {
    std::env::var("ALU_MEMORY").is_ok_and(|v| v == "1")
}

/// What a system tool prints about this process.
fn ask(tool: &str, args: &[&str]) -> Result<String, String> {
    let id = std::process::id().to_string();
    let out = Command::new(tool).args(args).arg(id).output();
    let out = out.map_err(|e| format!("{tool}: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // leaks(1) ends with 1 when it found some.
    match out.status.code() {
        Some(0 | 1) if !text.trim().is_empty() => Ok(text),
        code => Err(format!(
            "{tool} ended with {code:?}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

/// The live heap objects of this process, by class.
fn heap() -> Result<BTreeMap<String, i64>, String> {
    let out = ask("/usr/bin/heap", &["-sumObjectFields"])?;
    let mut all = BTreeMap::new();
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(count), Some(_bytes), Some(_avg)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if let Ok(count) = count.replace(',', "").parse::<i64>() {
            *all.entry(parts.collect::<Vec<_>>().join(" ")).or_insert(0) += count;
        }
    }
    match all.is_empty() {
        false => Ok(all),
        true => Err("/usr/bin/heap named no classes".into()),
    }
}

/// Do `round` until memory settled, then `rounds` times, and report.
fn measure(name: &str, rounds: u32, mut round: impl FnMut(u32)) {
    let rounds = std::env::var("ALU_MEMORY_ROUNDS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(rounds);
    let mut run = |from: u32, count: u32| {
        for n in from..from + count {
            autoreleasepool(|_| round(n));
        }
    };
    run(0, rounds);
    let (first, before) = (footprint(), heap());
    run(rounds, rounds);
    let middle = footprint();
    run(rounds * 2, rounds);
    let (end, after) = (footprint(), heap());
    let kb = |a: u64, b: u64| (b as f64 - a as f64) / 1024.0 / f64::from(rounds);
    println!(
        "memory {name}: {rounds} rounds, {:.1} MB, then {:+.2} and {:+.2} KB a round",
        first as f64 / 1e6,
        kb(first, middle),
        kb(middle, end),
    );
    match (before, after) {
        (Ok(before), Ok(after)) => {
            let mut grown: Vec<_> = after
                .iter()
                .map(|(class, n)| (n - before.get(class).unwrap_or(&0), class))
                .filter(|(more, _)| *more >= i64::from(rounds))
                .collect();
            grown.sort_by(|a, b| b.cmp(a));
            for (more, class) in grown.iter().take(14) {
                let each = *more as f64 / f64::from(rounds * 2);
                println!("  {each:+.2} a round: {class}");
            }
        }
        (Err(e), _) | (_, Err(e)) => println!("  classes: not measured, {e}"),
    }
    match ask("/usr/bin/leaks", &["-list", "-nostacks"]) {
        Ok(text) => match text.lines().find(|l| l.contains("total leaked bytes")) {
            Some(line) => println!("  leaks: {line}"),
            None => println!("  leaks: not measured, no total in the answer"),
        },
        Err(e) => println!("  leaks: not measured, {e}"),
    }
}

fn settle(driver: &mut MacosTestDriver) {
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(Duration::from_millis(30));
}

/// A window that shows `content` every other time.
fn flips(name: &str, rounds: u32, content: impl Fn() -> View + 'static) {
    let on = signal(false);
    let content = Rc::new(content);
    let mut driver = driver(
        App::new().window(
            Window::new("Memory", move || {
                let content = content.clone();
                Dyn::new(move || match on.get() {
                    true => content(),
                    false => Text::new("nothing").into(),
                })
                .into()
            })
            .size(480.0, 420.0),
        ),
    );
    measure(name, rounds, |_| {
        on.set(true);
        settle(&mut driver);
        on.set(false);
        settle(&mut driver);
    });
}

fn controls() -> View {
    let (text, checked, level) = (signal(String::from("a")), signal(false), signal(0.5));
    Column::new()
        .gap(8.0)
        .padding(12.0)
        .child(Text::new("Title"))
        .child(Button::new("Press").on_click(move || checked.update(|c| *c = !*c)))
        .child(TextInput::new().bind(text))
        .child(Checkbox::new("Check").bind(checked))
        .child(Slider::new(0.0, 1.0).bind(level))
        .into()
}

fn text_changes() {
    let n = signal(0u32);
    let mut driver = driver(App::new().window(Window::new("Memory", move || {
        Text::dynamic(move || format!("Round {}", n.get())).into()
    })));
    measure("text_changes", 500, |round| {
        n.set(round + 1);
        settle(&mut driver);
    });
}

fn native_controls() {
    flips("native_controls", 100, controls);
}

fn themed_controls() {
    flips("themed_controls", 100, || {
        ThemeScope::new(signal(Theme::aluminium()), controls()).into()
    });
}

fn pickers() {
    flips("pickers", 60, || {
        Column::new()
            .child(DatePicker::new(signal("2026-03-05".parse().unwrap())))
            .child(ColorPicker::new(signal(aluminium_core::Rgba::rgb(1, 2, 3))))
            .into()
    });
}

fn lists() {
    flips("lists", 60, || {
        List::new(
            || (0..200u32).collect(),
            |i: &u32| *i,
            |i: &u32| ListRow::new(format!("Machine {i}")),
        )
        .label("Machines")
        .build_rows(BuildRows::Visible)
        .into()
    });
}

fn tables() {
    flips("tables", 60, || {
        Table::new(|| (0..200u32).collect(), |i: &u32| *i)
            .label("Machines")
            .column(TableColumn::new("name", "Name", |i: &u32| {
                Cell::text(format!("Machine {i}"))
            }))
            .into()
    });
}

fn web_views() {
    flips("web_views", 15, || WebView::new("about:blank").into());
}

fn theme_changes() {
    let theme = signal(Theme::aluminium());
    let mut driver = driver(App::new().window(Window::new("Memory", move || {
        ThemeScope::new(theme, controls()).into()
    })));
    measure("theme_changes", 100, |_| {
        theme.set(Theme::macos());
        settle(&mut driver);
        theme.set(Theme::aluminium());
        settle(&mut driver);
    });
}

/// A window with a button that does `press`, and another that does `release`.
fn two_buttons(build: impl Fn() -> (Box<dyn Fn()>, Box<dyn Fn()>) + 'static) -> MacosTestDriver {
    driver(
        App::new().window(
            Window::new("Memory", move || {
                let (press, release) = build();
                Column::new()
                    .child(Button::new("Press").on_click(press))
                    .child(Button::new("Release").on_click(release))
                    .into()
            })
            .size(480.0, 360.0),
        ),
    )
}

fn click(driver: &mut MacosTestDriver, title: &str) {
    let button = find_text(driver, title);
    driver.perform(button, NativeAction::Click);
    driver.pump(Duration::from_millis(60));
}

fn windows() {
    let mut driver = two_buttons(|| {
        let open: Rc<RefCell<Option<WindowHandle>>> = Rc::default();
        let opened = open.clone();
        (
            Box::new(move || {
                let window = Window::new("Second", || Text::new("second").into());
                *opened.borrow_mut() = Some(open_window(window.size(300.0, 200.0)));
            }),
            Box::new(move || open.borrow_mut().take().expect("a window").close()),
        )
    });
    measure("windows", 60, |_| {
        click(&mut driver, "Press");
        click(&mut driver, "Release");
        driver.run_for(Duration::from_millis(30));
    });
}

fn popovers() {
    let mut driver = two_buttons(|| {
        let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
        let opened = open.clone();
        (
            Box::new(move || {
                let popover = Popover::new(|| Text::new("Details").into()).size(200.0, 100.0);
                *opened.borrow_mut() = Some(popover.show());
            }),
            Box::new(move || open.borrow_mut().take().expect("a popover").close()),
        )
    });
    measure("popovers", 60, |_| {
        click(&mut driver, "Press");
        click(&mut driver, "Release");
    });
}

fn toasts() {
    let mut driver = two_buttons(|| {
        let toasts = use_toasts();
        let shown = toasts.clone();
        (
            Box::new(move || shown.show(Toast::new("Saved"))),
            Box::new(move || toasts.dismiss()),
        )
    });
    measure("toasts", 60, |_| {
        click(&mut driver, "Press");
        click(&mut driver, "Release");
    });
}

fn alerts() {
    let mut driver = two_buttons(|| {
        (
            Box::new(|| {
                Alert::new("Saved?")
                    .action(AlertAction::destructive("OK"))
                    .show()
            }),
            Box::new(|| {}),
        )
    });
    measure("alerts", 40, |_| {
        driver.respond_to_next_alert(Some(0));
        click(&mut driver, "Press");
        driver.run_for(Duration::from_millis(100));
        assert!(driver.last_alert().is_some());
    });
}

fn whole_apps() {
    measure("whole_apps", 40, |_| {
        let mut driver = driver(App::new().window(Window::new("Memory", controls)));
        driver.pump(Duration::from_millis(30));
        drop(driver);
    });
}

/// What a list takes, by its rows and by how many of them it builds.
fn list_sizes() {
    for (count, rows) in [
        (100, BuildRows::Visible),
        (100_000, BuildRows::Visible),
        (100, BuildRows::All),
        (1_000, BuildRows::All),
    ] {
        autoreleasepool(|_| {
            let before = footprint();
            let started = std::time::Instant::now();
            let list = move || {
                List::new(
                    move || (0..count).collect(),
                    |i: &u32| *i,
                    |i: &u32| ListRow::new(format!("Machine {i}")),
                )
                .label("Machines")
                .build_rows(rows)
                .into()
            };
            let mut driver =
                driver(App::new().window(Window::new("Memory", list).size(420.0, 400.0)));
            driver.pump(Duration::from_millis(100));
            println!(
                "memory list_sizes: {count} rows, {rows:?}: {:+.1} MB, {:?}",
                (footprint() as f64 - before as f64) / 1e6,
                started.elapsed()
            );
        });
    }
}

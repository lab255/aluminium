//! Tables on GTK (W6-I, WAVE6.md §3.4–§3.6, §9.8).

use std::time::{Duration, Instant};

use aluminium_core::components::content::{BuildRows, Cell, List, ListRow, Table, TableColumn};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Key, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;

use crate::harness::Case;

#[allow(dead_code)]
pub const CASES: &[Case] = &[("table_explore_atspi", explore_atspi)];

const W: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);

fn machines(count: u32, multiple: bool) -> App {
    App::new().window(
        Window::new("Machines", move || {
            let mut table = Table::new(move || (0..count).collect(), |i: &u32| *i)
                .label("Machines")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    Cell::text(format!("Machine {i}"))
                }))
                .column(TableColumn::new("cpu", "CPU", |i: &u32| {
                    Cell::number(format!("{}%", i % 100))
                }))
                .disabled(|i: &u32| *i == 2);
            table = if multiple {
                table.multi_selection(signal(Vec::<u32>::new()))
            } else {
                table.selection(signal(None::<u32>))
            };
            table.into()
        })
        .size(420.0, 400.0),
    )
}

fn list(count: u32) -> App {
    App::new().window(
        Window::new("Machines", move || {
            List::new(
                move || (0..count).collect(),
                |i: &u32| *i,
                |i: &u32| ListRow::new(format!("Machine {i}")),
            )
            .label("Machines")
            .build_rows(BuildRows::Visible)
            .into()
        })
        .size(420.0, 400.0),
    )
}

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn table_of(driver: &GtkTestDriver) -> WidgetId {
    let found: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == WidgetKind::Table)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(found.len(), 1, "one table: {found:?}");
    found[0]
}

fn explore_atspi() {
    let n: u32 = std::env::var("ALU_N").ok().and_then(|v| v.parse().ok()).unwrap_or(10_000);
    let only = std::env::var("ALU_ONLY").unwrap_or_default();
    for (what, app) in [("table", machines(n, false)), ("list", list(n))] {
        if !only.is_empty() && only != what {
            continue;
        }
        let mut d = boot(app);
        let id = table_of(&d);
        for f in d.presented(id).unwrap().iter().take(3) {
            println!("frame: {:?}", f.rows.iter().take(4).map(|r| (r.index, r.y, r.height)).collect::<Vec<_>>());
        }
        if let Ok(scrolled) = d.table_scrolled(id) {
            let adj = scrolled.vadjustment();
            use gtk4::prelude::*;
            println!("adj upper {} page {} value {}", adj.upper(), adj.page_size(), adj.value());
        }
        {
            use gtk4::prelude::*;
            fn dump(w: &gtk4::Widget, depth: usize, budget: &mut usize) {
                if *budget == 0 || depth > 7 { return; }
                *budget -= 1;
                let (min, nat, _, _) = w.measure(gtk4::Orientation::Vertical, w.width());
                println!("{:indent$}{} {:?} h={} min={} nat={} y={:?}", "", w.css_name(), w.css_classes(), w.height(), min, nat,
                    w.compute_bounds(&w.parent().unwrap_or(w.clone())).map(|b| b.y()), indent = depth * 2);
                let mut c = w.first_child();
                while let Some(ch) = c { dump(&ch, depth + 1, budget); c = ch.next_sibling(); }
            }
            let view = d.table_view(id).unwrap();
            let mut budget = 40;
            dump(&view, 0, &mut budget);
        }
        d.click_table_row(id, 4, Modifiers::NONE).unwrap();
        d.key_press(W, Key::End, Modifiers::NONE);
        d.pump(SETTLE);
        d.scroll_table(id, n / 2).unwrap();
        d.pump(SETTLE);
        let started = Instant::now();
        let nodes = d.table_atspi(id, 4, &|_| true).unwrap();
        println!("{what}: {} nodes in {:?}", nodes.len(), started.elapsed());
        for n in nodes.iter().take(40) {
            println!(
                "{:indent$}{} {:?} desc {:?} states {:#x} idx {} attrs {:?} ifaces {:?}",
                "",
                n.role,
                n.name,
                n.description,
                n.states,
                n.index_in_parent,
                n.attributes,
                n.interfaces,
                indent = n.depth * 2
            );
        }
        let _ = &mut d;
    }
}

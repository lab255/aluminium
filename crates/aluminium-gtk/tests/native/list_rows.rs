//! Phase 5b-7: a list row's subtitle reaches AT-SPI as the row's
//! description, as libadwaita's action rows give theirs, which Orca reads
//! right after the name; the app can put it in the name instead.

use crate::harness::Case;
use aluminium_core::components::SubtitleAccessibility;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Appearance, ControlSize, Rgba, SystemColor, TextStyle, WidgetKind};
use aluminium_core::theme::Platform;
use aluminium_core::UiCore;
use aluminium_core::{ControlMetrics, DefaultMetrics, PlatformMetrics};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

pub const CASES: &[Case] = &[
    (
        "list_rows_a_subtitle_is_the_rows_atspi_description",
        list_rows_a_subtitle_is_the_rows_atspi_description,
    ),
    (
        "list_rows_a_double_click_is_two_clicks_of_one_row",
        list_rows_a_double_click_is_two_clicks_of_one_row,
    ),
];

const SETTLE: Duration = Duration::from_millis(200);

fn app() -> App {
    App::new().window(Window::new("Rows", || {
        List::new(
            || vec![1u32, 2, 3],
            |id| *id,
            |id| match id {
                1 => ListRow::new("vm 1").subtitle("Running"),
                2 => ListRow::new("vm 2")
                    .subtitle("Stopped")
                    .subtitle_accessibility(SubtitleAccessibility::Name),
                _ => ListRow::new("vm 3"),
            },
        )
        .label("Machines")
        .into()
    }))
}

fn list_rows_a_subtitle_is_the_rows_atspi_description() {
    let mut driver = GtkTestDriver::new(app()).expect("GTK starts");
    driver.pump(SETTLE);
    let tree = driver.a11y_tree().expect("AT-SPI tree");
    // What AT-SPI reports: the title as the name and the subtitle as the
    // description, or both in the name where the app says so.
    assert!(
        tree.contains(r#"list-item "vm 1" help="Running""#),
        "{tree}"
    );
    assert!(tree.contains(r#"list-item "vm 2, Stopped""#), "{tree}");
    assert!(tree.contains(r#"list-item "vm 3""#), "{tree}");
    // As the headless reference has it with Linux's accessibility platform
    // (the installed metrics' platform, which places the subtitle).
    let core = UiCore::new(app());
    core.set_metrics(LinuxMetrics);
    let mut headless = HeadlessUi::from_core(core, driver.core().capabilities());
    let batch = headless.core().init();
    headless.apply_mutations(batch);
    assert_eq!(tree, headless.a11y_tree());
}

/// Two clicks at one place, on two rows (the first click's handler takes its
/// row out), activate neither; on one row they activate it.
fn list_rows_a_double_click_is_two_clicks_of_one_row() {
    let settings = gtk4::Settings::default();
    let usual = settings.as_ref().map(|s| s.gtk_double_click_time());
    for (row, next, expected) in [(1, 1, &[1u32][..]), (3, 4, &[][..])] {
        let activated = Rc::new(RefCell::new(Vec::new()));
        let heard = activated.clone();
        let app = App::new().window(Window::new("Rows", move || {
            let rows = signal((0..6u32).collect::<Vec<_>>());
            let selected = signal(None::<u32>);
            effect(move || {
                if selected.get() == Some(3) {
                    rows.update(|rows| rows.retain(|r| *r != 3));
                }
            });
            let heard = heard.clone();
            List::new(
                move || rows.get(),
                |id: &u32| *id,
                |id: &u32| ListRow::new(format!("vm {id}")),
            )
            .label("Machines")
            .selection(selected)
            .on_activate(move |rows: Vec<u32>| heard.borrow_mut().extend(rows))
            .into()
        }));
        let mut driver = GtkTestDriver::new(app).expect("GTK starts");
        // Two clicks with a pause between them are a double click here.
        let settings = gtk4::Settings::default().expect("settings");
        settings.set_gtk_double_click_time(10_000);
        driver.pump(SETTLE);
        let mut click = |row: u32| {
            let text = format!("vm {row}");
            let id = driver
                .widgets()
                .into_iter()
                .find(|(id, _)| driver.snapshot(*id).and_then(|s| s.text) == Some(text.clone()))
                .unwrap_or_else(|| panic!("no row {text:?}"))
                .0;
            let label = driver.native_widget(id).expect("a widget");
            let window = label.native().expect("a window");
            let at = label
                .compute_point(&window, &gtk4::graphene::Point::new(4.0, 4.0))
                .expect("in the window");
            GtkTestDriver::pointer_move(&mut driver, id, 4.0, 4.0).unwrap();
            driver.pointer_button(1, true).unwrap();
            driver.pointer_button(1, false).unwrap();
            driver.pump(SETTLE);
            (at.x(), at.y())
        };
        let place = click(row);
        assert_eq!(click(next), place, "one place");
        assert_eq!(*activated.borrow(), expected, "rows {row} and {next}");
    }
    if let (Some(settings), Some(usual)) = (settings, usual) {
        settings.set_gtk_double_click_time(usual);
    }
}

/// The headless default metrics, reporting Linux as the platform.
struct LinuxMetrics;

impl PlatformMetrics for LinuxMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        Platform::Linux
    }
}

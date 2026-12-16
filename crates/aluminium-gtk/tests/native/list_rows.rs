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
use std::time::Duration;

pub const CASES: &[Case] = &[(
    "list_rows_a_subtitle_is_the_rows_atspi_description",
    list_rows_a_subtitle_is_the_rows_atspi_description,
)];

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

//! The Windows and GNOME presets' control metrics ([`PresetMetrics`]) are
//! the backends' own, as measured on the platform: this starts the native
//! backend with its measured metrics and compares the font-independent
//! parts (the label's chrome and every control's alignment insets) with the
//! preset, printing the whole table. macOS's preset is the core's
//! `DefaultMetrics`, which are AppKit's (checked by the AppKit tests).
//!
//! Its own harness: GTK must run on the main thread.

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        native::run()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        println!("preset metrics: nothing to check here (macOS is the core default)");
        ExitCode::SUCCESS
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod native {
    use aluminium_core::prelude::*;
    use aluminium_core::{ControlMetrics, ControlSize, PlatformMetrics, WidgetKind};
    use aluminium_testkit::polish::{Preset, PresetMetrics};
    use std::process::ExitCode;

    const KINDS: [WidgetKind; 10] = [
        WidgetKind::Label,
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::RadioGroup,
        WidgetKind::Select,
        WidgetKind::TextInput,
        WidgetKind::NumberInput,
        WidgetKind::Slider,
        WidgetKind::Switch,
        WidgetKind::ProgressBar,
    ];

    fn app() -> App {
        App::new().window(Window::new("Metrics", || Text::new("x").into()).size(200.0, 100.0))
    }

    #[cfg(target_os = "linux")]
    fn measured() -> (Preset, std::rc::Rc<dyn PlatformMetrics>) {
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            eprintln!("preset metrics: no display; skipped");
            std::process::exit(0);
        }
        let driver = aluminium_gtk::GtkTestDriver::new(app()).expect("GTK starts");
        let metrics = driver.core().metrics();
        (Preset::Gnome, metrics)
    }

    #[cfg(target_os = "windows")]
    fn measured() -> (Preset, std::rc::Rc<dyn PlatformMetrics>) {
        let driver = aluminium_windows::Win32TestDriver::new(app()).expect("Win32 starts");
        let metrics = driver.core().metrics();
        (Preset::Windows, metrics)
    }

    fn row(m: &ControlMetrics) -> String {
        let i = m.alignment_insets;
        format!(
            "chrome {}x{} default {:?}x{:?} per-pt {} min {:?} text-inset {:?} insets l{} t{} r{} b{}",
            m.chrome.width,
            m.chrome.height,
            m.default_width,
            m.default_height,
            m.height_per_font_point,
            m.min_size.map(|s| (s.width, s.height)),
            m.text_inset,
            i.left,
            i.top,
            i.right,
            i.bottom
        )
    }

    pub fn run() -> ExitCode {
        let (preset, native) = measured();
        let model = PresetMetrics::new(preset);
        let mut failed = 0;
        println!(
            "preset metrics ({}): body {}",
            preset.name(),
            native.body_font().size
        );
        for kind in KINDS {
            let n = native.control_metrics(kind, ControlSize::Regular);
            let p = model.control_metrics(kind, ControlSize::Regular);
            println!(
                "  {kind:?}\n    backend {}\n    preset  {}",
                row(&n),
                row(&p)
            );
            let label_chrome_ok = kind != WidgetKind::Label || n.chrome == p.chrome;
            if n.alignment_insets != p.alignment_insets || !label_chrome_ok {
                println!("    MISMATCH");
                failed += 1;
            }
        }
        if failed > 0 {
            println!("preset metrics: {failed} kinds differ from the backend's");
            return ExitCode::FAILURE;
        }
        println!("preset metrics: the preset matches the backend");
        ExitCode::SUCCESS
    }
}

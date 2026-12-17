//! The Windows and GNOME presets' control metrics ([`PresetMetrics`])
//! against the backends' own, as measured on the platform: this starts the
//! native backend and compares every dimension the preset claims to model
//! (see [`PresetMetrics`]): each control's visible edges (alignment
//! insets), the label's chrome, each control's height at the body size,
//! and the switch's width. The widths of the other controls are the core
//! default's on purpose and are only printed. A difference the preset
//! makes on purpose, or one phase 5c kept, is declared in [`KNOWN`]
//! with its reason; any other difference fails, and so does a declared
//! one that has gone. macOS's preset is the core's `DefaultMetrics`, which
//! are AppKit's (checked by the AppKit tests).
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

    /// A dimension the preset claims to model.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Dim {
        /// The visible edges inside the frame.
        Insets,
        /// A label's chrome.
        LabelChrome,
        /// The frame's height at the body size.
        Height,
        /// A switch's width.
        Width,
        /// The chrome's width (what a control adds to its text) of a check
        /// box or radio row, a drop-down and a text or number field: what
        /// content-fit and clipped-text checks lay out with.
        ChromeWidth,
    }

    /// Phase 5c looked at it and left it, for the reason given.
    const KEPT: &str = "kept by phase 5c";

    /// The differences known, with their reasons. Phase 5c (coordinator's
    /// rulings): a preset matches what its backend draws. Check box, radio
    /// group and switch are held to WCAG 2.5.8's 24 pt
    /// (`polish::hit_targets`), not the button height, and take the
    /// control's native size: GNOME's 26 pt check row, 35 pt radio row and
    /// 46 × 26 switch, Win32's 22 pt rows and 48 × 26 switch. Chrome widths
    /// are the backend's: GNOME's rows 30, drop-down 42, text field 18,
    /// spin button 106; Win32's rows 19. None of those has an entry. What
    /// is left differs on purpose:
    const KNOWN: &[(Preset, WidgetKind, Dim, &str, &str)] = &[
        // The Win32 backend draws Fluent controls at Win32 sizes (24 to
        // 28 pt), below WinUI 3's 32 pt standard the preset models. The
        // preset follows WinUI, the design target; the backend's drawn
        // Fluent controls reaching 32 is WS-5's.
        (
            Preset::Windows,
            WidgetKind::Button,
            Dim::Height,
            KEPT,
            "Win32 measures 28, Fluent's standard is 32 (the backend moves, WS-5)",
        ),
        (
            Preset::Windows,
            WidgetKind::Select,
            Dim::Height,
            KEPT,
            "Win32 measures 28, Fluent's standard is 32 (the backend moves, WS-5)",
        ),
        (
            Preset::Windows,
            WidgetKind::TextInput,
            Dim::Height,
            KEPT,
            "Win32 measures 26, Fluent's standard is 32 (the backend moves, WS-5)",
        ),
        (
            Preset::Windows,
            WidgetKind::NumberInput,
            Dim::Height,
            KEPT,
            "Win32 measures 26, Fluent's standard is 32 (the backend moves, WS-5)",
        ),
        (
            Preset::Windows,
            WidgetKind::Slider,
            Dim::Height,
            KEPT,
            "Win32 measures 24, Fluent's standard is 32 (the backend moves, WS-5)",
        ),
        // WinUI's drop-down reserves 32 pt for its chevron; the drawn Win32
        // select draws 27 and grows to 32 in wave 6 (WS-5).
        (
            Preset::Windows,
            WidgetKind::Select,
            Dim::ChromeWidth,
            KEPT,
            "Win32 draws 27, WinUI's chevron area is 32 (the drawn select grows, wave 6)",
        ),
        // A progress bar is no hit target: the preset's 12 pt is the
        // core default's frame, GTK draws an 8 pt trough in it.
        (
            Preset::Gnome,
            WidgetKind::ProgressBar,
            Dim::Height,
            KEPT,
            "GTK's bar is 8, the preset 12 (not a target; the frame, not the trough)",
        ),
    ];

    /// One line of the body font, as the headless heuristic measures it
    /// (the preset's own `line`).
    fn line(body: f32) -> f32 {
        (body * 1.4).ceil()
    }

    /// The frame's height at the body size, as layout gives it: the default
    /// height, or one line of text plus the chrome.
    fn height(m: &ControlMetrics, body: f32) -> f32 {
        m.default_height.unwrap_or(line(body) + m.chrome.height)
    }

    /// The dimension's value, for the kinds the preset models it for.
    fn value(dim: Dim, kind: WidgetKind, m: &ControlMetrics, body: f32) -> Option<String> {
        match dim {
            Dim::Insets => Some(format!("{:?}", m.alignment_insets)),
            Dim::LabelChrome => (kind == WidgetKind::Label).then(|| format!("{}", m.chrome.width)),
            Dim::Height => (kind != WidgetKind::Label).then(|| format!("{}", height(m, body))),
            Dim::Width => (kind == WidgetKind::Switch).then(|| format!("{:?}", m.default_width)),
            Dim::ChromeWidth => matches!(
                kind,
                WidgetKind::Checkbox
                    | WidgetKind::RadioGroup
                    | WidgetKind::Select
                    | WidgetKind::TextInput
                    | WidgetKind::NumberInput
            )
            .then(|| format!("{}", m.chrome.width)),
        }
    }

    pub fn run() -> ExitCode {
        let (preset, native) = measured();
        let model = PresetMetrics::new(preset);
        let (native_body, preset_body) = (native.body_font().size, model.body_font().size);
        let mut failed = 0;
        println!(
            "preset metrics ({}): body {native_body} (preset {preset_body})",
            preset.name(),
        );
        for kind in KINDS {
            let n = native.control_metrics(kind, ControlSize::Regular);
            let p = model.control_metrics(kind, ControlSize::Regular);
            println!(
                "  {kind:?}\n    backend {}\n    preset  {}",
                row(&n),
                row(&p)
            );
            for dim in [
                Dim::Insets,
                Dim::LabelChrome,
                Dim::Height,
                Dim::Width,
                Dim::ChromeWidth,
            ] {
                let (Some(have), Some(want)) = (
                    value(dim, kind, &n, native_body),
                    value(dim, kind, &p, preset_body),
                ) else {
                    continue;
                };
                let known = KNOWN
                    .iter()
                    .find(|k| k.0 == preset && k.1 == kind && k.2 == dim);
                match (have == want, known) {
                    (true, None) => {}
                    (false, Some((.., why, reason))) => {
                        println!("    {dim:?}: backend {have}, preset {want} ({why}: {reason})")
                    }
                    (false, None) => {
                        println!("    MISMATCH {dim:?}: backend {have}, preset {want}");
                        failed += 1;
                    }
                    (true, Some((.., reason))) => {
                        println!(
                            "    STALE {dim:?}: declared different ({reason}), but both {have}"
                        );
                        failed += 1;
                    }
                }
            }
        }
        if failed > 0 {
            println!("preset metrics: {failed} differences undeclared or gone");
            return ExitCode::FAILURE;
        }
        println!("preset metrics: the preset matches the backend, or says why not");
        ExitCode::SUCCESS
    }
}

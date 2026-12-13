//! libadwaita's style manager preferences that the backend must not
//! override: its own colour scheme (here `ADW_DEBUG_COLOR_SCHEME=prefer-dark`,
//! as a desktop without the settings portal's preference would leave it)
//! and its high contrast (`ADW_DEBUG_HIGH_CONTRAST=1`).
//!
//! libadwaita reads both once, when its style manager starts, so these
//! cases need a process of their own (`harness = false`), with the
//! variables set before GTK starts. They use the native suite's harness
//! (display, warnings), and do nothing without libadwaita.

#[cfg(target_os = "linux")]
#[path = "native/harness.rs"]
mod harness;

#[cfg(target_os = "linux")]
mod env {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::prelude::*;
    use aluminium_gtk::GtkTestDriver;
    use std::time::Duration;

    const SETTLE: Duration = Duration::from_millis(400);

    fn boot(app: App) -> GtkTestDriver {
        let mut driver = GtkTestDriver::new(app).expect("GTK driver");
        driver.pump(SETTLE);
        driver
    }

    fn has_text(driver: &GtkTestDriver, text: &str) -> bool {
        driver
            .widgets()
            .into_iter()
            .any(|(id, _)| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
    }

    /// Whether the app leaves the colour scheme to the style manager.
    #[cfg(feature = "libadwaita")]
    fn scheme_is_the_managers() -> bool {
        libadwaita::StyleManager::default().color_scheme() == libadwaita::ColorScheme::Default
    }

    #[cfg(not(feature = "libadwaita"))]
    fn scheme_is_the_managers() -> bool {
        unreachable!("libadwaita only")
    }

    /// With no portal preference the system appearance is the style
    /// manager's own (dark here), and the backend leaves the scheme to the
    /// manager instead of forcing light. A portal preference that differs
    /// is forced, and dropping it gives the scheme back.
    pub fn the_style_managers_dark_preference_stands() {
        if !GtkTestDriver::uses_libadwaita() {
            return;
        }
        let mut driver = boot(App::new().window(Window::new("Scheme", || Text::new("x").into())));
        assert!(driver.renders_dark(), "the manager's dark preference");
        assert!(scheme_is_the_managers(), "not forced");
        driver.simulate_system_appearance(Some(Appearance::Light));
        driver.pump(SETTLE);
        assert!(!driver.renders_dark(), "the portal's light preference");
        assert!(!scheme_is_the_managers(), "forced light");
        driver.simulate_system_appearance(None);
        driver.pump(SETTLE);
        assert!(driver.renders_dark(), "the manager's own again");
        assert!(scheme_is_the_managers(), "given back");
    }

    /// The style manager's high contrast is the environment's
    /// `increase_contrast`.
    pub fn the_style_managers_high_contrast_is_in_the_environment() {
        if !GtkTestDriver::uses_libadwaita() {
            return;
        }
        let driver = boot(App::new().window(Window::new("Contrast", || {
            let env = use_environment();
            Text::dynamic(move || format!("contrast:{}", env().increase_contrast)).into()
        })));
        assert!(has_text(&driver, "contrast:true"), "increase_contrast");
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        // Before GTK, and libadwaita's style manager, start.
        std::env::set_var("ADW_DEBUG_COLOR_SCHEME", "prefer-dark");
        std::env::set_var("ADW_DEBUG_HIGH_CONTRAST", "1");
        std::process::exit(harness::run(&[
            (
                "the_style_managers_dark_preference_stands",
                env::the_style_managers_dark_preference_stands,
            ),
            (
                "the_style_managers_high_contrast_is_in_the_environment",
                env::the_style_managers_high_contrast_is_in_the_environment,
            ),
        ]));
    }
    #[cfg(not(target_os = "linux"))]
    println!("native GTK tests run on Linux only");
}

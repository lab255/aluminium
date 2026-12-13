//! GTK's fallback accessibility backend: where AT-SPI cannot reach the
//! accessibility bus (a session without one, a container), GTK gives each
//! widget its test AT context, which `GTK_A11Y=test` selects directly. An
//! announcement must not crash there (`gtk_accessible_announce` calls the
//! context's missing `announce` method).
//!
//! The backend is chosen once, when GTK starts, so these cases need a
//! process of their own (`harness = false`), with the variable set before
//! GTK starts. They use the native suite's harness (display, warnings).

#[cfg(target_os = "linux")]
#[path = "native/harness.rs"]
mod harness;

#[cfg(target_os = "linux")]
mod fallback {
    use aluminium_core::inspect::{BackendTestDriver, NativeAction};
    use aluminium_core::prelude::*;
    use aluminium_core::WidgetKind;
    use aluminium_gtk::GtkTestDriver;
    use gtk4::prelude::*;
    use std::time::Duration;

    const SETTLE: Duration = Duration::from_millis(200);

    /// A button whose click announces; its frame survives the click.
    pub fn an_announcement_on_gtks_test_context_is_dropped() {
        let mut driver = GtkTestDriver::new(App::new().window(Window::new("Announce", || {
            Column::new()
                .padding(12.0)
                .child(Button::new("Undo").on_click(|| {
                    announce("Note deleted");
                }))
                .into()
        })))
        .expect("GTK driver");
        driver.pump(SETTLE);
        let window = gtk4::Window::list_toplevels()
            .into_iter()
            .find_map(|w| w.downcast::<gtk4::Window>().ok())
            .expect("a window");
        assert_eq!(
            window.at_context().type_().name(),
            "GtkTestATContext",
            "GTK_A11Y=test selects GTK's test context"
        );
        let button = driver
            .widgets()
            .into_iter()
            .find(|(_, kind)| *kind == WidgetKind::Button)
            .expect("the button")
            .0;
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
        assert!(driver.snapshot(button).is_some(), "still running");
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        // Before GTK starts.
        std::env::set_var("GTK_A11Y", "test");
        std::process::exit(harness::run(&[(
            "an_announcement_on_gtks_test_context_is_dropped",
            fallback::an_announcement_on_gtks_test_context_is_dropped,
        )]));
    }
    #[cfg(not(target_os = "linux"))]
    println!("native GTK tests run on Linux only");
}

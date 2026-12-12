//! Fractional scaling on Wayland: a compositor output at 125 % gives GTK a
//! fractional surface scale (1.25) while `Widget::scale_factor` says 2. The
//! backend must allocate (and check) against the fractional scale.
//!
//! Needs a running Sway (`SWAYSOCK` and `WAYLAND_DISPLAY` set; a headless
//! one does: `WLR_BACKENDS=headless sway`), whose output it rescales with
//! `swaymsg`. Without one it is skipped (it is not part of CI). The output
//! is `ALUMINIUM_SWAY_OUTPUT`, `HEADLESS-1` by default.

#[cfg(target_os = "linux")]
#[path = "native/harness.rs"]
mod harness;

#[cfg(target_os = "linux")]
mod wayland {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::prelude::*;
    use aluminium_core::{WidgetKind, WindowId};
    use aluminium_gtk::GtkTestDriver;
    use gtk4::prelude::*;
    use std::time::{Duration, Instant};

    const MAIN: WindowId = WindowId(1);

    fn set_output_scale(scale: f32) {
        let output =
            std::env::var("ALUMINIUM_SWAY_OUTPUT").unwrap_or_else(|_| "HEADLESS-1".to_owned());
        let result = std::process::Command::new("swaymsg")
            .args(["output", &output, "scale", &scale.to_string()])
            .output()
            .expect("swaymsg");
        assert!(result.status.success(), "{result:?}");
    }

    /// 125 % → 200 % → 125 % on a running output: each time the window
    /// reports the compositor's scale, the 11.2-pt surface (14 device
    /// pixels at 125 %) is allocated whole logical pixels that cover its
    /// frame, the check agrees, and hits stop at the frame's edge.
    pub fn fractional_output_scales_allocate_against_the_surface_scale() {
        let mut driver = GtkTestDriver::new(
            App::new().window(
                Window::new("Fractional", || {
                    Column::new()
                        .align(Align::Start)
                        .child(Surface::new().on_click(|| {}).width(11.2).height(20.0))
                        .into()
                })
                .size(120.0, 80.0),
            ),
        )
        .expect("GTK driver");
        driver.pump(Duration::from_millis(400));
        let id = driver
            .widgets()
            .into_iter()
            .find(|(_, k)| *k == WidgetKind::Surface)
            .unwrap()
            .0;
        for scale in [1.25f32, 2.0, 1.25] {
            set_output_scale(scale);
            let start = Instant::now();
            while driver.scale(MAIN) != Some(scale) && start.elapsed() < Duration::from_secs(5) {
                driver.pump(Duration::from_millis(100));
            }
            driver.pump(Duration::from_millis(400));
            assert_eq!(driver.scale(MAIN), Some(scale), "the compositor's scale");
            assert_eq!(driver.window_scale(MAIN), scale, "reported to the core");
            let native = driver.native_widget(id).unwrap();
            let frame = driver.frame(id).unwrap();
            let allocation = driver.allocation(id).unwrap();
            let device = (frame.width * scale).round();
            println!(
                "scale {scale}: widget factor {}, frame {frame:?}, allocation {allocation:?}",
                native.scale_factor()
            );
            assert!(
                allocation.width * scale >= device - 1e-3,
                "{allocation:?} leaves part of {device} device pixels uncovered"
            );
            if scale == 1.25 {
                assert_eq!(frame.width, 11.2);
                assert_eq!(allocation.width, 12.0);
            }
            assert!(
                driver.allocation_mismatches().is_empty(),
                "{:#?}",
                driver.allocation_mismatches()
            );
            // The centre of the last device pixel inside the frame, and of
            // the first one past it.
            let y = f64::from(frame.y + 5.0);
            let last = f64::from(frame.x + (device - 0.5) / scale);
            let past = f64::from(frame.x + (device + 0.5) / scale);
            assert_eq!(driver.pick(MAIN, last, y), Some(id), "scale {scale}");
            assert_eq!(driver.pick(MAIN, past, y), None, "scale {scale}");
        }
    }

    /// At 125 % a capture is in device pixels at the surface's scale (a
    /// window of w × h points is 1.25 w × 1.25 h), not at the widget
    /// factor's rounded-up 2. Sway tiles the window, so its size is read.
    pub fn a_capture_is_in_device_pixels_at_a_fractional_scale() {
        let mut driver = GtkTestDriver::new(
            App::new().window(
                Window::new("Capture", || {
                    Column::new()
                        .child(
                            Surface::new()
                                .width(200.0)
                                .height(120.0)
                                .background(Rgba::rgb(255, 0, 0)),
                        )
                        .into()
                })
                .size(200.0, 120.0),
            ),
        )
        .expect("GTK driver");
        set_output_scale(1.25);
        let start = Instant::now();
        while driver.scale(MAIN) != Some(1.25) && start.elapsed() < Duration::from_secs(5) {
            driver.pump(Duration::from_millis(100));
        }
        driver.pump(Duration::from_millis(400));
        assert_eq!(driver.scale(MAIN), Some(1.25), "the compositor's scale");
        let capture = driver.capture(MAIN).expect("a capture");
        let window = driver.window(MAIN).unwrap();
        let content = window.child().expect("the window's content");
        let device = |points: i32| (points as f32 * 1.25).round() as usize;
        assert_eq!(
            (capture.width, capture.height),
            (device(content.width()), device(content.height())),
            "{} × {} points",
            content.width(),
            content.height()
        );
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("SWAYSOCK").is_none() || std::env::var_os("WAYLAND_DISPLAY").is_none() {
            println!("native Wayland tests skipped: no Sway (SWAYSOCK and WAYLAND_DISPLAY)");
            return;
        }
        std::env::set_var("GDK_BACKEND", "wayland");
        std::process::exit(harness::run(&[
            (
                "fractional_output_scales_allocate_against_the_surface_scale",
                wayland::fractional_output_scales_allocate_against_the_surface_scale,
            ),
            (
                "a_capture_is_in_device_pixels_at_a_fractional_scale",
                wayland::a_capture_is_in_device_pixels_at_a_fractional_scale,
            ),
        ]));
    }
    #[cfg(not(target_os = "linux"))]
    println!("native GTK tests run on Linux only");
}

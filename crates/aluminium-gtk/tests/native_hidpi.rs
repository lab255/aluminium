//! HiDPI on GTK: with `GDK_SCALE=2` the window reports scale 2 to the core
//! and lays out in logical points, each one two device pixels.
//!
//! GTK reads `GDK_SCALE` when it opens the display, so this case needs its
//! own process (`harness = false`), with the variable set before GTK
//! starts. It uses the native suite's harness (display, warnings).

#[cfg(target_os = "linux")]
#[path = "native/harness.rs"]
mod harness;

#[cfg(target_os = "linux")]
#[path = "native/visible_edges.rs"]
mod visible_edges;

// W6-H: the cell grid's drawing at a real 2× surface.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "native/cell_grid.rs"]
mod cell_grid;

// POL-3G: a card's shadow at a real 2× surface.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "native/polish.rs"]
mod polish;

#[cfg(target_os = "linux")]
mod hidpi {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::prelude::*;
    use aluminium_core::{Event, WidgetKind, WindowId};
    use aluminium_gtk::GtkTestDriver;
    use gtk4::prelude::*;
    use std::time::Duration;

    fn app() -> App {
        App::new().window(
            Window::new("HiDPI", || {
                Column::new()
                    .padding(10.5)
                    .gap(6.25)
                    .child(Text::new("Half points"))
                    .child(Button::new("Press"))
                    .child(TextInput::new().placeholder("field"))
                    .into()
            })
            .size(300.0, 200.0),
        )
    }

    /// The scale reaches the core once, the surface renders at it, and
    /// fractional frames still produce exact allocations.
    pub fn scale_two_is_reported_and_laid_out_in_points() {
        let mut driver = GtkTestDriver::new(app()).expect("GTK driver");
        driver.pump(Duration::from_millis(400));
        let window = WindowId(1);
        assert_eq!(driver.scale(window), Some(2.0));
        let reports: Vec<f32> = driver
            .events()
            .into_iter()
            .filter_map(|e| match e {
                Event::WindowScaleChanged { window: w, scale } if w == window => Some(scale),
                _ => None,
            })
            .collect();
        assert_eq!(reports, [2.0], "one report, at the real scale");
        let mismatches = driver.allocation_mismatches();
        assert!(mismatches.is_empty(), "{mismatches:#?}");
        // A half-point origin is a whole device pixel at scale 2.
        let label = driver
            .widgets()
            .into_iter()
            .find(|(_, k)| *k == WidgetKind::Label)
            .unwrap()
            .0;
        let frame = driver.frame(label).unwrap();
        assert_eq!((frame.x, frame.y), (10.5, 10.5));
        assert_eq!(
            driver.allocation(label).map(|a| (a.x, a.y)),
            Some((10.5, 10.5))
        );
        let native = driver.native_widget(label).unwrap();
        assert_eq!(native.scale_factor(), 2);
    }

    /// A 10.5-point extent is 21 device pixels at scale 2: GTK's whole-point
    /// allocation must cover all of them, so the last device pixel of the
    /// frame still hits the widget, and hits stop at the frame, not at the
    /// allocation's extra device pixel.
    pub fn the_last_device_pixel_of_a_fractional_frame_hits() {
        let mut driver = GtkTestDriver::new(
            App::new().window(
                Window::new("Fraction", || {
                    Column::new()
                        .padding(10.0)
                        .child(Surface::new().on_click(|| {}).width(10.5).height(21.0))
                        .into()
                })
                .size(120.0, 80.0),
            ),
        )
        .expect("GTK driver");
        driver.pump(Duration::from_millis(400));
        let window = WindowId(1);
        assert_eq!(driver.scale(window), Some(2.0));
        let id = driver
            .widgets()
            .into_iter()
            .find(|(_, k)| *k == WidgetKind::Surface)
            .unwrap()
            .0;
        let frame = driver.frame(id).unwrap();
        assert_eq!(frame.width, 10.5);
        let allocation = driver.allocation(id).unwrap();
        assert_eq!((allocation.width, allocation.height), (11.0, 21.0));
        assert!(
            driver.allocation_mismatches().is_empty(),
            "{:#?}",
            driver.allocation_mismatches()
        );
        // The centre of the frame's last device-pixel column hits it; the
        // centre of the first column past the frame (still inside the
        // whole-point allocation) does not.
        let y = (frame.y + 3.0) as f64;
        assert_eq!(driver.pick(window, (frame.x + 10.25) as f64, y), Some(id));
        assert_eq!(driver.pick(window, (frame.x + 10.75) as f64, y), None);
    }

    /// The capture hook returns device pixels: twice the logical size.
    pub fn a_capture_is_in_device_pixels() {
        let mut driver = GtkTestDriver::new(
            App::new().window(
                Window::new("Capture", || {
                    Column::new()
                        .child(
                            Surface::new()
                                .width(50.0)
                                .height(50.0)
                                .background(Rgba::rgb(255, 0, 0)),
                        )
                        .into()
                })
                // Wider than the header bar's own minimum (201 pt with
                // libadwaita 1.5), so the window is the size asked for.
                .size(320.0, 150.0),
            ),
        )
        .expect("GTK driver");
        driver.pump(Duration::from_millis(400));
        let capture = driver.capture(WindowId(1)).expect("a capture");
        assert_eq!((capture.width, capture.height), (640, 300));
        // The 50-point square covers 100 device pixels.
        assert_eq!(capture.pixel(99, 99), Some(Rgba::rgb(255, 0, 0)));
        assert_ne!(capture.pixel(101, 99), Some(Rgba::rgb(255, 0, 0)));
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        // GTK has one scale for as long as it runs, so what is looked at in
        // another one has a process of its own.
        let parts: harness::Case = *polish::CASES
            .iter()
            .find(|(name, _)| *name == "polish_round_parts_are_whole_at_every_scale")
            .expect("the case");
        if std::env::args().any(|arg| arg == "--at-3x") {
            std::env::set_var("GDK_SCALE", "3");
            std::process::exit(harness::run(&[parts]));
        }
        let mut thrice = std::process::Command::new(std::env::current_exe().expect("this test"));
        let thrice = thrice.args(std::env::args().skip(1)).arg("--at-3x");
        let thrice = thrice.status().expect("the cases at 3x");
        // Before GTK opens the display.
        std::env::set_var("GDK_SCALE", "2");
        let twice = harness::run(&[
            (
                "scale_two_is_reported_and_laid_out_in_points",
                hidpi::scale_two_is_reported_and_laid_out_in_points,
            ),
            (
                "the_last_device_pixel_of_a_fractional_frame_hits",
                hidpi::the_last_device_pixel_of_a_fractional_frame_hits,
            ),
            (
                "a_capture_is_in_device_pixels",
                hidpi::a_capture_is_in_device_pixels,
            ),
            visible_edges::CASES[0],
            cell_grid::HIDPI_CASES[0],
            cell_grid::HIDPI_CASES[1],
            cell_grid::HIDPI_CASES[2],
            cell_grid::HIDPI_CASES[3],
            polish::CASES[0],
            parts,
        ]);
        std::process::exit(twice.max(i32::from(!thrice.success())));
    }
    #[cfg(not(target_os = "linux"))]
    println!("native GTK tests run on Linux only");
}

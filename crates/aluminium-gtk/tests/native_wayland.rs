//! What only a Wayland compositor shows: fractional scales, and
//! activation tokens.
//!
//! Fractional scaling: a compositor output at 125 % gives GTK a
//! fractional surface scale (1.25) while `Widget::scale_factor` says 2. The
//! backend must allocate (and check) against the fractional scale.
//!
//! Needs a running Sway (`SWAYSOCK` and `WAYLAND_DISPLAY` set; a headless
//! one does: `WLR_BACKENDS=headless sway`), whose output it rescales with
//! `swaymsg`. Without one it is skipped (it is not part of CI). The output
//! is `ALUMINIUM_SWAY_OUTPUT`, `HEADLESS-1` by default. The activation
//! token test also needs `wtype` (a headless Sway has no keyboard) and
//! Sway's default `focus_on_window_activation`, `urgent`, or `smart`.

#[cfg(target_os = "linux")]
#[path = "native/harness.rs"]
mod harness;

#[cfg(target_os = "linux")]
#[path = "native/tray.rs"]
#[allow(dead_code)]
mod tray;

#[cfg(target_os = "linux")]
mod wayland {
    use super::tray;
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::prelude::*;
    use aluminium_core::protocol::StatusItemId;
    use aluminium_core::view::StatusItem;
    use aluminium_core::{WidgetKind, WindowId};
    use aluminium_gtk::GtkTestDriver;
    use gtk4::prelude::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    const MAIN: WindowId = WindowId(1);

    /// The window's content canvas: the first one below `widget`.
    fn canvas_in(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
        if widget.type_().name() == "AluminiumCanvas" {
            return Some(widget.clone());
        }
        std::iter::successors(widget.first_child(), |w| w.next_sibling())
            .find_map(|child| canvas_in(&child))
    }

    fn set_output_scale(scale: f32) {
        let output =
            std::env::var("ALUMINIUM_SWAY_OUTPUT").unwrap_or_else(|_| "HEADLESS-1".to_owned());
        let result = std::process::Command::new("swaymsg")
            .args(["output", &output, "scale", &scale.to_string()])
            .output()
            .expect("swaymsg");
        assert!(result.status.success(), "{result:?}");
    }

    /// Run the app until `done` (5 s at most), or for all of `at_least` when
    /// it is to see that nothing happens. (`pump` returns when idle.)
    fn run(driver: &mut GtkTestDriver, at_least: Duration, done: impl Fn() -> bool) {
        let start = Instant::now();
        while start.elapsed() < at_least || (!done() && start.elapsed() < Duration::from_secs(5)) {
            driver.pump(Duration::from_millis(20));
        }
    }

    /// Set in a process that is the focused app, and the tray host that
    /// gives tokens: its window's title.
    pub const GIVER: &str = "ALUMINIUM_TOKEN_GIVER";

    /// The other app: a focused window that prints an activation token for
    /// each line it reads, as a tray host asks its compositor for one when
    /// the user clicks an item.
    pub fn give_tokens(title: &str) {
        gtk4::init().expect("GTK");
        let window = gtk4::Window::builder()
            .title(title)
            .default_width(200)
            .default_height(200)
            .build();
        window.present();
        let (ask, asked) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines() {
                if line.is_err() || ask.send(()).is_err() {
                    break;
                }
            }
        });
        let context = gtk4::glib::MainContext::default();
        loop {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(1));
            match asked.try_recv() {
                Ok(()) => {
                    let launch = gtk4::prelude::WidgetExt::display(&window).app_launch_context();
                    let app = gtk4::gio::AppInfo::create_from_commandline(
                        "true",
                        None,
                        gtk4::gio::AppInfoCreateFlags::SUPPORTS_STARTUP_NOTIFICATION,
                    )
                    .expect("an app");
                    let token = launch.startup_notify_id(Some(&app), &[]);
                    println!("{}", token.map(|t| t.to_string()).unwrap_or_default());
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn swaymsg(command: &str) {
        let result = std::process::Command::new("swaymsg")
            .arg(command)
            .output()
            .expect("swaymsg");
        assert!(result.status.success(), "{command}: {result:?}");
    }

    /// `focus()` from a tray click: the app has no input of its own to show
    /// for it, so it needs the token the tray host sends with the click.
    /// Without one the compositor leaves the focus where it is.
    pub fn focus_after_a_tray_click_uses_the_hosts_token() {
        use gtk4::glib::variant::ToVariant;
        use std::io::{BufRead, Write};
        const ITEM: StatusItemId = StatusItemId(1);
        let _watcher = tray::Watcher::start();
        let opened: Rc<RefCell<Option<aluminium_core::runtime::WindowHandle>>> = Rc::default();
        let (open, focus) = (opened.clone(), opened.clone());
        let mut driver = GtkTestDriver::new(
            App::new()
                .window(Window::new("First", || Text::new("first").into()).size(240.0, 160.0))
                .on_start(move |start| {
                    let window = Window::new("Wanted", || Text::new("wanted").into());
                    *open.borrow_mut() = Some(start.open_window(window.size(240.0, 160.0)));
                })
                .status_item(move || {
                    let focus = focus.clone();
                    StatusItem::new("Tray").on_click(move |_| {
                        if let Some(window) = &*focus.borrow() {
                            window.focus();
                        }
                    })
                }),
        )
        .expect("GTK driver");
        driver.pump(Duration::from_millis(400));
        let wanted = (1..=3)
            .filter_map(|id| driver.window(WindowId(id)))
            .find(|w| w.title().as_deref() == Some("Wanted"))
            .expect("the window");
        let mut other = std::process::Command::new(std::env::current_exe().expect("this binary"))
            .env(GIVER, "Other app")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("the other app");
        run(&mut driver, Duration::from_millis(500), || {
            !wanted.is_active()
        });
        swaymsg("[title=\"Other app\"] focus");
        // A key for it, its last input, from a keyboard that stays: a token
        // names the input and the focus it was asked with. (First a wait,
        // for the other app to take the new keyboard up.)
        let mut keyboard = std::process::Command::new("wtype")
            .args(["-s", "400", "x", "-s", "12000"])
            .spawn()
            .expect("wtype");
        run(&mut driver, Duration::from_millis(1000), || true);
        assert!(!wanted.is_active(), "the other app has the focus");

        let mut call = |method: &str, args: gtk4::glib::Variant| {
            driver
                .call_status_item(
                    ITEM,
                    "/StatusNotifierItem",
                    "org.kde.StatusNotifierItem",
                    method,
                    Some(args),
                )
                .expect("the item");
            run(&mut driver, Duration::from_millis(500), || true);
        };
        call("Activate", (0i32, 0i32).to_variant());
        assert!(
            !wanted.is_active(),
            "without a token the compositor refuses"
        );

        let mut pipe = other.stdin.take().expect("its stdin");
        writeln!(pipe).expect("asked");
        let mut token = String::new();
        std::io::BufReader::new(other.stdout.take().expect("its stdout"))
            .read_line(&mut token)
            .expect("a token");
        let token = token.trim().to_owned();
        println!("token {token:?}");
        assert!(!token.is_empty(), "the compositor gives a token");
        call("ProvideXdgActivationToken", (token,).to_variant());
        assert!(!wanted.is_active(), "a token alone does nothing");
        call("Activate", (0i32, 0i32).to_variant());
        run(&mut driver, Duration::ZERO, || wanted.is_active());
        let active = wanted.is_active();
        let _ = keyboard.kill();
        let _ = keyboard.wait();
        drop(pipe);
        let _ = other.wait();
        assert!(active, "focus() used the tray host's token");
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
        // The content alone: with libadwaita the header bar is in the
        // window's child too.
        let content = canvas_in(window.upcast_ref()).expect("the window's content");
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
        if let Ok(title) = std::env::var(wayland::GIVER) {
            return wayland::give_tokens(&title);
        }
        std::process::exit(harness::run(&[
            (
                "fractional_output_scales_allocate_against_the_surface_scale",
                wayland::fractional_output_scales_allocate_against_the_surface_scale,
            ),
            (
                "a_capture_is_in_device_pixels_at_a_fractional_scale",
                wayland::a_capture_is_in_device_pixels_at_a_fractional_scale,
            ),
            (
                "focus_after_a_tray_click_uses_the_hosts_token",
                wayland::focus_after_a_tray_click_uses_the_hosts_token,
            ),
        ]));
    }
    #[cfg(not(target_os = "linux"))]
    println!("native GTK tests run on Linux only");
}

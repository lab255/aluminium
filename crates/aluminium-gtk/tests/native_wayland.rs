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
//! token test and the focus ring's also need `wtype` (a headless Sway has no keyboard) and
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
    use aluminium_core::inspect::{BackendTestDriver, NativeAction};
    use aluminium_core::prelude::*;
    use aluminium_core::protocol::StatusItemId;
    use aluminium_core::view::{Popover, StatusItem};
    use aluminium_core::{FocusHandle, WidgetKind, WindowId};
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

    /// A status item's popover on Wayland: a client cannot place its
    /// windows, so the window is `Centered` (where the compositor puts
    /// it), whatever position the tray host gives; it closes when the
    /// compositor gives the focus to another window.
    pub fn a_status_items_popover_is_centred_and_closes_on_losing_focus() {
        use gtk4::glib::variant::ToVariant;
        const ITEM: StatusItemId = StatusItemId(1);
        let _watcher = tray::Watcher::start();
        let dismissed = Rc::new(std::cell::Cell::new(0));
        let d = dismissed.clone();
        let mut driver = GtkTestDriver::new(
            App::new()
                .quit_on_last_window_closed(false)
                .window(Window::new("Host", || Text::new("host").into()).size(240.0, 160.0))
                .status_item(move || {
                    let d = d.clone();
                    StatusItem::new("Tray").on_click(move |_| {
                        let d = d.clone();
                        Popover::new(|| Text::new("Details").into())
                            .size(240.0, 120.0)
                            .on_dismiss(move || d.set(d.get() + 1))
                            .show();
                    })
                }),
        )
        .expect("GTK driver");
        driver.pump(Duration::from_millis(400));
        driver
            .call_status_item(
                ITEM,
                "/StatusNotifierItem",
                "org.kde.StatusNotifierItem",
                "Activate",
                Some((600i32, 10i32).to_variant()),
            )
            .expect("the item");
        const PANEL: WindowId = WindowId(2);
        let mapped = {
            let start = Instant::now();
            while driver.status_popover_placement(PANEL).is_none()
                && start.elapsed() < Duration::from_secs(5)
            {
                driver.pump(Duration::from_millis(20));
            }
            driver.status_popover_placement(PANEL)
        };
        assert_eq!(
            mapped,
            Some(aluminium_gtk::StatusPopoverPlacement::Centered),
            "Wayland: where the compositor puts it"
        );
        assert_eq!(driver.window_origin(PANEL), None, "no X window to move");
        let panel = driver.window(PANEL).expect("the popover's window");
        // A headless Sway has no keyboard, and nothing is active without
        // one: a virtual keyboard that stays a while.
        let mut keyboard = std::process::Command::new("wtype")
            .args(["-s", "12000"])
            .spawn()
            .expect("wtype");
        run(&mut driver, Duration::from_millis(500), || true);
        // A tray host would send an activation token with the click; this
        // one has none to give, so the user focuses the window.
        swaymsg("[title=\"^Tray$\"] focus");
        run(&mut driver, Duration::ZERO, || panel.is_active());
        let focused = panel.is_active();
        swaymsg("[title=\"^Host$\"] focus");
        run(&mut driver, Duration::ZERO, || dismissed.get() == 1);
        let _ = keyboard.kill();
        let _ = keyboard.wait();
        assert!(focused, "focused");
        assert_eq!(dismissed.get(), 1, "losing the focus closed it");
        assert!(driver.window(PANEL).is_none());
    }

    /// A token belongs to the tray click it came with: item B is given one
    /// and clicked, and does nothing with it; item A, clicked next without a
    /// token, cannot bring its window forward with B's. Given its own, it
    /// can.
    pub fn a_tray_token_is_spent_by_its_own_click_only() {
        use gtk4::glib::variant::ToVariant;
        use std::io::{BufRead, Write};
        const A: StatusItemId = StatusItemId(1);
        const B: StatusItemId = StatusItemId(2);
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
                    StatusItem::new("A").on_click(move |_| {
                        if let Some(window) = &*focus.borrow() {
                            window.focus();
                        }
                    })
                })
                .status_item(|| StatusItem::new("B").on_click(|_| {})),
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
        let mut keyboard = std::process::Command::new("wtype")
            .args(["-s", "400", "x", "-s", "12000"])
            .spawn()
            .expect("wtype");
        run(&mut driver, Duration::from_millis(1000), || true);
        assert!(!wanted.is_active(), "the other app has the focus");
        let mut pipe = other.stdin.take().expect("its stdin");
        let mut tokens = std::io::BufReader::new(other.stdout.take().expect("its stdout"));
        let mut token = || {
            writeln!(pipe).expect("asked");
            let mut token = String::new();
            tokens.read_line(&mut token).expect("a token");
            let token = token.trim().to_owned();
            assert!(!token.is_empty(), "the compositor gives a token");
            token
        };
        let mut call = |item: StatusItemId, method: &str, args: gtk4::glib::Variant| {
            driver
                .call_status_item(
                    item,
                    "/StatusNotifierItem",
                    "org.kde.StatusNotifierItem",
                    method,
                    Some(args),
                )
                .expect("the item");
            run(&mut driver, Duration::from_millis(500), || true);
        };
        call(B, "ProvideXdgActivationToken", (token(),).to_variant());
        call(B, "Activate", (0i32, 0i32).to_variant());
        call(A, "Activate", (0i32, 0i32).to_variant());
        let stolen = wanted.is_active();
        call(A, "ProvideXdgActivationToken", (token(),).to_variant());
        call(A, "Activate", (0i32, 0i32).to_variant());
        run(&mut driver, Duration::ZERO, || wanted.is_active());
        let own = wanted.is_active();
        let _ = keyboard.kill();
        let _ = keyboard.wait();
        drop(pipe);
        let _ = other.wait();
        assert!(!stolen, "A used B's token");
        assert!(own, "A used its own token");
    }

    /// A popover on Wayland: placed below its anchor, above it when there is
    /// no room below, and inside its window through a resize; Tab and typing
    /// reach its field; a drop-down in it opens and takes its own Escape;
    /// Escape dismisses it, once. The keys are real (`wtype`). A headless
    /// Sway has no pointer, so a click outside is tested on X11 only
    /// (`native`, `popover_shows_on_its_preferred_edge…`).
    pub fn a_popover_keeps_its_contract() {
        let dismissed = Rc::new(std::cell::Cell::new(0));
        let count = dismissed.clone();
        let mut driver = GtkTestDriver::new(
            App::new().window(
                Window::new("Popover", move || {
                    let button = |label: &'static str| {
                        let anchor = FocusHandle::new();
                        let (a, count) = (anchor.clone(), count.clone());
                        Button::new(label).focus_handle(&anchor).on_click(move || {
                            let count = count.clone();
                            let content = || {
                                Column::new()
                                    .child(TextInput::new().width(120.0))
                                    .child(Select::new(["One", "Two"]).width(120.0))
                                    .into()
                            };
                            Popover::new(content)
                                .anchor(&a)
                                .on_dismiss(move || count.set(count.get() + 1))
                                .show();
                        })
                    };
                    Column::new()
                        .grow()
                        .child(button("Above"))
                        .child(Spacer::new())
                        .child(button("Below"))
                        .into()
                })
                .size(400.0, 300.0),
            ),
        )
        .expect("GTK driver");
        run(&mut driver, Duration::from_millis(400), || true);
        let window = driver.window(MAIN).expect("the window");
        let content = canvas_in(window.upcast_ref()).expect("its content");
        let bounds = |widget: &gtk4::Widget| widget.compute_bounds(&content).expect("bounds");
        let named = |driver: &GtkTestDriver, label: &str| {
            let id = driver
                .widgets()
                .into_iter()
                .map(|(id, _)| id)
                .find(|id| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(label));
            id.expect("the button")
        };
        let only = |driver: &GtkTestDriver, kind: WidgetKind| {
            let mut all = driver.widgets().into_iter().filter(|(_, k)| *k == kind);
            all.next().map(|(id, _)| id)
        };
        // Real keys, from a keyboard that comes and goes: a wait first, for
        // the app to take it up.
        let keys = |driver: &mut GtkTestDriver, args: &[&str]| {
            let mut wtype = std::process::Command::new("wtype")
                .args(["-s", "300"])
                .args(args)
                .args(["-s", "300"])
                .spawn()
                .expect("wtype");
            run(driver, Duration::from_millis(900), || true);
            assert!(wtype.wait().expect("wtype").success());
        };
        swaymsg("[title=\"^Popover$\"] floating enable");
        for (round, label) in ["Above", "Below"].into_iter().enumerate() {
            let anchor = named(&driver, label);
            driver.perform(anchor, NativeAction::Click);
            run(&mut driver, Duration::from_millis(300), || true);
            let field = only(&driver, WidgetKind::TextInput).expect("the popover's field");
            let field_widget = driver.native_widget(field).expect("a field");
            for (width, height) in [(400, 300), (520, 420), (320, 300)] {
                swaymsg(&format!(
                    "[title=\"^Popover$\"] resize set {width} {height}"
                ));
                run(&mut driver, Duration::from_millis(500), || true);
                let a = bounds(&driver.native_widget(anchor).expect("the anchor"));
                let f = bounds(&field_widget);
                let at = format!("{label} at {width}x{height}: {f:?}, its anchor {a:?}");
                if label == "Above" {
                    assert!(f.y() >= a.y() + a.height(), "below, {at}");
                } else {
                    assert!(f.y() + f.height() <= a.y(), "flipped, {at}");
                }
                // With the popover's 12 points of padding and the margin.
                assert!(
                    f.x() >= 20.0 && f.x() + f.width() <= content.width() as f32 - 20.0,
                    "inside, {at}"
                );
                assert!(
                    f.y() >= 20.0 && f.y() + f.height() <= content.height() as f32 - 20.0,
                    "inside, {at}"
                );
            }
            keys(&mut driver, &["-k", "Tab", "-s", "100", "hi"]);
            let typed = driver.snapshot(field).and_then(|s| s.text);
            assert_eq!(typed.as_deref(), Some("hi"), "Tab and typing reach it");
            let select = only(&driver, WidgetKind::Select).expect("the drop-down");
            let list = list_in(&driver.native_widget(select).expect("it")).expect("its list");
            keys(&mut driver, &["-k", "Tab", "-s", "100", "-k", "space"]);
            assert!(list.is_mapped(), "the drop-down's list is open");
            keys(&mut driver, &["-k", "Escape"]);
            assert!(!list.is_mapped(), "Escape closes the list");
            assert_eq!(dismissed.get(), round, "and only the list");
            keys(&mut driver, &["-k", "Escape"]);
            assert_eq!(dismissed.get(), round + 1, "then the popover, once");
            assert!(only(&driver, WidgetKind::TextInput).is_none(), "gone");
        }
    }

    /// The popup a drop-down shows its list in.
    fn list_in(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
        if widget.is::<gtk4::Popover>() {
            return Some(widget.clone());
        }
        std::iter::successors(widget.first_child(), |w| w.next_sibling())
            .find_map(|child| list_in(&child))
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

    fn type_key(key: &str) {
        let typed = std::process::Command::new("wtype")
            .args(["-k", key])
            .status()
            .expect("wtype");
        assert!(typed.success(), "wtype -k {key}");
    }

    /// The focus ring from real keys, at 125 %: round a rounded surface with
    /// nothing of it in the corner, then round a list's selected row.
    pub fn a_ring_follows_the_keyboard() {
        const GREY: Rgba = Rgba::rgb(200, 200, 200);
        let mut driver = GtkTestDriver::new(
            App::new().window(
                Window::new("Ring", || {
                    let row = |i: &u32| ListRow::new(format!("Row {i}"));
                    VStack::new()
                        .padding(40.0)
                        .gap(20.0)
                        .align(Align::Start)
                        .child(
                            Surface::new()
                                .background(GREY)
                                .corner_radius(16.0)
                                .width(120.0)
                                .height(40.0)
                                .on_click(|| {})
                                .focusable(true),
                        )
                        .child(
                            List::new(|| (0..3u32).collect::<Vec<_>>(), |i: &u32| *i, row)
                                .label("Rows")
                                .selection(signal(None::<u32>)),
                        )
                        .into()
                })
                .size(300.0, 300.0),
            ),
        )
        .expect("GTK driver");
        set_output_scale(1.25);
        // A keyboard that stays: the window is not active without one.
        let mut keyboard = std::process::Command::new("wtype")
            .args(["-s", "20000"])
            .spawn()
            .expect("wtype");
        run(&mut driver, Duration::from_millis(600), || true);
        assert_eq!(driver.scale(MAIN), Some(1.25), "the compositor's scale");
        assert_eq!(driver.focus_ring(), None, "nothing has the focus yet");

        type_key("Tab");
        run(&mut driver, Duration::from_millis(400), || true);
        let surface = driver.focused().expect("Tab focuses the surface");
        assert_eq!(driver.focus_ring(), Some(surface));
        let capture = driver.capture(MAIN).expect("a capture");
        let content = driver.content_root(MAIN).expect("the content");
        let widget = driver.native_widget(surface).expect("the surface");
        let at = widget.compute_bounds(&content).expect("bounds");
        let pixel = |x: f32, y: f32| {
            let device = |v: f32| (v * 1.25) as usize;
            capture
                .pixel(device(at.x() + x), device(at.y() + y))
                .expect("a pixel")
        };
        let grey = |c: Rgba| {
            [c.r, c.g, c.b].iter().all(|v| v.abs_diff(200) <= 12) // rounding
        };
        assert_eq!(pixel(0.5, 0.5).a, 0, "nothing in the corner");
        let arc = 16.0 - 15.0 * std::f32::consts::FRAC_1_SQRT_2;
        for (x, y, on) in [(60.0, 1.0, true), (arc, arc, true), (60.0, 4.0, false)] {
            let c = pixel(x, y);
            assert_eq!(!grey(c), on, "the ring at ({x}, {y}): {c:?}");
        }

        type_key("Tab");
        run(&mut driver, Duration::from_millis(400), || true);
        let list = driver.focused().expect("the list");
        assert_ne!(list, surface);
        assert_eq!(driver.focus_ring(), Some(list), "nothing is selected");
        type_key("Down");
        run(&mut driver, Duration::from_millis(400), || true);
        assert_eq!(driver.focused(), Some(list), "the list keeps the focus");
        let row = driver.focus_ring().expect("a ring");
        assert_ne!(row, list, "round the selected row");
        let _ = keyboard.kill();
        let _ = keyboard.wait();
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
                "a_tray_token_is_spent_by_its_own_click_only",
                wayland::a_tray_token_is_spent_by_its_own_click_only,
            ),
            (
                "a_popover_keeps_its_contract",
                wayland::a_popover_keeps_its_contract,
            ),
            (
                "a_capture_is_in_device_pixels_at_a_fractional_scale",
                wayland::a_capture_is_in_device_pixels_at_a_fractional_scale,
            ),
            (
                "a_ring_follows_the_keyboard",
                wayland::a_ring_follows_the_keyboard,
            ),
            (
                "focus_after_a_tray_click_uses_the_hosts_token",
                wayland::focus_after_a_tray_click_uses_the_hosts_token,
            ),
            (
                "a_status_items_popover_is_centred_and_closes_on_losing_focus",
                wayland::a_status_items_popover_is_centred_and_closes_on_losing_focus,
            ),
        ]));
    }
    #[cfg(not(target_os = "linux"))]
    println!("native GTK tests run on Linux only");
}

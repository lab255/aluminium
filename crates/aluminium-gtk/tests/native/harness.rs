//! A minimal main-thread test harness with display setup.

use std::io::{BufRead, BufReader};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

/// GLib warnings and criticals logged during the current case.
static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether the suite runs on an Xvfb it started itself, where touching the
/// display's clipboard disturbs nobody.
static PRIVATE_DISPLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the display is the harness's own Xvfb.
#[allow(dead_code)]
pub fn private_display() -> bool {
    PRIVATE_DISPLAY.load(std::sync::atomic::Ordering::Relaxed)
}

/// Take the warnings logged since the last call.
pub fn take_warnings() -> Vec<String> {
    std::mem::take(&mut *WARNINGS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Route GLib's structured log through a writer that records warnings and
/// criticals (GTK's allocation and sizing complaints among them) and still
/// prints everything as the default writer would.
fn capture_warnings() {
    use gtk4::glib;
    glib::log_set_writer_func(|level, fields| {
        if matches!(
            level,
            glib::LogLevel::Warning | glib::LogLevel::Critical | glib::LogLevel::Error
        ) {
            let field = |key: &str| {
                fields
                    .iter()
                    .find(|f| f.key() == key)
                    .and_then(|f| f.value_str())
                    .unwrap_or("")
                    .to_owned()
            };
            let line = format!("{}-{level:?}: {}", field("GLIB_DOMAIN"), field("MESSAGE"));
            WARNINGS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(line);
        }
        glib::log_writer_default(level, fields)
    });
}

/// A named test case.
pub type Case = (&'static str, fn());

/// Set to `1` to fail, rather than skip, when no display can be found.
const REQUIRE_DISPLAY_ENV: &str = "ALUMINIUM_GTK_REQUIRE_DISPLAY";

/// Run the cases whose names contain any of the command-line filters (all
/// of them without filters). Returns the process exit code.
pub fn run(cases: &[Case]) -> i32 {
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let require = std::env::var(REQUIRE_DISPLAY_ENV).is_ok_and(|v| v.trim() == "1");

    let _xvfb = match ensure_display() {
        Ok(xvfb) => xvfb,
        Err(why) => return skip_or_fail(require, &why),
    };
    let _bus = ensure_session_bus();
    if let Err(why) = probe_accessibility_bus() {
        // GTK would warn on every window that it cannot reach the bus
        // (unless a suite chose a backend itself).
        if std::env::var_os("GTK_A11Y").is_none() {
            std::env::set_var("GTK_A11Y", "none");
        }
        *A11Y_UNAVAILABLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
    }
    capture_warnings();
    // No GPU on virtual displays: GTK's GL renderers would fall back with
    // EGL warnings. The cairo renderer draws the same widgets.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    if let Err(e) = gtk4::init() {
        return skip_or_fail(require, &format!("GTK could not start: {e}"));
    }

    let selected: Vec<&Case> = cases
        .iter()
        .filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| name.contains(f.as_str())))
        .collect();
    println!("\nrunning {} native GTK tests", selected.len());
    let mut failed = Vec::new();
    let start = Instant::now();
    for (name, case) in &selected {
        let case_start = Instant::now();
        take_warnings();
        let outcome = catch_unwind(AssertUnwindSafe(case));
        let ms = case_start.elapsed().as_millis();
        // No case may make GTK complain: an allocation below a minimum, a
        // negative CSS size, a critical from misuse.
        let warnings = take_warnings();
        let outcome = outcome.and_then(|()| {
            if warnings.is_empty() {
                Ok(())
            } else {
                println!(
                    "{name} logged GLib warnings:\n    {}",
                    warnings.join("\n    ")
                );
                Err(Box::new("GLib warnings") as Box<dyn std::any::Any + Send>)
            }
        });
        match outcome {
            Ok(()) => println!("test {name} ... ok ({ms} ms)"),
            Err(_) => {
                println!("test {name} ... FAILED ({ms} ms)");
                failed.push(*name);
            }
        }
    }
    // Disconnect from the display before the private Xvfb is stopped:
    // otherwise Xlib's I/O error handler can end the process with status 1
    // when the server goes away under a connection still in use (WebKit's,
    // after a web view case).
    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::prelude::DisplayExt::close(&display);
    }
    println!(
        "\ntest result: {}. {} passed; {} failed; finished in {:.2}s\n",
        if failed.is_empty() { "ok" } else { "FAILED" },
        selected.len() - failed.len(),
        failed.len(),
        start.elapsed().as_secs_f64()
    );
    if failed.is_empty() {
        0
    } else {
        for name in failed {
            println!("    {name}");
        }
        1
    }
}

fn skip_or_fail(require: bool, why: &str) -> i32 {
    if require {
        eprintln!("native GTK tests: {why} ({REQUIRE_DISPLAY_ENV}=1, so this is a failure)");
        1
    } else {
        println!("native GTK tests skipped: {why}");
        0
    }
}

/// A private Xvfb server, stopped on drop.
pub struct Xvfb(Child);

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Why AT-SPI cannot be read, when it cannot.
static A11Y_UNAVAILABLE: Mutex<Option<String>> = Mutex::new(None);

/// For cases that read the accessibility tree over AT-SPI: `true` when
/// they can run. Otherwise they are skipped with the reason, or fail when a
/// display is required (`ALUMINIUM_GTK_REQUIRE_DISPLAY=1`, as in CI).
#[allow(dead_code)] // Not every test binary reads AT-SPI.
pub fn accessibility_bus_available() -> bool {
    let Some(why) = A11Y_UNAVAILABLE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    else {
        return true;
    };
    let require = std::env::var(REQUIRE_DISPLAY_ENV).is_ok_and(|v| v.trim() == "1");
    assert!(
        !require,
        "AT-SPI is unavailable ({REQUIRE_DISPLAY_ENV}=1): {why}"
    );
    println!("    skipped: AT-SPI is unavailable: {why}");
    false
}

/// Whether the session bus can start the AT-SPI bus (`at-spi2-core`).
fn probe_accessibility_bus() -> Result<(), String> {
    use gtk4::gio;
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return Err("no D-Bus session bus (install dbus)".into());
    }
    let session = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| format!("no D-Bus session bus: {e}"))?;
    let names = |method: &str| -> Vec<String> {
        session
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                method,
                None,
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|reply| reply.child_value(0).get::<Vec<String>>())
            .unwrap_or_default()
    };
    let bus = "org.a11y.Bus".to_owned();
    if names("ListNames").contains(&bus) || names("ListActivatableNames").contains(&bus) {
        Ok(())
    } else {
        Err("the session bus cannot start org.a11y.Bus (install at-spi2-core)".into())
    }
}

/// A private D-Bus session bus, stopped on drop.
pub struct SessionBus(Child);

impl Drop for SessionBus {
    fn drop(&mut self) {
        // GDBus raises SIGTERM when the session bus goes away (its default
        // exit-on-close), which would kill this process as the bus stops:
        // GDK holds a session-bus connection on Wayland.
        if let Ok(connection) =
            gtk4::gio::bus_get_sync(gtk4::gio::BusType::Session, gtk4::gio::Cancellable::NONE)
        {
            connection.set_exit_on_close(false);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The suite's own D-Bus session bus, as GLib's `GTestDBus` gives a test:
/// a private `dbus-daemon --session`, even inside a desktop session, so
/// the cases never see (or disturb) the desktop's services. The status
/// item cases own `org.kde.StatusNotifierWatcher` themselves and check
/// that nothing is exported without one; the accessibility cases read
/// GTK's tree over the AT-SPI bus this bus starts. Without `dbus-daemon`
/// the session's bus is used, if any (those cases may then fail with the
/// reason).
fn ensure_session_bus() -> Option<SessionBus> {
    let bus = start_private_bus();
    if bus.is_none() && std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
        println!("native GTK tests: no dbus-daemon; using the session's D-Bus bus");
    }
    bus
}

fn start_private_bus() -> Option<SessionBus> {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut line = String::new();
    let stdout = child.stdout.take().expect("piped stdout");
    let read = BufReader::new(stdout).read_line(&mut line);
    let address = line.trim();
    if read.is_err() || address.is_empty() {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address);
    // The desktop's accessibility bus would bypass this one.
    std::env::remove_var("AT_SPI_BUS_ADDRESS");
    println!("native GTK tests: started a private D-Bus session bus");
    Some(SessionBus(child))
}

/// Use the session's display, or start a private Xvfb.
fn ensure_display() -> Result<Option<Xvfb>, String> {
    if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Ok(None);
    }
    // `-displayfd 1` makes Xvfb pick a free display number and print it on
    // stdout once it accepts connections.
    let mut child = Command::new("Xvfb")
        .args([
            "-displayfd",
            "1",
            "-screen",
            "0",
            "1280x800x24",
            "-nolisten",
            "tcp",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("no DISPLAY, and Xvfb could not be started ({e})"))?;
    let mut line = String::new();
    let stdout = child.stdout.take().expect("piped stdout");
    let read = BufReader::new(stdout).read_line(&mut line);
    let display = line.trim();
    if read.is_err() || display.is_empty() {
        let _ = child.kill();
        let _ = child.wait();
        return Err("no DISPLAY, and Xvfb did not report a display".into());
    }
    std::env::set_var("DISPLAY", format!(":{display}"));
    println!("native GTK tests: started Xvfb on :{display}");
    PRIVATE_DISPLAY.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(Some(Xvfb(child)))
}

/// Move the X pointer to `(x, y)` on the root window, as a real mouse
/// would: the server generates the motion and crossing events GTK sees.
/// The suite always runs on X11 (its own Xvfb or `DISPLAY`), and GTK links
/// libX11 anyway, so this needs no extra crate.
#[allow(dead_code)] // Not every test binary moves the pointer.
pub fn warp_pointer(x: i32, y: i32) {
    use std::os::raw::{c_char, c_int, c_uint, c_ulong, c_void};
    #[link(name = "X11")]
    extern "C" {
        fn XOpenDisplay(name: *const c_char) -> *mut c_void;
        fn XDefaultRootWindow(display: *mut c_void) -> c_ulong;
        #[allow(clippy::too_many_arguments)]
        fn XWarpPointer(
            display: *mut c_void,
            src: c_ulong,
            dest: c_ulong,
            src_x: c_int,
            src_y: c_int,
            src_width: c_uint,
            src_height: c_uint,
            dest_x: c_int,
            dest_y: c_int,
        ) -> c_int;
        fn XSync(display: *mut c_void, discard: c_int) -> c_int;
        fn XCloseDisplay(display: *mut c_void) -> c_int;
    }
    // SAFETY: a private connection, used and closed on this thread; null
    // means the default display (`DISPLAY`).
    unsafe {
        let display = XOpenDisplay(std::ptr::null());
        assert!(!display.is_null(), "cannot open the X display");
        let root = XDefaultRootWindow(display);
        XWarpPointer(display, 0, root, 0, 0, 0, 0, x, y);
        XSync(display, 0);
        XCloseDisplay(display);
    }
}

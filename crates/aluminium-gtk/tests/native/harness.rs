//! A minimal main-thread test harness with display setup.

use std::io::{BufRead, BufReader};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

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
        let outcome = catch_unwind(AssertUnwindSafe(case));
        let ms = case_start.elapsed().as_millis();
        match outcome {
            Ok(()) => println!("test {name} ... ok ({ms} ms)"),
            Err(_) => {
                println!("test {name} ... FAILED ({ms} ms)");
                failed.push(*name);
            }
        }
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
    Ok(Some(Xvfb(child)))
}

/// Move the X pointer to `(x, y)` on the root window, as a real mouse
/// would: the server generates the motion and crossing events GTK sees.
/// The suite always runs on X11 (its own Xvfb or `DISPLAY`), and GTK links
/// libX11 anyway, so this needs no extra crate.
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

//! Checks that an example fits its minimum window with the platform's real
//! control and text metrics, not the headless heuristics: every widget sits
//! inside the page's window margin. Today this runs on GTK (Linux), whose
//! controls are the tallest of the three backends; elsewhere it reports a
//! skip. Shared by `calc-rs` and `colors-rs` (`tests/native_fit.rs`).
//!
//! Like aluminium-gtk's native suite, it uses the session's display or
//! starts a private Xvfb, and with `ALUMINIUM_GTK_REQUIRE_DISPLAY=1` (as in
//! CI) it fails rather than skips when it cannot.

use aluminium::App;

/// Run the check for `app` (its first window, at its minimum size) and exit
/// the process with the result. `name` labels the output.
pub fn run(name: &str, app: App) -> ! {
    #[cfg(target_os = "linux")]
    let code = gtk::run(name, app);
    #[cfg(not(target_os = "linux"))]
    let code = {
        drop(app);
        println!("{name}: native fit check skipped: it runs on GTK (Linux) only");
        0
    };
    std::process::exit(code)
}

#[cfg(target_os = "linux")]
mod gtk {
    use aluminium::inspect::BackendTestDriver;
    use aluminium::{App, Theme, WindowId};
    use aluminium_gtk::GtkTestDriver;
    use gtk4::prelude::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    const REQUIRE_DISPLAY_ENV: &str = "ALUMINIUM_GTK_REQUIRE_DISPLAY";

    pub fn run(name: &str, mut app: App) -> i32 {
        let require = std::env::var(REQUIRE_DISPLAY_ENV).is_ok_and(|v| v.trim() == "1");
        let _xvfb = match ensure_display() {
            Ok(xvfb) => xvfb,
            Err(why) => return skip_or_fail(name, require, &why),
        };
        // No accessibility bus or GPU is needed to measure frames.
        std::env::set_var("GTK_A11Y", "none");
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
        if let Err(e) = gtk4::init() {
            return skip_or_fail(name, require, &format!("GTK could not start: {e}"));
        }

        // Open the window at its minimum size.
        let spec = &mut app.windows[0];
        let (w, h) = (spec.min_width, spec.min_height);
        spec.width = w;
        spec.height = h;
        let mut driver = match GtkTestDriver::new(app) {
            Ok(driver) => driver,
            Err(e) => return skip_or_fail(name, require, &format!("GTK could not start: {e}")),
        };
        driver.pump(Duration::from_millis(500));

        let window = WindowId(1);
        // The core's content root: with libadwaita the window's child is
        // its dialog host, header bar included, so sizes and bounds are
        // both taken against the content root.
        let content_root = driver.content_root(window);
        let content = content_root
            .as_ref()
            .map(|root| (root.width() as f32, root.height() as f32));
        let margin = Theme::system().layout.window_margin;
        let mut problems = Vec::new();
        match content {
            Some((cw, ch)) if cw == w && ch == h => {}
            other => problems.push(format!("content area is {other:?}, not {w}x{h}")),
        }
        let mut checked = 0;
        // Each widget's bounds in the content area's coordinates, so a
        // widget nested in a themed control or a form's surface is placed
        // where it is drawn. Widgets that are not drawn (unmapped, as a
        // form's cells for presenters it is not using are) or have no
        // area are skipped.
        let Some(root) = content_root else {
            problems.push("the window has no content".into());
            return report(name, w, h, margin, checked, problems);
        };
        for (id, kind) in driver.widgets() {
            let Some(native) = driver.native_widget(id) else {
                continue;
            };
            if !native.is_drawable() {
                continue;
            }
            let Some(b) = native.compute_bounds(&root) else {
                continue;
            };
            let (left, right) = text_insets(kind, &native);
            let f = aluminium::Rect {
                x: b.x() + left,
                y: b.y(),
                width: b.width() - left - right,
                height: b.height(),
            };
            if f.width <= 0.0 || f.height <= 0.0 {
                continue;
            }
            // The page's own scroll view fills the content area; what it
            // holds is what keeps the margin.
            if kind == aluminium::WidgetKind::Scroll
                && (f.x, f.y, f.width, f.height) == (0.0, 0.0, w, h)
            {
                continue;
            }
            checked += 1;
            let inside = f.x >= margin - 0.5
                && f.y >= margin - 0.5
                && f.x + f.width <= w - margin + 0.5
                && f.y + f.height <= h - margin + 0.5;
            if !inside {
                problems.push(format!(
                    "{kind:?} {id:?} at {f:?} is outside the {margin}pt margin of {w}x{h}"
                ));
            }
        }
        report(name, w, h, margin, checked, problems)
    }

    /// How far inside its bounds a label starts and ends its text, by the
    /// padding GTK resolved for it. A label draws nothing there, and the
    /// layout stands it that far out so that its text keeps the margin.
    /// Every other control draws to its bounds.
    fn text_insets(kind: aluminium::WidgetKind, native: &gtk4::Widget) -> (f32, f32) {
        if kind != aluminium::WidgetKind::Label {
            return (0.0, 0.0);
        }
        // Deprecated, but the only way to read the computed padding.
        #[allow(deprecated)]
        let padding = native.style_context().padding();
        (f32::from(padding.left()), f32::from(padding.right()))
    }

    fn report(
        name: &str,
        w: f32,
        h: f32,
        margin: f32,
        checked: usize,
        mut problems: Vec<String>,
    ) -> i32 {
        if checked == 0 {
            problems.push("no widget was laid out".into());
        }
        if problems.is_empty() {
            println!("{name}: {checked} widgets fit {w}x{h} inside the {margin}pt margin on GTK");
            println!("test result: ok. 1 passed; 0 failed");
            0
        } else {
            println!("{name}: does not fit its minimum window on GTK:");
            for p in &problems {
                println!("    {p}");
            }
            println!("test result: FAILED. 0 passed; 1 failed");
            1
        }
    }

    fn skip_or_fail(name: &str, require: bool, why: &str) -> i32 {
        if require {
            eprintln!("{name}: native fit check: {why} ({REQUIRE_DISPLAY_ENV}=1, so this fails)");
            1
        } else {
            println!("{name}: native fit check skipped: {why}");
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

    /// Use the session's display, or start a private Xvfb (as
    /// aluminium-gtk's native harness does).
    fn ensure_display() -> Result<Option<Xvfb>, String> {
        if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Ok(None);
        }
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
        Ok(Some(Xvfb(child)))
    }
}

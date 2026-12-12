//! GTK 4: [`GtkTestDriver`] as a scenario driver.

use super::hooks::{hooked_methods, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::{Input, WindowAction};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, Event, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::time::{Duration, Instant};

impl DriverHooks for GtkTestDriver {}

/// How long a resize may take to round-trip through the X server.
const RESIZE_TIMEOUT: Duration = Duration::from_secs(5);

/// The GTK driver, with window actions through the `GtkWindow`.
pub struct NativeDriver {
    pub driver: GtkTestDriver,
    /// Cancels armed through the emulation of
    /// `respond_to_next_file_dialog(None)` (see
    /// [`NativeDriver::emulate_file_dialog_response`]).
    armed_cancels: usize,
    /// Whether file panel responses are emulated (the driver has no
    /// `respond_to_next_file_dialog`).
    emulating: bool,
}

/// Start `app` on GTK with the headless text measurer. Needs a display.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    Ok(started(driver))
}

/// [`launch`] with production metrics: Pango measures text, as the app
/// runs for a user. Its frames differ from the headless reference's, so a
/// target over it does not compare against a shadow (visual snapshots).
pub fn launch_production(app: App) -> Result<NativeDriver, String> {
    let driver = GtkTestDriver::new(app).map_err(|e| e.to_string())?;
    Ok(started(driver))
}

fn started(mut driver: GtkTestDriver) -> NativeDriver {
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    NativeDriver {
        driver,
        armed_cancels: 0,
        emulating: false,
    }
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
        self.cancel_opened_panels();
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.driver.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
    }
}

impl NativeDriver {
    /// Until `GtkTestDriver` has `respond_to_next_file_dialog` itself, arm
    /// a cancel with the hook it has: the next action's panel is cancelled
    /// through `cancel_file_dialogs` once it opens. Choosing paths needs
    /// the real hook, so `Some(paths)` falls through to it (and fails as a
    /// missing hook until it exists).
    fn emulate_file_dialog_response(&mut self, input: &Input) -> Option<Result<(), String>> {
        use super::hooks::{missing_hook_name, HookOutput as _};
        let Input::RespondToNextFileDialog(None) = input else {
            return None;
        };
        let real = self.driver.respond_to_next_file_dialog(None).into_hook();
        match real {
            Err(e) if missing_hook_name(&e).is_some() => {
                self.emulating = true;
                self.armed_cancels += 1;
                Some(Ok(()))
            }
            other => Some(other),
        }
    }

    /// While emulating: press Cancel on each panel that has opened, using
    /// up one armed response per panel. GTK's panel is not modal to the
    /// test, so it is answered once it is open, never by an action that
    /// opened none. A panel opened with nothing armed is cancelled too, as
    /// the hook's contract says.
    fn cancel_opened_panels(&mut self) {
        if !self.emulating {
            return;
        }
        let open = self.driver.open_file_dialogs();
        if open > 0 {
            self.armed_cancels = self.armed_cancels.saturating_sub(open);
            self.driver.cancel_file_dialogs();
            // The completions arrive on the next pump.
            self.driver.pump(Duration::from_millis(50));
        }
    }

    /// The content area of a window: the backend's root canvas. The
    /// window's child may wrap it (with a menu bar above it since WS-6C),
    /// so the canvas is found by type, breadth first; a window with no
    /// canvas falls back to its child, then to itself.
    fn content_size(window: &gtk4::ApplicationWindow) -> (f32, f32) {
        let size = |w: &gtk4::Widget| (w.width() as f32, w.height() as f32);
        match window.child() {
            Some(child) => find_by_type(&child, CANVAS_TYPE)
                .map(|canvas| size(&canvas))
                .unwrap_or_else(|| size(&child)),
            None => (window.width() as f32, window.height() as f32),
        }
    }
}

impl TestDriverExt for NativeDriver {
    /// Resize with `set_default_size` and wait for the window manager's
    /// answer to reach the core as `WindowResized`; close through
    /// `close-request`, as the window manager does.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        let Some(native) = self.driver.window(window) else {
            return;
        };
        match action {
            WindowAction::Resize { width, height } => {
                self.driver.clear_events();
                // The default size includes whatever sits above the canvas
                // (a menu bar since WS-6C), so add it: the content area is
                // what the core lays out and what the scenario asked for.
                let (extra_w, extra_h) = match native.child() {
                    Some(child) => {
                        let (cw, ch) = Self::content_size(&native);
                        (child.width() as f32 - cw, child.height() as f32 - ch)
                    }
                    None => (0.0, 0.0),
                };
                native.set_default_size(
                    (*width + extra_w.max(0.0)).round() as i32,
                    (*height + extra_h.max(0.0)).round() as i32,
                );
                let want = (*width, *height);
                let deadline = Instant::now() + RESIZE_TIMEOUT;
                while Instant::now() < deadline {
                    self.driver.pump(Duration::from_millis(20));
                    let resized = self.driver.events().iter().any(|e| {
                        matches!(e, Event::WindowResized { window: w, width, height }
                            if *w == window && (*width, *height) == want)
                    });
                    if resized {
                        break;
                    }
                }
            }
            WindowAction::RequestClose => self.driver.request_close(window),
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.driver.window(window) {
            Some(native) => {
                let (width, height) = Self::content_size(&native);
                WindowReadback::Native {
                    title: native.title().map(|t| t.to_string()).unwrap_or_default(),
                    width,
                    height,
                    open: native.is_visible(),
                }
            }
            None => WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            },
        }
    }

    /// Render the window through a `GtkWidgetPaintable` with its own GSK
    /// renderer (in process, nothing read back from the screen), at the
    /// surface's scale, cropped to the root canvas: the window paints its
    /// own background, so dark windows come out as they appear. The
    /// capture changes no state: focus stays where it is, and the caret,
    /// which blinks, is made transparent by a style provider installed for
    /// the capture only.
    fn capture(&mut self, window: WindowId) -> Result<crate::visual::Image, String> {
        let native = self
            .driver
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let display = gtk4::prelude::WidgetExt::display(&native);
        let caret = gtk4::CssProvider::new();
        caret.load_from_data("* { caret-color: transparent; }");
        gtk4::style_context_add_provider_for_display(
            &display,
            &caret,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
        self.driver.pump(Duration::from_millis(20));
        let image = render(&native);
        gtk4::style_context_remove_provider_for_display(&display, &caret);
        image
    }

    hooked_methods!(driver, before_input = emulate_file_dialog_response);
}

/// The window rendered in process (see [`GtkDriver`]'s `capture`).
fn render(native: &gtk4::ApplicationWindow) -> Result<crate::visual::Image, String> {
    use gtk4::{gdk, graphene};
    let canvas = native
        .child()
        .and_then(|child| find_by_type(&child, CANVAS_TYPE).or(Some(child)))
        .ok_or("the window has no content")?;
    let bounds = canvas
        .compute_bounds(native)
        .ok_or("the canvas is not inside its window")?;
    let scale = native.scale_factor().max(1) as f32;
    let paintable = gtk4::WidgetPaintable::new(Some(native));
    let snapshot = gtk4::Snapshot::new();
    snapshot.scale(scale, scale);
    paintable.snapshot(&snapshot, native.width() as f64, native.height() as f64);
    let node = snapshot.to_node().ok_or("the window painted nothing")?;
    let renderer = native.renderer().ok_or("the window has no renderer")?;
    let viewport = graphene::Rect::new(
        bounds.x() * scale,
        bounds.y() * scale,
        bounds.width() * scale,
        bounds.height() * scale,
    );
    let texture: gdk::Texture = renderer.render_texture(&node, Some(&viewport));
    let (w, h) = (texture.width() as usize, texture.height() as usize);
    let stride = w * 4;
    let mut data = vec![0u8; stride * h];
    // GDK_MEMORY_DEFAULT: B, G, R, A in memory, premultiplied.
    texture.download(&mut data, stride);
    let mut pixels = Vec::with_capacity(w * h * 4);
    for px in data.as_chunks::<4>().0 {
        let [b, g, r, a] = *px;
        let un = |c: u8| match a {
            0 => 0,
            a => ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8,
        };
        pixels.extend_from_slice(&[un(r), un(g), un(b), a]);
    }
    Ok(crate::visual::Image {
        width: w as u32,
        height: h as u32,
        scale,
        pixels,
    })
}

/// The GType name of the backend's canvas (`aluminium-gtk`'s
/// `linux/canvas.rs`), which every window's content and every surface's
/// content is laid out in.
const CANVAS_TYPE: &str = "AluminiumCanvas";

/// The first widget whose type is named `type_name`, at or under `widget`,
/// breadth first.
fn find_by_type(widget: &gtk4::Widget, type_name: &str) -> Option<gtk4::Widget> {
    let mut queue = std::collections::VecDeque::from([widget.clone()]);
    while let Some(w) = queue.pop_front() {
        if w.type_().name() == type_name {
            return Some(w);
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            queue.push_back(c);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a menu bar (WS-6C), the window's child is a vertical box: the
    /// menu bar, then the canvas. The search must find the widget of the
    /// canvas's type under the box, not stop at the box. A drawing area
    /// stands in for the canvas. Needs a display; skipped without one.
    #[test]
    fn the_root_canvas_is_found_under_a_menu_bar_box() {
        if gtk4::init().is_err() {
            eprintln!("no display: skipped");
            return;
        }
        let canvas = gtk4::DrawingArea::new();
        let menu_bar = gtk4::Label::new(Some("menu"));
        let layout = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        layout.append(&menu_bar);
        layout.append(&canvas);
        let found = find_by_type(layout.upcast_ref(), "GtkDrawingArea").expect("the canvas");
        assert_eq!(found, canvas.upcast::<gtk4::Widget>());
        assert!(find_by_type(menu_bar.upcast_ref(), "GtkDrawingArea").is_none());
    }
}

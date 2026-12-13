//! The resize probe: a test hook showing that a native window resize does
//! not wait for the app's JavaScript.
//!
//! A thread of its own sleeps, then queues a closure on the UI thread
//! through the app's [`UiHandle`]. The closure resizes the window as the
//! user would (`-[NSWindow setContentSize:]`, which runs the backend's
//! resize handling and the core's layout before it returns) and records,
//! in milliseconds since the Unix epoch, when the closure was queued, when
//! it started and when it finished, plus where a marker label sits before
//! and after. A test busy-loops in the app's worker across the probe and
//! checks that the resize finished, and the label moved, before the busy
//! loop ended.

use aluminium_core::UiHandle;

/// Milliseconds since the Unix epoch, comparable with JavaScript's
/// `Date.now()` and `performance.timeOrigin + performance.now()`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

#[cfg(target_os = "macos")]
pub(crate) fn start(
    id: u32,
    ui: UiHandle,
    title: String,
    width: f64,
    height: f64,
    delay_ms: u32,
    marker: String,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("aluminium-resize-probe".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(delay_ms)));
            let queued = now_ms();
            let posted = ui.run_on_ui(move || {
                let started = now_ms();
                let record = macos::resize(&title, width, height, &marker);
                let finished = now_ms();
                let record = match record {
                    Ok(r) => serde_json::json!({
                        "queued": queued,
                        "started": started,
                        "finished": finished,
                        "content": [r.content.0, r.content.1],
                        "markerBefore": r.before.map(|(x, y)| [x, y]),
                        "markerAfter": r.after.map(|(x, y)| [x, y]),
                    }),
                    Err(error) => serde_json::json!({ "error": error }),
                };
                crate::store_probe(id, record.to_string());
            });
            if posted.is_err() {
                crate::store_probe(id, r#"{"error":"the app was over"}"#.into());
            }
        })
        .map(drop)
        .map_err(|e| format!("cannot start the probe thread: {e}"))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn start(
    _id: u32,
    _ui: UiHandle,
    _title: String,
    _width: f64,
    _height: f64,
    _delay_ms: u32,
    _marker: String,
) -> Result<(), String> {
    Err("aluminium: the resize probe is implemented on macOS only".into())
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSTextField, NSView};
    use objc2_foundation::NSSize;

    pub(super) struct Resized {
        pub content: (f64, f64),
        pub before: Option<(f64, f64)>,
        pub after: Option<(f64, f64)>,
    }

    /// The window-space origin of the first text field showing `marker`
    /// under `view`.
    fn find_marker(view: &NSView, marker: &str) -> Option<(f64, f64)> {
        if let Some(field) = view.downcast_ref::<NSTextField>() {
            if field.stringValue().to_string() == marker {
                let frame = view.convertRect_toView(view.bounds(), None);
                return Some((frame.origin.x, frame.origin.y));
            }
        }
        let subviews = view.subviews();
        subviews
            .iter()
            .find_map(|child| find_marker(&child, marker))
    }

    pub(super) fn resize(
        title: &str,
        width: f64,
        height: f64,
        marker: &str,
    ) -> Result<Resized, String> {
        let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
        let app = NSApplication::sharedApplication(mtm);
        let window = app
            .windows()
            .iter()
            .find(|w| w.title().to_string() == title)
            .ok_or_else(|| format!("no window titled {title:?}"))?;
        let content: Retained<NSView> = window.contentView().ok_or("the window has no content")?;
        let before = find_marker(&content, marker);
        window.setContentSize(NSSize::new(width, height));
        let size = content.frame().size;
        let after = find_marker(&content, marker);
        Ok(Resized {
            content: (size.width, size.height),
            before,
            after,
        })
    }
}

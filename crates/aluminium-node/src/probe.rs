//! The resize probe: a test hook showing that a native window resize does
//! not wait for the app's JavaScript.
//!
//! The app's worker queues a closure on the UI thread through the app's
//! [`UiHandle`] from inside its busy loop, and goes on looping. The closure resizes the window as the
//! user would (`-[NSWindow setContentSize:]`, which runs the backend's
//! resize handling and the core's layout before it returns) and records,
//! in milliseconds since the Unix epoch, when the closure was queued, when
//! it started and when it finished, plus where a marker label sits (its
//! distance from the content's left and top edges) before and after. A test busy-loops in the app's worker across the probe and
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
    marker: String,
) -> Result<(), String> {
    let queued = now_ms();
    ui.run_on_ui(move || {
        let started = now_ms();
        let record = macos::resize(&title, width, height, &marker);
        let finished = now_ms();
        let record = match record {
            Ok(r) => serde_json::json!({
                "queued": queued,
                "started": started,
                "finished": finished,
                "contentBefore": [r.content_before.0, r.content_before.1],
                "content": [r.content.0, r.content.1],
                "markerBefore": r.before.map(|(x, y)| [x, y]),
                "markerAfter": r.after.map(|(x, y)| [x, y]),
            }),
            Err(error) => serde_json::json!({ "error": error }),
        };
        crate::store_probe(id, record.to_string());
    })
    .map_err(|_| "aluminium: the app is over".to_string())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn start(
    _id: u32,
    _ui: UiHandle,
    _title: String,
    _width: f64,
    _height: f64,
    _marker: String,
) -> Result<(), String> {
    Err("aluminium: the resize probe is implemented on macOS only".into())
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, Message};
    use objc2_app_kit::{NSApplication, NSTextField, NSView};
    use objc2_foundation::NSSize;

    pub(super) struct Resized {
        pub content_before: (f64, f64),
        pub content: (f64, f64),
        pub before: Option<(f64, f64)>,
        pub after: Option<(f64, f64)>,
    }

    /// The first text field showing `marker` under `view`.
    fn find_marker(view: &NSView, marker: &str) -> Option<Retained<NSView>> {
        if let Some(field) = view.downcast_ref::<NSTextField>() {
            if field.stringValue().to_string() == marker {
                return Some(view.retain());
            }
        }
        let subviews = view.subviews();
        subviews
            .iter()
            .find_map(|child| find_marker(&child, marker))
    }

    /// Where the marker sits in `content`, as `(left, top)`: its distance
    /// from the content's left and top edges, whichever way the content
    /// view is flipped.
    fn marker_position(content: &NSView, marker: &str) -> Option<(f64, f64)> {
        let field = find_marker(content, marker)?;
        let frame = field.convertRect_toView(field.bounds(), Some(content));
        let top = if content.isFlipped() {
            frame.origin.y
        } else {
            content.bounds().size.height - (frame.origin.y + frame.size.height)
        };
        Some((frame.origin.x, top))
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
        let before = marker_position(&content, marker);
        let start = content.frame().size;
        window.setContentSize(NSSize::new(start.width + width, start.height + height));
        let size = content.frame().size;
        let after = marker_position(&content, marker);
        Ok(Resized {
            content_before: (start.width, start.height),
            content: (size.width, size.height),
            before,
            after,
        })
    }
}

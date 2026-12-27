//! `Mutation::ScrollToVisible` ("Scroll to visible" in the contract).
//!
//! After the batch, every scroll view that contains the widget is scrolled
//! by the least distance that brings the widget's frame into view, from
//! the innermost out. The geometry is the core's (each widget's last
//! frame, in its canvas), so it holds before GTK has allocated the batch.
//! The scrolling itself waits for the window's next frame to be laid out,
//! so each scroll view's adjustment knows the new content size.

use super::native::Native;
use super::{Shared, WidgetId};
use aluminium_core::protocol::{NativeGeometry, Rect};
use gtk4::prelude::*;
use std::rc::Rc;

/// The core's questions about native widgets ([`NativeGeometry`]).
pub(super) struct GtkGeometry(pub(super) std::rc::Weak<Shared>);

impl NativeGeometry for GtkGeometry {
    /// The scrolled window's adjustments: their values are the content
    /// point at the viewport's top-left, `y` down, as the core's.
    fn scroll_offset(&self, scroll: WidgetId) -> Option<(f32, f32)> {
        let shared = self.0.upgrade()?;
        let state = shared.state.try_borrow().ok()?;
        match &state.widgets.get(&scroll)?.native {
            Native::Scroll { scrolled, .. } => Some((
                scrolled.hadjustment().value() as f32,
                scrolled.vadjustment().value() as f32,
            )),
            Native::Table(table) => Some(table.scroll_offset()),
            _ => None,
        }
    }
}

/// Scroll `id` into view once its window has laid out the current batch.
pub(super) fn scroll_to_visible(shared: &Rc<Shared>, id: WidgetId) {
    let Some(root) = shared
        .state
        .borrow()
        .widgets
        .get(&id)
        .map(|entry| entry.native.root())
    else {
        return;
    };
    let Some(clock) = root.frame_clock() else {
        // Not realized (no window yet): scroll now, as far as GTK lets.
        scroll_now(shared, id);
        return;
    };
    let weak = Rc::downgrade(shared);
    let handler: Rc<std::cell::Cell<Option<gtk4::glib::SignalHandlerId>>> = Rc::default();
    let slot = handler.clone();
    let id_clock = clock.clone();
    let connected = clock.connect_after_paint(move |_| {
        if let Some(handler) = slot.take() {
            id_clock.disconnect(handler);
        }
        if let Some(shared) = weak.upgrade() {
            scroll_now(&shared, id);
        }
    });
    handler.set(Some(connected));
    clock.request_phase(gtk4::gdk::FrameClockPhase::PAINT);
}

/// The least scroll that shows `[start, start + extent]` in a view at
/// `value` showing `page`, within `[0, max]`.
pub(crate) fn least_scroll(value: f64, page: f64, start: f64, extent: f64, max: f64) -> f64 {
    let end = start + extent;
    let target = if start < value {
        start
    } else if end > value + page {
        // Taller than the view: its start wins.
        (end - page).min(start)
    } else {
        value
    };
    target.clamp(0.0, max.max(0.0))
}

/// Scroll every scroll view containing `id`, innermost first.
fn scroll_now(shared: &Shared, id: WidgetId) {
    let state = shared.state.borrow();
    let Some(entry) = state.widgets.get(&id) else {
        return;
    };
    let Some(mut rect) = entry.frame else {
        return;
    };
    let mut container = entry.container.clone();
    // Walk up through the canvases: a scroll's content canvas scrolls, a
    // surface's offsets by the surface's frame, and a split view's pane by
    // the pane's place in it and the split view's frame.
    loop {
        let mut pane_origin = (0.0, 0.0);
        let owner = state.widgets.values().find(|w| match &w.native {
            Native::Scroll { content, .. } => content == &container,
            Native::Surface { canvas, .. } => canvas == &container,
            Native::Split(split) => (0..split.panes().len()).any(|i| {
                let found = split.pane(i).is_some_and(|pane| pane == container);
                if found {
                    if let Some(at) = split.pane(i).and_then(|p| split.canvas.frame_of(&p)) {
                        pane_origin = (at.x, at.y);
                    }
                }
                found
            }),
            _ => false,
        });
        let Some(owner) = owner else {
            break;
        };
        let Some(mut frame) = owner.frame else {
            break;
        };
        frame.x += pane_origin.0;
        frame.y += pane_origin.1;
        let (dx, dy) = match &owner.native {
            Native::Scroll { scrolled, .. } => {
                let v = scrolled.vadjustment();
                let max = v.upper() - v.page_size();
                let to = least_scroll(
                    v.value(),
                    v.page_size(),
                    f64::from(rect.y),
                    f64::from(rect.height),
                    max,
                );
                if to != v.value() {
                    v.set_value(to);
                }
                let h = scrolled.hadjustment();
                (h.value() as f32, to as f32)
            }
            _ => (0.0, 0.0),
        };
        rect = Rect::new(
            frame.x + rect.x - dx,
            frame.y + rect.y - dy,
            rect.width,
            rect.height,
        );
        container = owner.container.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::least_scroll;

    #[test]
    fn the_least_scroll_shows_the_rect() {
        // Already visible: unchanged.
        assert_eq!(least_scroll(100.0, 200.0, 150.0, 20.0, 1000.0), 100.0);
        // Above: its top at the top.
        assert_eq!(least_scroll(100.0, 200.0, 40.0, 20.0, 1000.0), 40.0);
        // Below: its bottom at the bottom.
        assert_eq!(least_scroll(100.0, 200.0, 400.0, 20.0, 1000.0), 220.0);
        // Taller than the view: its top.
        assert_eq!(least_scroll(0.0, 200.0, 400.0, 500.0, 1000.0), 400.0);
        // Clamped to the scrollable range.
        assert_eq!(least_scroll(0.0, 200.0, 950.0, 100.0, 800.0), 800.0);
    }
}

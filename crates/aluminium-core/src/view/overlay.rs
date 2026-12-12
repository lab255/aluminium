//! The overlay layer (WS-1 Phase D): views shown above a window's content
//! — popovers, banners, sheets drawn by the app — laid out against the
//! window and kept out of the content's flex layout.
//!
//! Each window has one overlay host, mounted after its content. Its native
//! widgets therefore come after the content's in native sibling order, so
//! they are drawn above it and get pointer events first (see "Z-order" in
//! `docs/BACKEND_CONTRACT.md`). The host and each overlay's wrapper are
//! virtual: where an overlay has no widget, the pointer reaches the
//! content beneath.

use super::{list_keyed, Column, ElementBuilder, Surface, View};
use crate::protocol::{Key, Rect, Size, SurfaceRole, WindowId};
use crate::reactive::{batch, signal, Signal};
use crate::runtime::FocusHandle;
use crate::style::{Align, Justify, Style};
use std::rc::Rc;

/// The gap between a popover and its anchor, in points.
pub const POPOVER_GAP: f32 = 6.0;
/// The margin overlays keep from the window's edges, in points.
const EDGE_MARGIN: f32 = 8.0;

/// Where an overlay sits in its window.
#[derive(Clone)]
#[non_exhaustive]
pub enum OverlayPlacement {
    /// Centred in the window, at its natural size.
    Center,
    /// Centred horizontally at the top (a banner, a toast).
    Top,
    /// Centred horizontally at the bottom.
    Bottom,
    /// Filling the window (a custom sheet or scrim).
    Fill,
    /// Next to a widget, on its `edge` side when there is room (the
    /// opposite side otherwise).
    Anchored { anchor: FocusHandle, edge: Edge },
}

/// A side of a widget, for anchoring popovers. Leading and trailing are
/// left and right in left-to-right layouts.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum Edge {
    Top,
    #[default]
    Bottom,
    Leading,
    Trailing,
}

/// One overlay on a window's layer.
#[derive(Clone)]
pub(crate) struct OverlayEntry {
    id: u64,
    /// The wrapper's style: absolute, placed for the overlay.
    style: Style,
    content: Rc<dyn Fn() -> View>,
}

/// A shown overlay: close it, or ask whether it is still shown.
#[derive(Clone)]
pub struct OverlayHandle {
    id: u64,
    entries: Signal<Vec<OverlayEntry>>,
    on_close: Option<Rc<dyn Fn()>>,
}

impl OverlayHandle {
    /// Take the overlay down (its widgets are destroyed). Runs the
    /// popover's `on_dismiss`, once. Does nothing once closed.
    pub fn close(&self) {
        let id = self.id;
        let mut removed = false;
        let _ = self.entries.try_update(|entries| {
            let before = entries.len();
            entries.retain(|e| e.id != id);
            removed = entries.len() != before;
        });
        if removed {
            if let Some(f) = &self.on_close {
                batch(|| f());
            }
        }
    }

    /// Whether the overlay is still shown.
    pub fn is_open(&self) -> bool {
        self.entries
            .try_with(|entries| entries.iter().any(|e| e.id == self.id))
            .unwrap_or(false)
    }
}

/// The window's overlay host, mounted after its content: an absolutely
/// positioned virtual layer filling the window, one keyed child per
/// overlay. Its entries signal is registered for [`show_overlay`].
pub(crate) fn overlay_host(window: WindowId) -> View {
    let entries: Signal<Vec<OverlayEntry>> = signal(Vec::new());
    let registered = crate::runtime::with_current_host(|host, _, handle| {
        host.presentation().chrome.overlays.insert(window, entries);
        handle
    });
    if let Some(handle) = registered {
        crate::reactive::on_cleanup(move || {
            handle(&mut |host| {
                host.presentation().chrome.overlays.remove(&window);
            });
        });
    }
    let mut layer = list_keyed(
        move || entries.get(),
        |e| e.id,
        |_, e| {
            let mut wrapper = Column::new().child((e.content)());
            wrapper.el_mut().style = e.style.clone();
            wrapper.into()
        },
    );
    // The layer fills the window, out of the content's flow; each overlay
    // is placed against it.
    if let super::ViewNode::Keyed(kv) = &mut layer.node {
        kv.style = fill_style();
    }
    layer
}

fn fill_style() -> Style {
    Style {
        absolute: Some([Some(0.0); 4]),
        ..Style::default()
    }
}

/// The wrapper style for `placement` in a window of `size`.
fn placement_style(placement: &OverlayPlacement, window: WindowId) -> Style {
    let mut style = fill_style();
    match placement {
        OverlayPlacement::Fill => style.align_items = Some(Align::Stretch),
        OverlayPlacement::Center => {
            style.justify_content = Some(Justify::Center);
            style.align_items = Some(Align::Center);
        }
        OverlayPlacement::Top => {
            style.justify_content = Some(Justify::Start);
            style.align_items = Some(Align::Center);
            style.padding.top = EDGE_MARGIN;
        }
        OverlayPlacement::Bottom => {
            style.justify_content = Some(Justify::End);
            style.align_items = Some(Align::Center);
            style.padding.bottom = EDGE_MARGIN;
        }
        OverlayPlacement::Anchored { anchor, edge } => {
            let geometry = anchor.widget().and_then(|id| {
                crate::runtime::with_current_host(|host, _, _| {
                    Some((host.widget_rect(id)?, host.window_size(window)?))
                })
                .flatten()
            });
            style.absolute = Some(match geometry {
                Some((rect, size)) => anchored_insets(rect, size, *edge),
                // Not mounted (or no layout yet): centred.
                None => {
                    style.justify_content = Some(Justify::Center);
                    style.align_items = Some(Align::Center);
                    [Some(0.0); 4]
                }
            });
        }
    }
    style
}

/// The insets placing a popover on `edge` of `anchor` in a window of
/// `size`, flipping to the opposite edge when the preferred side has less
/// than a third of the window and the other side has more room.
pub(crate) fn anchored_insets(anchor: Rect, size: Size, edge: Edge) -> [Option<f32>; 4] {
    let below = size.height - (anchor.y + anchor.height);
    let above = anchor.y;
    let after = size.width - (anchor.x + anchor.width);
    let before = anchor.x;
    let edge = match edge {
        Edge::Bottom if below < size.height / 3.0 && above > below => Edge::Top,
        Edge::Top if above < size.height / 3.0 && below > above => Edge::Bottom,
        Edge::Trailing if after < size.width / 3.0 && before > after => Edge::Leading,
        Edge::Leading if before < size.width / 3.0 && after > before => Edge::Trailing,
        other => other,
    };
    let x = anchor.x.max(EDGE_MARGIN);
    let y = anchor.y.max(EDGE_MARGIN);
    match edge {
        Edge::Bottom => [
            Some(x),
            Some(anchor.y + anchor.height + POPOVER_GAP),
            None,
            None,
        ],
        Edge::Top => [
            Some(x),
            None,
            None,
            Some(size.height - anchor.y + POPOVER_GAP),
        ],
        Edge::Trailing => [
            Some(anchor.x + anchor.width + POPOVER_GAP),
            Some(y),
            None,
            None,
        ],
        Edge::Leading => [
            None,
            Some(y),
            Some(size.width - anchor.x + POPOVER_GAP),
            None,
        ],
    }
}

/// Show `content` on the current window's overlay layer at `placement`.
/// Must be called while building a window or handling one of its events.
/// The overlay stays until [`OverlayHandle::close`] or its window closes.
pub fn show_overlay(
    placement: OverlayPlacement,
    content: impl Fn() -> View + 'static,
) -> OverlayHandle {
    try_show(placement, Rc::new(content), None)
        .expect("show_overlay() must be called while building a window or handling its events")
}

fn try_show(
    placement: OverlayPlacement,
    content: Rc<dyn Fn() -> View>,
    on_close: Option<Rc<dyn Fn()>>,
) -> Option<OverlayHandle> {
    let (window, entries, id) = crate::runtime::with_current_host(|host, window, _| {
        let window = window?;
        let chrome = &mut host.presentation().chrome;
        let entries = *chrome.overlays.get(&window)?;
        chrome.next_overlay += 1;
        Some((window, entries, chrome.next_overlay))
    })
    .flatten()?;
    let style = placement_style(&placement, window);
    entries.update(|list| list.push(OverlayEntry { id, style, content }));
    Some(OverlayHandle {
        id,
        entries,
        on_close,
    })
}

/// A popover: content in a platform-styled surface next to an anchor
/// widget, dismissed by a click outside it, by Escape, or by
/// [`OverlayHandle::close`].
///
/// ```no_run
/// use aluminium_core::view::{Button, Popover, Text};
/// use aluminium_core::FocusHandle;
/// let anchor = FocusHandle::new();
/// let a = anchor.clone();
/// let button = Button::new("Info")
///     .focus_handle(&anchor)
///     .on_click(move || {
///         Popover::new(|| Text::new("Details").into()).anchor(&a).show();
///     });
/// # let _ = button;
/// ```
pub struct Popover {
    content: Rc<dyn Fn() -> View>,
    anchor: Option<FocusHandle>,
    edge: Edge,
    on_dismiss: Option<Rc<dyn Fn()>>,
}

impl Popover {
    pub fn new(content: impl Fn() -> View + 'static) -> Self {
        Self {
            content: Rc::new(content),
            anchor: None,
            edge: Edge::Bottom,
            on_dismiss: None,
        }
    }

    /// The widget the popover points at (bound with `.focus_handle`).
    /// Without one it is centred in the window.
    pub fn anchor(mut self, anchor: &FocusHandle) -> Self {
        self.anchor = Some(anchor.clone());
        self
    }

    /// The anchor's side to show on (and so the arrow's edge) when there
    /// is room. Bottom by default.
    pub fn edge(mut self, edge: Edge) -> Self {
        self.edge = edge;
        self
    }

    /// Run `f` once when the popover goes, however it is dismissed.
    pub fn on_dismiss(mut self, f: impl Fn() + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(f));
        self
    }

    /// Show it on the current window's overlay layer.
    pub fn show(self) -> OverlayHandle {
        let Popover {
            content,
            anchor,
            edge,
            on_dismiss,
        } = self;
        let window = crate::runtime::with_current_host(|_, w, _| w)
            .flatten()
            .expect(
                "Popover::show() must be called while building a window or handling its events",
            );
        let placement = match anchor {
            Some(anchor) => OverlayPlacement::Anchored { anchor, edge },
            None => OverlayPlacement::Center,
        };
        let popover_style = placement_style(&placement, window);
        // The handle is known only after showing; the views reach it here.
        let slot: Rc<std::cell::RefCell<Option<OverlayHandle>>> = Rc::default();
        let dismiss = {
            let slot = slot.clone();
            move || {
                let handle = slot.borrow().clone();
                if let Some(handle) = handle {
                    handle.close();
                }
            }
        };
        let body: Rc<dyn Fn() -> View> = Rc::new(move || {
            let (outside, escape) = (dismiss.clone(), dismiss.clone());
            // A transparent scrim under the popover catches clicks outside.
            let mut scrim = Surface::new()
                .on_click(outside)
                .focusable(false)
                .a11y_hidden(true);
            scrim.el_mut().style = fill_style();
            let mut panel = Surface::new()
                .role(SurfaceRole::Popover)
                .padding(12.0)
                .on_key_down(move |key, _| {
                    if key == Key::Escape {
                        escape();
                    }
                })
                .autofocus()
                .child(content());
            let mut wrapper = Column::new().child({
                panel.el_mut().style.align_self = Some(Align::Start);
                panel
            });
            wrapper.el_mut().style = popover_style.clone();
            Column::new().grow().child(scrim).child(wrapper).into()
        });
        let handle = try_show(OverlayPlacement::Fill, body, on_dismiss)
            .expect("the window has an overlay layer");
        *slot.borrow_mut() = Some(handle.clone());
        handle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size = Size {
        width: 600.0,
        height: 400.0,
    };

    #[test]
    fn a_popover_sits_on_its_edge_of_the_anchor() {
        let anchor = Rect::new(200.0, 150.0, 80.0, 30.0);
        let g = POPOVER_GAP;
        assert_eq!(
            anchored_insets(anchor, WINDOW, Edge::Bottom),
            [Some(200.0), Some(180.0 + g), None, None]
        );
        assert_eq!(
            anchored_insets(anchor, WINDOW, Edge::Top),
            [Some(200.0), None, None, Some(250.0 + g)]
        );
        assert_eq!(
            anchored_insets(anchor, WINDOW, Edge::Trailing),
            [Some(280.0 + g), Some(150.0), None, None]
        );
        assert_eq!(
            anchored_insets(anchor, WINDOW, Edge::Leading),
            [None, Some(150.0), Some(400.0 + g), None]
        );
    }

    #[test]
    fn a_popover_flips_when_its_edge_has_no_room() {
        let near_bottom = Rect::new(10.0, 350.0, 80.0, 30.0);
        assert_eq!(
            anchored_insets(near_bottom, WINDOW, Edge::Bottom)[3],
            Some(50.0 + POPOVER_GAP),
            "shown above"
        );
        let near_right = Rect::new(560.0, 10.0, 30.0, 30.0);
        assert_eq!(
            anchored_insets(near_right, WINDOW, Edge::Trailing)[2],
            Some(40.0 + POPOVER_GAP),
            "shown before it"
        );
        // Room enough: kept.
        let middle = Rect::new(10.0, 100.0, 80.0, 30.0);
        assert!(anchored_insets(middle, WINDOW, Edge::Bottom)[1].is_some());
    }
}

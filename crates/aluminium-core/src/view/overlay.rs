//! The overlay layer (WS-1 Phase D): views shown above a window's content
//! — popovers, banners, sheets drawn by the app — laid out against the
//! window and kept out of the content's flex layout.
//!
//! Each window has one overlay layer, after its content in its root, so
//! overlay widgets come after the content's in native sibling order: they
//! are drawn above it and get pointer events first (see "Z-order" in
//! `docs/BACKEND_CONTRACT.md`). The layer and each overlay's wrappers are
//! virtual: where an overlay has no widget, the pointer reaches the content
//! beneath. Each overlay is built once, in its own scope, so showing or
//! closing one never rebuilds another (`runtime::overlay`).

use super::{Column, ElementBuilder, Row, Surface, View};
use crate::protocol::{ButtonRole, Key, Prop, Rect, Size, SurfaceRole, WindowId};
use crate::runtime::overlay::{mount_overlay, OverlayMount};
use crate::runtime::FocusHandle;
use crate::style::{Align, Dim, Justify, Style};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The gap between a popover and its anchor, in points.
pub const POPOVER_GAP: f32 = 6.0;
/// The margin overlays keep from the window's edges, in points.
const EDGE_MARGIN: f32 = 8.0;

/// The padding of a popover's panel, in points.
const POPOVER_PADDING: f32 = 12.0;

/// The width a popover's content can have in a window of `size` and stay
/// inside it.
pub(crate) fn popover_room(size: Size) -> f32 {
    (size.width - 2.0 * (EDGE_MARGIN + POPOVER_PADDING)).max(0.0)
}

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
    /// opposite side otherwise), and kept inside the window.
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

/// What dismisses a [`Popover`] or a [`Dialog`] besides the app and the
/// dialog's own buttons. Whatever is chosen, the content beneath stays
/// covered: a click outside never reaches it, and neither does Escape
/// (see [`Capabilities::surface_button_roles`]).
///
/// [`Dialog`]: crate::components::shell::Dialog
/// [`Capabilities::surface_button_roles`]: crate::Capabilities::surface_button_roles
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum Dismissal {
    /// A click outside it, or Escape.
    #[default]
    OutsideOrEscape,
    /// Escape only: a click outside does nothing.
    EscapeOnly,
    /// Neither: it stays until the app closes it or the user chooses one
    /// of a dialog's buttons. Give the user a way out.
    Explicit,
}

impl Dismissal {
    /// Whether a click outside dismisses.
    pub(crate) fn outside(self) -> bool {
        self == Self::OutsideOrEscape
    }

    /// Whether Escape dismisses.
    pub(crate) fn escape(self) -> bool {
        self != Self::Explicit
    }
}

/// Where keyboard focus goes when a [`Popover`] closes, however it closes,
/// if focus was still in it (or nowhere). Focus the app moved elsewhere
/// before the popover closed (a request in the same handler, or a widget
/// outside it) stays there, and a request from `on_dismiss` comes after
/// this one, so it wins.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum FocusOnClose {
    /// Back to the anchor, as a platform's own popover does; without an
    /// anchor, to the widget that had focus when the popover was shown.
    /// The default.
    #[default]
    Anchor,
    /// To this widget.
    To(FocusHandle),
    /// Nowhere: focus stays where closing the popover leaves it (on no
    /// widget, as its widgets are gone).
    Leave,
}

/// A surface that is not seen, nor found by the pointer, the keyboard's
/// focus or assistive apps, and runs `action` for the key of `role`:
/// Return or Escape, from any control in its window or modal surface.
pub(crate) fn key_surface(role: ButtonRole, action: impl Fn() + 'static) -> Surface {
    let mut surface = Surface::new()
        .focusable(false)
        .a11y_hidden(true)
        .on_click(action);
    // Out of the layout, with no size.
    surface.el_mut().style = absolute([None; 4]);
    surface.el_mut().push_static_prop(Prop::ButtonRole(role));
    surface
}

/// A shown overlay: close it, or ask whether it is still shown.
#[derive(Clone)]
pub struct OverlayHandle {
    mount: OverlayMount,
    on_close: Option<Rc<dyn Fn()>>,
    /// A popover's anchor and where focus goes when it closes.
    focus: Option<(Option<FocusHandle>, FocusOnClose)>,
    /// A status item's popover: its own window, not the overlay layer.
    window: Option<Rc<StatusPopover>>,
}

/// A status item's popover window, as its handle sees it.
#[derive(Default)]
struct StatusPopover {
    window: RefCell<Option<crate::runtime::WindowHandle>>,
    /// Closed by the handle, by the user or by the window going.
    closed: Cell<bool>,
}

impl OverlayHandle {
    /// Take the overlay down (its widgets are destroyed). A popover gives
    /// focus back ([`FocusOnClose`]) and runs its `on_dismiss`, once. Does
    /// nothing once closed.
    pub fn close(&self) {
        if let Some(popover) = &self.window {
            if !popover.closed.replace(true) {
                let window = popover.window.borrow().clone();
                if let Some(window) = window {
                    window.close();
                }
                if let Some(f) = &self.on_close {
                    crate::reactive::batch(|| f());
                }
            }
            return;
        }
        let refocus = self.mount.holds_focus();
        if self.mount.close() {
            if refocus {
                match &self.focus {
                    // Only to a widget mounted now: a request queued on an
                    // unbound handle would take focus later, from wherever
                    // the user has put it, when the widget remounts.
                    Some((Some(anchor), FocusOnClose::Anchor)) => anchor.focus_if_mounted(),
                    Some((None, FocusOnClose::Anchor)) => self.mount.refocus_opener(),
                    Some((_, FocusOnClose::To(target))) => target.focus_if_mounted(),
                    Some((_, FocusOnClose::Leave)) | None => {}
                }
            }
            if let Some(f) = &self.on_close {
                crate::reactive::batch(|| f());
            }
        }
    }

    /// Whether the keyboard focus is on something in it.
    pub(crate) fn has_focus(&self) -> bool {
        self.window.is_none() && self.mount.has_focus()
    }

    /// Whether the keyboard focus is on nothing, and nothing has asked for
    /// it, while the overlay is shown: what had it there is gone.
    pub(crate) fn lost_focus(&self) -> bool {
        self.window.is_none() && self.mount.holds_focus() && !self.mount.has_focus()
    }

    /// Whether the overlay is still shown.
    pub fn is_open(&self) -> bool {
        match &self.window {
            Some(popover) => !popover.closed.get(),
            None => self.mount.is_open(),
        }
    }
}

/// An absolutely positioned wrapper with `insets` (left, top, right,
/// bottom; `None` leaves an edge free).
fn absolute(insets: [Option<f32>; 4]) -> Style {
    Style {
        absolute: Some(insets),
        ..Style::default()
    }
}

fn fill() -> Style {
    absolute([Some(0.0); 4])
}

/// Where an anchored overlay goes: the region it may use, the side of the
/// anchor it is on, and how far along the region's free axis the anchor
/// starts.
pub(crate) struct Anchored {
    /// Insets of the region (left, top, right, bottom).
    pub insets: [Option<f32>; 4],
    pub edge: Edge,
    /// The anchor's offset along the region's other axis, from the region's
    /// start. The panel starts there unless it would leave the region.
    pub lead: f32,
}

/// The region for a popover on `edge` of `anchor` in a window of `size`,
/// flipping to the opposite edge when the preferred side has less than a
/// third of the window and the other side has more room. The region runs
/// from the anchor (plus the gap) to the window's margin, and spans the
/// window (less margins) along the other axis.
pub(crate) fn anchored(anchor: Rect, size: Size, edge: Edge) -> Anchored {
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
    anchored_on(anchor, size, edge)
}

/// Where a popover opens, and how high its content may be there.
pub(crate) struct PopoverFit {
    pub edge: Edge,
    anchor: FocusHandle,
    window: Option<WindowId>,
    size: Option<crate::Signal<Size>>,
    /// The height there is as it opens.
    height: Option<f32>,
}

impl PopoverFit {
    /// The edge of `anchor` where a popover whose content is `(width,
    /// height)` fits in the current window: below, above, or beside it
    /// (where it can move along the anchor's side). Where it fits nowhere,
    /// the higher of below and above.
    pub fn new(anchor: &FocusHandle, wanted: (f32, f32)) -> Self {
        let window = current_window();
        let placed = window.and_then(|window| anchor_rect(anchor, window));
        let at = placed.map(|(at, size)| anchored(at, size, fitting_edge(at, size, wanted)));
        PopoverFit {
            edge: at.as_ref().map_or(Edge::Bottom, |at| at.edge),
            anchor: anchor.clone(),
            window,
            size: window.and_then(window_size_signal),
            height: at
                .zip(placed)
                .map(|(at, (_, size))| content_height(&at, size)),
        }
    }

    /// The most height the popover's content can have and stay inside the
    /// window, `None` where that is not known. For a `restyle`, which it
    /// makes follow the window's size.
    pub fn height(self) -> impl Fn() -> Option<f32> {
        // The first run is the mount, when there is no time to lay the
        // tree out; see `place_anchored`.
        let mounted = Cell::new(false);
        move || {
            let size = self.size.map(|size| size.get());
            if !mounted.replace(true) {
                return self.height;
            }
            let at = anchor_geometry(&self.anchor, self.window?, self.edge)?;
            Some(content_height(&at, size?))
        }
    }
}

fn content_height(at: &Anchored, size: Size) -> f32 {
    let [_, top, _, bottom] = at.insets.map(|inset| inset.unwrap_or(0.0));
    (size.height - top - bottom - 2.0 * POPOVER_PADDING).max(0.0)
}

fn fitting_edge(at: Rect, size: Size, (width, height): (f32, f32)) -> Edge {
    let around = 2.0 * POPOVER_PADDING + EDGE_MARGIN;
    let (wide, high) = (width + around, height + around);
    let (below, after) = (
        size.height - (at.y + at.height),
        size.width - (at.x + at.width),
    );
    let beside = size.height >= high + EDGE_MARGIN;
    if below >= high + POPOVER_GAP {
        Edge::Bottom
    } else if at.y >= high + POPOVER_GAP {
        Edge::Top
    } else if beside && after >= wide + POPOVER_GAP {
        Edge::Trailing
    } else if beside && at.x >= wide + POPOVER_GAP {
        Edge::Leading
    } else if below >= at.y {
        Edge::Bottom
    } else {
        Edge::Top
    }
}

/// The region for a popover on `edge` of `anchor`, without flipping.
fn anchored_on(anchor: Rect, size: Size, edge: Edge) -> Anchored {
    let m = Some(EDGE_MARGIN);
    let (insets, lead) = match edge {
        Edge::Bottom => (
            [m, Some(anchor.y + anchor.height + POPOVER_GAP), m, m],
            anchor.x - EDGE_MARGIN,
        ),
        Edge::Top => (
            [m, m, m, Some(size.height - anchor.y + POPOVER_GAP)],
            anchor.x - EDGE_MARGIN,
        ),
        Edge::Trailing => (
            [Some(anchor.x + anchor.width + POPOVER_GAP), m, m, m],
            anchor.y - EDGE_MARGIN,
        ),
        Edge::Leading => (
            [m, m, Some(size.width - anchor.x + POPOVER_GAP), m],
            anchor.y - EDGE_MARGIN,
        ),
    };
    Anchored {
        insets,
        edge,
        lead: lead.max(0.0),
    }
}

/// Recomputes an anchored overlay's region from the layout as of now, on
/// the edge it opened on, or the opposite one while that has no room;
/// paired with the window's size signal, whose changes re-run it.
type Regeometry = (crate::Signal<Size>, Rc<dyn Fn() -> Option<Anchored>>);

/// `panel` placed in its region: after a spacer of `lead` along the free
/// axis that shrinks when the panel would otherwise leave the region, and
/// against the anchor along the other. With `regeometry`, the region and
/// the lead follow the anchor when the window resizes; the panel and its
/// content stay as they are.
fn place_anchored(panel: View, at: &Anchored, regeometry: Option<Regeometry>) -> View {
    let horizontal = matches!(at.edge, Edge::Top | Edge::Bottom);
    let mut spacer = Column::new();
    {
        let s = &mut spacer.el_mut().style;
        s.flex_shrink = 1.0;
        if horizontal {
            s.width = Dim::Px(at.lead);
            s.min_width = Dim::Px(0.0);
        } else {
            s.height = Dim::Px(at.lead);
            s.min_height = Dim::Px(0.0);
        }
    }
    if let Some(regeometry) = &regeometry {
        let (size, regeometry) = regeometry.clone();
        // The first run is the mount, already placed (and mid-mount, so no
        // time to lay the tree out); later runs follow a resize. Every run
        // reads the size, so each resize re-runs it.
        let mounted = Cell::new(false);
        spacer.el_mut().interaction.restyle = Some(Rc::new(move |s| {
            let _ = size.get();
            if !mounted.replace(true) {
                return;
            }
            if let Some(at) = regeometry() {
                if horizontal {
                    s.width = Dim::Px(at.lead);
                } else {
                    s.height = Dim::Px(at.lead);
                }
            }
        }));
    }
    let mut panel_box = Column::new().child(panel);
    panel_box.el_mut().style.flex_shrink = 0.0;
    let mut region = if horizontal {
        let mut row = Row::new().child(spacer).child(panel_box);
        row.el_mut().style.align_items = Some(Align::Start);
        Column::new().child(row)
    } else {
        Column::new().child(spacer).child(panel_box)
    };
    let against_anchor = |style: &mut Style, edge: Edge| match edge {
        Edge::Top => style.justify_content = Some(Justify::End),
        Edge::Bottom => style.justify_content = Some(Justify::Start),
        Edge::Leading => style.align_items = Some(Align::End),
        Edge::Trailing => style.align_items = Some(Align::Start),
    };
    let mut style = absolute(at.insets);
    against_anchor(&mut style, at.edge);
    region.el_mut().style = style;
    if let Some((size, regeometry)) = regeometry {
        let mounted = Cell::new(false);
        region.el_mut().interaction.restyle = Some(Rc::new(move |s| {
            let _ = size.get();
            if !mounted.replace(true) {
                return;
            }
            if let Some(at) = regeometry() {
                s.absolute = Some(at.insets);
                against_anchor(s, at.edge);
            }
        }));
    }
    region.into()
}

/// `content` placed in the window for `placement`. An anchored overlay
/// follows its anchor when `size` (the window's size signal) changes. One
/// known to be `wide` covers its anchor sooner than run past the window's
/// side.
fn place(
    content: View,
    placement: &OverlayPlacement,
    window: WindowId,
    size: Option<crate::Signal<Size>>,
    wide: f32,
) -> View {
    let mut style = fill();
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
            if let Some(at) = anchor_geometry(anchor, window, *edge) {
                let regeometry = size.map(|size| -> Regeometry {
                    let (anchor, edge) = (anchor.clone(), at.edge);
                    let now = move || {
                        let (rect, size) = anchor_rect(&anchor, window)?;
                        let mut at = anchored(rect, size, edge);
                        // The region's side at the anchor: left or right.
                        let side = match at.edge {
                            Edge::Trailing => 0,
                            Edge::Leading => 2,
                            _ => return Some(at),
                        };
                        let most = (size.width - EDGE_MARGIN - wide).max(EDGE_MARGIN);
                        at.insets[side] = at.insets[side].map(|inset| inset.min(most));
                        Some(at)
                    };
                    (size, Rc::new(now))
                });
                return place_anchored(content, &at, regeometry);
            }
            // Not mounted, or no layout yet (shown while the window is
            // built): centred.
            style.justify_content = Some(Justify::Center);
            style.align_items = Some(Align::Center);
        }
    }
    let mut wrapper = Column::new().child(content);
    wrapper.el_mut().style = style;
    wrapper.into()
}

fn anchor_geometry(anchor: &FocusHandle, window: WindowId, edge: Edge) -> Option<Anchored> {
    anchor_rect(anchor, window).map(|(rect, size)| anchored(rect, size, edge))
}

/// The anchor's box and the window's size, laid out as of now.
fn anchor_rect(anchor: &FocusHandle, window: WindowId) -> Option<(Rect, Size)> {
    let id = anchor.widget()?;
    crate::runtime::with_current_host(|host, _, _| {
        Some((host.widget_rect(id)?, host.window_size(window)?))
    })
    .flatten()
}

/// Whether the anchor is mounted, laid out and scrolled out of view.
fn anchor_scrolled_out(anchor: &FocusHandle) -> bool {
    let Some(id) = anchor.widget() else {
        return false;
    };
    crate::runtime::with_current_host(|host, _, _| host.widget_scrolled_out(id)).unwrap_or(false)
}

fn window_size_signal(window: WindowId) -> Option<crate::Signal<Size>> {
    crate::runtime::with_current_host(|host, _, _| host.window_size_signal(window)).flatten()
}

fn current_window() -> Option<WindowId> {
    crate::runtime::with_current_host(|_, window, _| window).flatten()
}

/// Show `content` on the current window's overlay layer at `placement`.
/// Call it while building a window (an anchored overlay is then centred,
/// as nothing is laid out yet) or handling one of its events. The overlay
/// stays until [`OverlayHandle::close`] or its window closes. Its content
/// is built once: a later overlay, or a change elsewhere, never rebuilds
/// it, so state created in `content` lasts as long as the overlay.
pub fn show_overlay(
    placement: OverlayPlacement,
    content: impl Fn() -> View + 'static,
) -> OverlayHandle {
    let window = current_window()
        .expect("show_overlay() must be called while building a window or handling its events");
    let size = window_size_signal(window);
    let body: Rc<dyn Fn() -> View> =
        Rc::new(move || place(content(), &placement, window, size, 0.0));
    let mount = mount_overlay(fill(), body).expect("the window has an overlay layer");
    OverlayHandle {
        mount,
        on_close: None,
        focus: None,
        window: None,
    }
}

/// Show `content` as a modal overlay on the current window: a dialog
/// drawn by the app. A transparent scrim under it takes the clicks meant
/// for the content beneath, and `content` sits in a modal surface
/// (`Prop::Modal`), so while it is shown Return, Escape and key
/// equivalents reach only the buttons inside it: the dialog's default
/// button beats the window's. Call it while building a window or handling
/// one of its events; close it with [`OverlayHandle::close`].
///
/// Needs [`Capabilities::modal_surfaces`](crate::Capabilities::modal_surfaces)
/// for the keyboard part; without it the core warns once and the overlay is
/// shown without it (the window's default and cancel buttons keep Return
/// and Escape). Focus is not trapped: give the dialog's first control
/// `.autofocus()`.
pub fn show_modal_overlay(
    placement: OverlayPlacement,
    content: impl Fn() -> View + 'static,
) -> OverlayHandle {
    let window = current_window().expect(
        "show_modal_overlay() must be called while building a window or handling its events",
    );
    let size = window_size_signal(window);
    let modal = super::chrome::supports(
        |c| c.modal_surfaces,
        "modal_surfaces",
        "keyboard modality for a modal overlay",
    );
    let body: Rc<dyn Fn() -> View> = Rc::new(move || {
        let mut scrim = Surface::new()
            .on_click(|| {})
            .focusable(false)
            .a11y_hidden(true);
        scrim.el_mut().style = fill();
        let mut dialog = Surface::new().child(content());
        // Filling, the dialog takes the whole layer, so a growing child
        // gets the window's height as it does under `show_overlay(Fill)`.
        if matches!(placement, OverlayPlacement::Fill) {
            dialog = dialog.grow();
        }
        if modal {
            dialog.el_mut().push_static_prop(Prop::Modal(true));
        }
        Column::new()
            .grow()
            .child(scrim)
            .child(place(dialog.into(), &placement, window, size, 0.0))
            .into()
    });
    let mount = mount_overlay(fill(), body).expect("the window has an overlay layer");
    OverlayHandle {
        mount,
        on_close: None,
        focus: None,
        window: None,
    }
}

/// A popover: content in a platform-styled surface next to an anchor
/// widget, dismissed by a click outside it, by Escape (from anywhere in
/// it, including a focused text field), or by [`OverlayHandle::close`].
/// [`Popover::dismissal`] changes the first two.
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
    dismissal: Dismissal,
    on_dismiss: Option<Rc<dyn Fn()>>,
    on_escape: Option<Rc<dyn Fn()>>,
    focus_on_close: FocusOnClose,
    size: (f32, f32),
    wide: f32,
}

/// The size of a status item's popover unless [`Popover::size`] says.
pub const STATUS_POPOVER_SIZE: (f32, f32) = (320.0, 240.0);

impl Popover {
    pub fn new(content: impl Fn() -> View + 'static) -> Self {
        Self {
            content: Rc::new(content),
            anchor: None,
            edge: Edge::Bottom,
            dismissal: Dismissal::default(),
            on_dismiss: None,
            on_escape: None,
            focus_on_close: FocusOnClose::default(),
            size: STATUS_POPOVER_SIZE,
            wide: 0.0,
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

    /// What dismisses it besides the app: a click outside and Escape by
    /// default.
    pub fn dismissal(mut self, dismissal: Dismissal) -> Self {
        self.dismissal = dismissal;
        self
    }

    /// Where focus goes when it closes: back to the anchor by default
    /// ([`FocusOnClose`]).
    pub fn focus_on_close(mut self, focus: FocusOnClose) -> Self {
        self.focus_on_close = focus;
        self
    }

    /// The size of a status item's popover, which is a window of its own
    /// ([`Popover::show`]); 320 by 240 points by default. A popover
    /// in a window sizes itself to its content and ignores this.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    /// Its content is `width` wide: beside its anchor, it stays inside a
    /// window that gets narrower while it is open.
    pub(crate) fn content_width(mut self, width: f32) -> Self {
        self.wide = width + 2.0 * POPOVER_PADDING;
        self
    }

    /// Run `f` once when the popover goes, however it is dismissed.
    pub fn on_dismiss(mut self, f: impl Fn() + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(f));
        self
    }

    /// Run `f` when Escape is what dismisses it, before
    /// [`on_dismiss`](Self::on_dismiss): a colour picker's flyout takes the
    /// user's change back then, and keeps it on a click outside. Not for a
    /// status item's popover.
    pub(crate) fn on_escape(mut self, f: impl Fn() + 'static) -> Self {
        self.on_escape = Some(Rc::new(f));
        self
    }

    /// Show it on the current window's overlay layer.
    ///
    /// From a status item's click handler, which has no window, it is the
    /// item's popover: a window of its own, of [`Popover::size`], hanging
    /// from the item ([`WindowPlacement::StatusItem`]). On a backend with
    /// [`Capabilities::status_item_popover`] (macOS) that window is a
    /// popover panel; elsewhere it is a small window near the item, with a
    /// close button when a click outside dismisses it. Either way it is
    /// dismissed as [`Popover::dismissal`] says, a click outside being the
    /// window losing the keyboard (a click in another window or app). When
    /// it closes, the keyboard goes back to the app that had it before;
    /// [`Popover::focus_on_close`] and the anchor do not apply. If the
    /// item moves or goes away while it is open, it stays where it opened.
    ///
    /// A popover whose anchor is scrolled out of view (outside the visible
    /// region of a scroll view it is in) does not open: one pointing at
    /// what the user cannot see is worse than none. The handle comes back
    /// closed, nothing is mounted (no scrim covers the window) and
    /// `on_dismiss` does not run. Scroll the anchor into view first
    /// ([`FocusHandle::scroll_to_visible`]) and show it once it is.
    ///
    /// [`WindowPlacement::StatusItem`]: crate::protocol::WindowPlacement::StatusItem
    /// [`Capabilities::status_item_popover`]: crate::Capabilities::status_item_popover
    pub fn show(self) -> OverlayHandle {
        let Popover {
            content,
            anchor,
            edge,
            dismissal,
            on_dismiss,
            on_escape,
            focus_on_close,
            size: window_size,
            wide,
        } = self;
        let anchor_focus = anchor.clone();
        let Some(window) = current_window() else {
            if let Some(item) = super::chrome::clicked_status_item() {
                return show_on_status_item(item, content, dismissal, on_dismiss, window_size);
            }
            // Outside any window and any status item's handler there is
            // nowhere to show it.
            eprintln!(
                "aluminium: Popover::show() outside a window's build or events, and outside a \
                 status item's click handler, shows nothing (popovers live in a window's \
                 overlay layer)"
            );
            return OverlayHandle {
                mount: OverlayMount::closed(),
                on_close: None,
                focus: None,
                window: None,
            };
        };
        // An anchor scrolled out of view: a popover pointing at what the
        // user cannot see is worse than none, so it does not open.
        if anchor.as_ref().is_some_and(anchor_scrolled_out) {
            return OverlayHandle {
                mount: OverlayMount::closed(),
                on_close: None,
                focus: None,
                window: None,
            };
        }
        let size = window_size_signal(window);
        let placement = match anchor {
            Some(anchor) => OverlayPlacement::Anchored { anchor, edge },
            None => OverlayPlacement::Center,
        };
        // A backend that takes a Cancel role on a surface sends Escape to
        // the scrim, wherever focus is in the popover; otherwise the panel
        // dismisses on Escape while it has focus itself.
        let roles = super::chrome::supports(
            |c| c.surface_button_roles,
            "surface_button_roles",
            "Escape dismissing a popover from any control in it",
        );
        // The handle is known only after showing; the views reach it here.
        let slot: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
        let dismiss = {
            let slot = slot.clone();
            move || {
                let handle = slot.borrow().clone();
                if let Some(handle) = handle {
                    handle.close();
                }
            }
        };
        let built = Rc::new(Cell::new(false));
        let body: Rc<dyn Fn() -> View> = Rc::new(move || {
            debug_assert!(!built.replace(true), "a popover is built once");
            let when = |dismisses: bool| {
                let dismiss = dismiss.clone();
                move || {
                    if dismisses {
                        dismiss();
                    }
                }
            };
            let outside = when(dismissal.outside());
            let escape = {
                let (dismiss, on_escape) = (when(dismissal.escape()), on_escape.clone());
                move || {
                    if let Some(f) = on_escape.as_ref().filter(|_| dismissal.escape()) {
                        crate::reactive::batch(|| f());
                    }
                    dismiss();
                }
            };
            // A transparent scrim under the popover catches clicks outside
            // (and, with the role, Escape).
            let mut scrim = Surface::new()
                .on_click(outside)
                .focusable(false)
                .a11y_hidden(true);
            scrim.el_mut().style = fill();
            // One surface has one action: where the click and the key
            // differ, Escape has a surface of its own.
            let shared = dismissal.outside() == dismissal.escape() && on_escape.is_none();
            let escape_surface =
                (roles && !shared).then(|| key_surface(ButtonRole::Cancel, escape.clone()));
            if roles && shared {
                scrim
                    .el_mut()
                    .push_static_prop(Prop::ButtonRole(ButtonRole::Cancel));
            }
            let mut panel = Surface::new()
                .role(SurfaceRole::Popover)
                .padding(POPOVER_PADDING)
                .autofocus()
                .child(content());
            panel = if roles {
                panel.focusable(true)
            } else {
                panel.on_key_down(move |key, _| {
                    if key == Key::Escape {
                        escape();
                    }
                })
            };
            let mut layer = Column::new().grow().child(scrim);
            if let Some(surface) = escape_surface {
                layer = layer.child(surface);
            }
            layer
                .child(place(panel.into(), &placement, window, size, wide))
                .into()
        });
        let mount = mount_overlay(fill(), body).expect("the window has an overlay layer");
        let handle = OverlayHandle {
            mount,
            on_close: on_dismiss,
            focus: Some((anchor_focus.clone(), focus_on_close)),
            window: None,
        };
        *slot.borrow_mut() = Some(handle.clone());
        // An anchor in a table's hosted cell: its row stays built while
        // the popover is open, though it scrolls out of view.
        if let Some(widget) = anchor_focus.and_then(|a| a.widget()) {
            let open = handle.clone();
            crate::runtime::hold_anchor(widget, Rc::new(move || open.is_open()));
        }
        handle
    }
}

/// A status item's popover: `content` in a window of its own hanging from
/// item `id` (see [`Popover::show`]).
fn show_on_status_item(
    id: crate::protocol::StatusItemId,
    content: Rc<dyn Fn() -> View>,
    dismissal: Dismissal,
    on_dismiss: Option<Rc<dyn Fn()>>,
    (width, height): (f32, f32),
) -> OverlayHandle {
    let (popover, roles) = crate::runtime::with_current_host(|host, _, _| {
        let caps = host.capabilities();
        (caps.status_item_popover, caps.surface_button_roles)
    })
    .unwrap_or((false, false));
    let state = Rc::new(StatusPopover::default());
    // The handle is known only after opening; the views reach it here.
    let slot: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let builder = {
        let (state, slot, on_dismiss) = (state.clone(), slot.clone(), on_dismiss.clone());
        move || -> View {
            // Closed by the user (the window lost the keyboard, its close
            // button) or by the app's quitting: the handle hears of it.
            let (state, on_dismiss) = (state.clone(), on_dismiss.clone());
            crate::reactive::on_cleanup(move || {
                if !state.closed.replace(true) {
                    if let Some(f) = on_dismiss {
                        crate::reactive::batch(|| f());
                    }
                }
            });
            let escape = {
                let slot = slot.clone();
                move || {
                    let handle = slot.borrow().clone();
                    if let Some(handle) = handle {
                        handle.close();
                    }
                }
            };
            let mut panel = Surface::new().padding(12.0).autofocus().child(content());
            panel.el_mut().style.flex_grow = 1.0;
            if popover {
                panel = panel.role(SurfaceRole::Popover);
            }
            let mut layer = Column::new().grow();
            if roles {
                panel = panel.focusable(true);
                if dismissal.escape() {
                    layer = layer.child(key_surface(ButtonRole::Cancel, escape));
                }
            } else if dismissal.escape() {
                panel = panel.on_key_down(move |key, _| {
                    if key == Key::Escape {
                        escape();
                    }
                });
            }
            layer.child(panel).into()
        }
    };
    let window = crate::app::Window::new(super::chrome::status_item_title(id), builder)
        .size(width, height)
        .resizable(false)
        .minimizable(false)
        .zoomable(false)
        // A click outside is the window losing the keyboard, which the
        // backend asks as a close: refused unless it dismisses.
        .closable(dismissal.outside())
        .activation(crate::protocol::WindowActivation::Always)
        .placement(crate::protocol::WindowPlacement::StatusItem { id });
    let handle = OverlayHandle {
        mount: OverlayMount::closed(),
        on_close: on_dismiss,
        focus: None,
        window: Some(state.clone()),
    };
    match crate::runtime::try_open_window(window) {
        Ok(window) => *state.window.borrow_mut() = Some(window),
        Err(error) => {
            eprintln!("aluminium: a status item's popover did not open: {error}");
            state.closed.set(true);
        }
    }
    *slot.borrow_mut() = Some(handle.clone());
    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size = Size {
        width: 600.0,
        height: 400.0,
    };

    #[test]
    fn a_popover_region_starts_past_the_anchor_on_its_edge() {
        let anchor = Rect::new(200.0, 150.0, 80.0, 30.0);
        let (g, m) = (POPOVER_GAP, Some(EDGE_MARGIN));
        let at = anchored(anchor, WINDOW, Edge::Bottom);
        assert_eq!(at.insets, [m, Some(180.0 + g), m, m]);
        assert_eq!(at.lead, 200.0 - EDGE_MARGIN);
        let at = anchored(anchor, WINDOW, Edge::Top);
        assert_eq!(at.insets, [m, m, m, Some(250.0 + g)]);
        let at = anchored(anchor, WINDOW, Edge::Trailing);
        assert_eq!(at.insets, [Some(280.0 + g), m, m, m]);
        assert_eq!(at.lead, 150.0 - EDGE_MARGIN);
        let at = anchored(anchor, WINDOW, Edge::Leading);
        assert_eq!(at.insets, [m, m, Some(400.0 + g), m]);
    }

    #[test]
    fn a_popover_flips_when_its_edge_has_no_room() {
        let near_bottom = Rect::new(10.0, 350.0, 80.0, 30.0);
        assert_eq!(anchored(near_bottom, WINDOW, Edge::Bottom).edge, Edge::Top);
        let near_right = Rect::new(560.0, 10.0, 30.0, 30.0);
        assert_eq!(
            anchored(near_right, WINDOW, Edge::Trailing).edge,
            Edge::Leading
        );
        let middle = Rect::new(10.0, 100.0, 80.0, 30.0);
        assert_eq!(anchored(middle, WINDOW, Edge::Bottom).edge, Edge::Bottom);
    }
}

//! `AluminiumCanvas`: the coordinate container every native parent uses.
//!
//! `GtkFixed` treats a child's size request as a lower bound: it allocates
//! each child the larger of the request and the child's own minimum, so a
//! control the core sized below its theme minimum overflows its frame and
//! overlaps its neighbours (finding C5). The canvas instead allocates each
//! child **exactly** the frame the core computed, measured or not, and clips
//! whatever the child draws outside it. Pointer hit testing is clipped the
//! same way (each child's overflow is hidden), so what takes a click is
//! what is visible there. The core owns layout; the canvas only executes it.
//!
//! The same widget serves every native parent:
//!
//! * the window root, whose own allocation is the window's content size
//!   (reported through [`Canvas::connect_resized`]);
//! * a `Scroll` widget's content, whose minimum height is the scrollable
//!   extent ([`Canvas::set_content_size`]);
//! * a `Surface`, which also paints a background, a border and a rounded
//!   clip ([`Canvas::set_surface_style`]) without shifting its children;
//! * the internal containers of composite widgets (radio rows, the switch
//!   wrapper), whose child frames the backend computes itself.
//!
//! **Order.** Children are kept in native sibling order, which the core
//! makes equal to document order ([`Canvas::put`] takes the sibling to go
//! before, [`Canvas::reorder`] moves one). GTK draws, picks and exposes
//! children to assistive technology in this order. Its default Tab
//! traversal does not follow it (it sorts by position on screen), so the
//! canvas implements `focus` itself: Tab and Shift-Tab walk the children in
//! sibling order, depth first, and a focusable canvas (a `Surface` with
//! `Focusable`) comes before its own children.
//!
//! **Fractional frames.** At a window scale above 1 the core snaps frame
//! edges to device pixels, so a frame can start or end on a fraction of a
//! logical pixel. GTK positions a child with a transform, which takes the
//! exact origin, but allocates whole logical pixels: a child gets the whole
//! logical pixels that cover its frame's device pixels ([`alloc_size`]),
//! and the paint clip is the exact frame, so what is drawn covers exactly
//! the frame's device pixels. A canvas child (a surface, a wrapper) takes
//! hits only inside its frame; a GTK control's hit area is its whole-pixel
//! allocation, which can reach up to one device pixel past a fractional
//! frame's far edge.

use super::shape::Shape;
use aluminium_core::protocol::{AccessibilityAction, AccessibilityActions, CornerRadii, Rect};
use aluminium_core::theme::Band;
use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::gsk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// How a `Surface` canvas paints itself. All colours are already resolved.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct SurfaceStyle {
    pub background: Option<gdk::RGBA>,
    pub border: Option<gdk::RGBA>,
    pub border_width: f32,
    /// Corner radii: top left, top right, bottom right, bottom left.
    pub radii: [f32; 4],
    /// The drop shadow, drawn by the parent canvas outside this one's
    /// bounds (this canvas clips to them).
    pub shadow: Option<ShadowStyle>,
}

/// A resolved drop shadow.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ShadowStyle {
    pub color: gdk::RGBA,
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
}

/// The rounded outline of a `width` × `height` box with `radii` (top left,
/// top right, bottom right, bottom left), fitted to it by the core's rule.
pub(crate) fn outline(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radii: [f32; 4],
) -> gsk::RoundedRect {
    let [tl, tr, br, bl] = radii;
    let fitted = CornerRadii::new(tl, tr, br, bl).fitted(width, height);
    let corner = |r: f32| graphene::Size::new(r, r);
    gsk::RoundedRect::new(
        graphene::Rect::new(x, y, width.max(0.0), height.max(0.0)),
        corner(fitted.top_left),
        corner(fitted.top_right),
        corner(fitted.bottom_right),
        corner(fitted.bottom_left),
    )
}

/// A focus ring to paint on a surface (`ring` says where and how).
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct RingPaint {
    /// Where it is among the children of the canvas, over them all, or
    /// `None` for round the surface itself, with the corners it has.
    pub spot: Option<RingSpot>,
    /// The ring, then its keyline.
    pub strokes: Vec<(Band, gdk::RGBA)>,
}

/// Where the ring of a control in a canvas is, in its coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct RingSpot {
    /// The ring's outer edge.
    pub frame: Rect,
    /// Its corners, as [`SurfaceStyle::radii`].
    pub radii: [f32; 4],
    /// What it is cut to, if that is not all of it.
    pub room: Option<Rect>,
}

impl RingPaint {
    /// Draw the ring of a control in the canvas.
    fn draw_spot(&self, snapshot: &gtk4::Snapshot, spot: &RingSpot) {
        if let Some(r) = spot.room {
            snapshot.push_clip(&graphene::Rect::new(r.x, r.y, r.width, r.height));
        }
        self.draw(snapshot, spot.frame, spot.radii);
        if spot.room.is_some() {
            snapshot.pop();
        }
    }

    fn draw(&self, snapshot: &gtk4::Snapshot, frame: Rect, radii: [f32; 4]) {
        let [tl, tr, br, bl] = radii;
        let radii = CornerRadii::new(tl, tr, br, bl).fitted(frame.width, frame.height);
        // A box smaller than a band is deep is all ring.
        let middle = (frame.width.min(frame.height) / 2.0).max(0.0);
        for (band, color) in &self.strokes {
            let depth = band.outer.clamp(0.0, middle);
            let width = band.width().min(middle - depth);
            if width <= 0.0 {
                continue;
            }
            let radii = radii.inset(depth);
            let outline = outline(
                frame.x + depth,
                frame.y + depth,
                frame.width - 2.0 * depth,
                frame.height - 2.0 * depth,
                [
                    radii.top_left,
                    radii.top_right,
                    radii.bottom_right,
                    radii.bottom_left,
                ],
            );
            snapshot.append_border(&outline, &[width; 4], &[*color; 4]);
        }
    }
}

/// The corners of a surface: its style's, or the stylesheet's for a role it
/// draws (`adw::ROLE_CSS_RULES`; libadwaita's `card`), which no longer has
/// an API to read them with.
fn corners(canvas: &Canvas, style: &SurfaceStyle) -> [f32; 4] {
    match crate::linux::adw::role_radius(canvas.upcast_ref()) {
        Some(radius) if style.radii == [0.0; 4] => [radius; 4],
        _ => style.radii,
    }
}

type ResizeHandler = std::rc::Rc<dyn Fn(i32, i32)>;

/// The scale `widget`'s surface renders at: fractional where the
/// compositor scales fractionally (GDK's surface `scale`, 1.25 at 125 %),
/// else the integer factor. Not `Widget::scale_factor`, which rounds a
/// fractional scale up (2 at 125 %).
pub(crate) fn surface_scale(widget: &impl IsA<gtk4::Widget>) -> f32 {
    let surface = widget.native().and_then(|native| native.surface());
    if let Some(surface) = surface {
        if surface.find_property("scale").is_some() {
            let scale = surface.property::<f64>("scale") as f32;
            if scale.is_finite() && scale > 0.0 {
                return scale;
            }
        }
    }
    widget.scale_factor().max(1) as f32
}

/// The whole logical pixels GTK allocates for a frame extent at `scale`
/// device pixels per point: the extent rounded to device pixels (the core
/// snaps frame edges to them), then the whole logical pixels that cover
/// it. At scale 1 that is the extent itself; at scale 2 a 10.5-pt extent
/// gets 11, and the paint clip keeps it to the frame's 21 device pixels.
pub(crate) fn alloc_size(extent: f32, scale: f32) -> i32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let device = (extent.max(0.0) * scale).round();
    (device / scale - 1e-3).ceil().max(0.0) as i32
}

/// How much of a child's frame height is painted: all of it, except for a
/// wrapping label with a line limit and no truncation, which GTK lays out
/// in full (it only honours `lines` while ellipsizing): that is clipped
/// after its last allowed line.
fn paint_height(widget: &gtk4::Widget, height: f32) -> f32 {
    let Some(label) = widget.downcast_ref::<gtk4::Label>() else {
        return height;
    };
    let lines = label.lines();
    if lines <= 0 || !label.wraps() || label.ellipsize() != gtk4::pango::EllipsizeMode::None {
        return height;
    }
    let layout = label.layout();
    if layout.line_count() <= lines {
        return height;
    }
    let mut iter = layout.iter();
    for _ in 1..lines {
        iter.next_line();
    }
    let (_, logical) = iter.line_extents();
    let (_, top) = label.layout_offsets();
    let bottom = top as f32 + (logical.y() + logical.height()) as f32 / gtk4::pango::SCALE as f32;
    bottom.clamp(0.0, height)
}

/// The direction of Tab, or of Shift-Tab.
pub(crate) fn tab(forward: bool) -> gtk4::DirectionType {
    match forward {
        true => gtk4::DirectionType::TabForward,
        false => gtk4::DirectionType::TabBackward,
    }
}

/// The action that presses a clickable surface, or one that offers that.
const PRESS_ACTION: &str = "surface.press";

/// What a surface offers besides (`Prop::AccessibilityActions`), under the
/// names assistive technology gets.
const SELECT_ACTIONS: [(&str, AccessibilityAction); 3] = [
    ("surface.select", AccessibilityAction::Select),
    (
        "surface.add-to-selection",
        AccessibilityAction::AddToSelection,
    ),
    (
        "surface.remove-from-selection",
        AccessibilityAction::RemoveFromSelection,
    ),
];

/// The name of the action for `action`.
pub(crate) fn action_name(action: AccessibilityAction) -> Option<&'static str> {
    let its = |(_, of): &&(&str, AccessibilityAction)| *of == action;
    match action {
        AccessibilityAction::Press => Some(PRESS_ACTION),
        _ => SELECT_ACTIONS.iter().find(its).map(|(name, _)| *name),
    }
}

type ActionHandler = std::rc::Rc<dyn Fn(AccessibilityAction)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        /// Each child's frame in this canvas's coordinate space.
        pub(super) frames: RefCell<HashMap<gtk4::Widget, Rect>>,
        /// Scrollable extent for a scroll-content canvas.
        pub(super) content_size: Cell<Option<(f32, f32)>>,
        /// `Some` for surfaces: painted below (background) and above
        /// (border) the children, which are clipped to the rounded bounds.
        pub(super) surface: Cell<Option<SurfaceStyle>>,
        pub(super) on_resize: RefCell<Option<ResizeHandler>>,
        pub(super) last_size: Cell<Option<(i32, i32)>>,
        /// The exact (fractional) frame size this canvas was given by its
        /// parent canvas, which bounds where it takes hits and what it
        /// paints: an outline round the whole-pixel allocation would have
        /// its far edges cut off by the frame.
        pub(super) exact_size: Cell<Option<(f32, f32)>>,
        /// Nothing in the canvas itself wants the pointer, only its children
        /// may ([`Canvas::set_pass_through`](super::Canvas::set_pass_through)).
        pub(super) pass_through: Cell<bool>,
        /// What the `surface.press` action does (a clickable surface).
        pub(super) on_press: RefCell<Option<std::rc::Rc<dyn Fn()>>>,
        /// What assistive technology may do (`AccessibilityActions`), and who
        /// hears of it.
        pub(super) actions: Cell<AccessibilityActions>,
        pub(super) on_action: RefCell<Option<ActionHandler>>,
        /// Disabled while it stays sensitive, to keep the keyboard (a
        /// focusable surface: a calendar's day the arrows reach).
        pub(super) disabled: Cell<bool>,
        /// A modal surface (`Prop::Modal`): Tab goes round inside it.
        pub(super) modal: Cell<bool>,
        /// The focus ring on this surface, and the surface with the focus
        /// (itself, or the list this is a row of): it shows while that one
        /// has `:focus-visible`, GTK's own answer to whether the keyboard
        /// or the pointer moved the focus.
        pub(super) ring: RefCell<Option<(RingPaint, glib::WeakRef<super::Canvas>)>>,
        /// The surface with this one's ring.
        pub(super) rung: glib::WeakRef<super::Canvas>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "AluminiumCanvas";
        type Type = super::Canvas;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("alu-canvas");
            klass.set_accessible_role(gtk4::AccessibleRole::Group);
            // A clickable surface's press, for assistive technology: GTK's
            // AT-SPI bridge offers a widget's enabled actions through the
            // Action interface, so `DoAction` clicks the surface.
            klass.install_action(PRESS_ACTION, None, |canvas, _, _| {
                if canvas.act(AccessibilityAction::Press) {
                    return;
                }
                let handler = canvas.imp().on_press.borrow().clone();
                if let Some(handler) = handler {
                    handler();
                }
            });
            for (name, action) in SELECT_ACTIONS {
                klass.install_action(name, None, move |canvas, _, _| {
                    canvas.act(action);
                });
            }
        }
    }

    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().action_set_enabled(PRESS_ACTION, false);
            for (name, _) in SELECT_ACTIONS {
                self.obj().action_set_enabled(name, false);
            }
        }

        fn dispose(&self) {
            self.on_press.borrow_mut().take();
            self.on_action.borrow_mut().take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
            self.frames.borrow_mut().clear();
            self.on_resize.borrow_mut().take();
        }
    }

    impl Canvas {
        /// Move the focus on from where it is in this canvas, or into it.
        /// `false` past its last stop.
        fn next_stop(&self, direction: gtk4::DirectionType, forward: bool) -> bool {
            let obj = self.obj();
            // A focusable canvas sits in the loop before its children.
            let own_stop = obj.is_focusable() && obj.is_sensitive();
            if obj.has_focus() {
                if !forward {
                    return false;
                }
            } else if forward && own_stop && obj.focus_child().is_none() {
                return obj.grab_focus();
            }
            let mut children = Vec::new();
            let mut child = obj.first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                children.push(widget);
            }
            if !forward {
                children.reverse();
            }
            // Continue after the child that holds focus; from the first
            // child when entering (or when this canvas itself has focus).
            let start = obj
                .focus_child()
                .and_then(|current| children.iter().position(|w| *w == current));
            let candidates = match start {
                Some(index) => {
                    // The focused child may still move focus within itself.
                    if children[index].child_focus(direction) {
                        return true;
                    }
                    &children[index + 1..]
                }
                None => &children[..],
            };
            for widget in candidates {
                if skipped(widget) {
                    continue;
                }
                if widget.child_focus(direction) {
                    return true;
                }
            }
            // Backwards, the canvas's own stop comes after its children.
            if !forward && own_stop && !obj.has_focus() {
                return obj.grab_focus();
            }
            false
        }
    }

    /// Focus the first stop in `widget` (the last one backwards), wherever
    /// the focus is now.
    pub(super) fn enter(
        widget: &gtk4::Widget,
        direction: gtk4::DirectionType,
        forward: bool,
    ) -> bool {
        if skipped(widget) {
            return false;
        }
        let canvas = widget.is::<super::Canvas>();
        let stop = || canvas && widget.is_focusable() && widget.is_sensitive();
        if forward && stop() {
            return widget.grab_focus();
        }
        if canvas || holds_a_canvas(widget) {
            let mut children: Vec<gtk4::Widget> = children(widget).collect();
            if !forward {
                children.reverse();
            }
            let mut children = children.iter();
            return children.any(|child| enter(child, direction, forward))
                || (!forward && stop() && widget.grab_focus());
        }
        widget.child_focus(direction)
    }

    fn children(widget: &gtk4::Widget) -> impl Iterator<Item = gtk4::Widget> {
        std::iter::successors(widget.first_child(), |w| w.next_sibling())
    }

    /// GTK's own container of canvases (a scroll view, a split view).
    fn holds_a_canvas(widget: &gtk4::Widget) -> bool {
        children(widget).any(|w| w.is::<super::Canvas>() || holds_a_canvas(&w))
    }

    /// Labels are never Tab stops (a selectable label is focusable in GTK,
    /// but not in the contract's loop), and a popover is a window of its own.
    fn skipped(widget: &gtk4::Widget) -> bool {
        widget.is::<gtk4::Label>() || widget.is::<gtk4::Popover>() || !widget.is_visible()
    }

    impl WidgetImpl for Canvas {
        fn state_flags_changed(&self, old: &gtk4::StateFlags) {
            self.parent_state_flags_changed(old);
            let changed = *old ^ self.obj().state_flags();
            if changed.contains(gtk4::StateFlags::FOCUS_VISIBLE) {
                if let Some(rung) = self.rung.upgrade() {
                    rung.queue_draw();
                }
            }
        }

        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn focus(&self, direction: gtk4::DirectionType) -> bool {
            let forward = match direction {
                gtk4::DirectionType::TabForward => true,
                gtk4::DirectionType::TabBackward => false,
                // Arrow-key focus movement keeps GTK's geometric search.
                _ => return self.parent_focus(direction),
            };
            if self.next_stop(direction, forward) {
                return true;
            }
            // Past a modal surface's last stop comes its first, not what is
            // behind it. The focus stays where it is if that is the only one.
            let obj = self.obj();
            let inside = obj.has_focus() || obj.focus_child().is_some();
            self.modal.get() && inside && {
                enter(obj.upcast_ref(), direction, forward);
                true
            }
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            // A canvas never asks for room on behalf of its children: their
            // sizes come from the core. Only a scroll-content canvas reports
            // its scrollable extent, so the viewport scrolls over it; its
            // horizontal minimum stays 0 (scrolling is vertical only).
            let (min, nat) = match (self.content_size.get(), orientation) {
                (Some((w, _)), gtk4::Orientation::Horizontal) => (0, w.ceil() as i32),
                (Some((_, h)), _) => {
                    let h = h.ceil() as i32;
                    (h, h)
                }
                (None, _) => (0, 0),
            };
            (min, nat, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            // The window root reports its size first, so the frames the core
            // answers with are already in place for the allocation below.
            if self.last_size.get() != Some((width, height)) {
                self.last_size.set(Some((width, height)));
                // Cloned out first: the handler re-enters the backend, which
                // may touch this canvas again.
                let handler = self.on_resize.borrow().clone();
                if let Some(handler) = handler {
                    handler(width, height);
                }
            }
            let obj = self.obj();
            let mut child = obj.first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                // A popover (a context menu) is positioned by GTK against
                // this canvas, and must be presented by it.
                if let Some(popover) = widget.downcast_ref::<gtk4::Popover>() {
                    popover.present();
                    continue;
                }
                // Hidden children are not allocated (GTK skips them).
                if !widget.should_layout() {
                    continue;
                }
                let frame = self.frames.borrow().get(&widget).copied();
                let frame = frame.unwrap_or_default();
                // GTK expects a measure before every allocation; the size
                // request cache makes repeat calls cheap.
                let (least, ..) = widget.measure(gtk4::Orientation::Horizontal, -1);
                if let Some(spin) = widget.downcast_ref::<gtk4::SpinButton>() {
                    crate::linux::number::allocated(spin, least);
                }
                let _ = widget.measure(gtk4::Orientation::Vertical, -1);
                let transform =
                    gsk::Transform::new().translate(&graphene::Point::new(frame.x, frame.y));
                let scale = surface_scale(&*obj);
                widget.allocate(
                    alloc_size(frame.width, scale),
                    alloc_size(frame.height, scale),
                    -1,
                    Some(transform),
                );
                // A canvas child takes hits only inside its frame, not in
                // the rest of its whole-pixel allocation.
                // Nor does it, or a shape, paint there.
                let exact = Some((frame.width, frame.height));
                if let Some(canvas) = widget.downcast_ref::<super::Canvas>() {
                    if canvas.imp().exact_size.replace(exact) != exact {
                        // GTK paints again by itself only for another
                        // allocation.
                        canvas.queue_draw();
                    }
                } else if let Some(shape) = widget.downcast_ref::<Shape>() {
                    shape.set_exact_size(exact);
                }
            }
        }

        // Asked once GTK has found no child at the point.
        fn contains(&self, x: f64, y: f64) -> bool {
            !self.pass_through.get() && self.obj().covers(x, y)
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let allocated = (obj.width() as f32, obj.height() as f32);
            let (width, height) = self.exact_size.get().unwrap_or(allocated);
            let bounds = graphene::Rect::new(0.0, 0.0, width, height);
            let surface = self.surface.get();
            let outline =
                surface.map(|s| super::outline(0.0, 0.0, bounds.width(), bounds.height(), s.radii));
            if let (Some(style), Some(outline)) = (surface, &outline) {
                // Children are clipped to the rounded bounds, and the
                // background shares the same clip.
                snapshot.push_rounded_clip(outline);
                if let Some(color) = style.background {
                    snapshot.append_color(&color, &bounds);
                }
            }
            let mut child = obj.first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                let Some(frame) = self.frames.borrow().get(&widget).copied() else {
                    continue;
                };
                // A child surface's shadow falls outside its frame, where
                // the child cannot draw: draw it here, under the child, at
                // the child's opacity.
                if let Some(canvas) = widget.downcast_ref::<super::Canvas>() {
                    let shadow = canvas
                        .imp()
                        .surface
                        .get()
                        .and_then(|s| Some((s.shadow?, s.radii)));
                    if let (Some((shadow, radii)), true) = (shadow, widget.should_layout()) {
                        let opacity = widget.opacity();
                        if opacity < 1.0 {
                            snapshot.push_opacity(opacity);
                        }
                        snapshot.append_outset_shadow(
                            &super::outline(frame.x, frame.y, frame.width, frame.height, radii),
                            &shadow.color,
                            shadow.dx,
                            shadow.dy,
                            0.0,
                            shadow.blur.max(0.0),
                        );
                        if opacity < 1.0 {
                            snapshot.pop();
                        }
                    }
                }
                // Whatever a child draws outside its frame is clipped: the
                // frame is the contract, not a hint. But the theme's own
                // shadow round a card or a popover is outside it by design,
                // and all of it is painted, however far it reaches: GTK
                // clips what is in such a surface to its outline, so
                // nothing else gets out.
                if crate::linux::adw::casts_own_shadow(&widget) {
                    obj.snapshot_child(&widget, snapshot);
                    continue;
                }
                snapshot.push_clip(&graphene::Rect::new(
                    frame.x,
                    frame.y,
                    frame.width.max(0.0),
                    paint_height(&widget, frame.height.max(0.0)),
                ));
                obj.snapshot_child(&widget, snapshot);
                snapshot.pop();
            }
            let ring = self.ring.borrow();
            let shown = |focused: &glib::WeakRef<super::Canvas>| {
                let visible = gtk4::StateFlags::FOCUS_VISIBLE;
                focused
                    .upgrade()
                    .is_some_and(|f| f.state_flags().contains(visible))
            };
            let ring = ring.as_ref().filter(|(_, focused)| shown(focused));
            // Over the children, and clipped as they are.
            if let Some((ring, spot)) = ring.and_then(|(r, _)| Some((r, r.spot.as_ref()?))) {
                ring.draw_spot(snapshot, spot);
            }
            if let (Some(style), Some(outline)) = (surface, &outline) {
                snapshot.pop();
                // The border is drawn on top of the children, inside the
                // bounds, so it never shifts or shrinks the content area.
                if let (Some(color), true) = (style.border, style.border_width > 0.0) {
                    let w = style.border_width;
                    snapshot.append_border(outline, &[w; 4], &[color; 4]);
                }
                // The focus ring is over everything.
                if let Some((ring, _)) = ring.filter(|(ring, _)| ring.spot.is_none()) {
                    let whole = Rect::new(0.0, 0.0, width, height);
                    ring.draw(snapshot, whole, corners(&obj, &style));
                }
            }
        }
    }
}

glib::wrapper! {
    /// See the module documentation.
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Canvas {
    /// Mark the canvas disabled to assistive technology, whatever its
    /// sensitivity ([`super::a11y::sync_disabled`]).
    pub(crate) fn set_disabled(&self, disabled: bool) {
        self.imp().disabled.set(disabled);
    }

    /// Focus its first stop, or its last one backwards. `false` with none.
    pub(crate) fn enter(&self, forward: bool) -> bool {
        let direction = tab(forward);
        imp::enter(self.upcast_ref(), direction, forward)
    }

    /// Keep Tab inside the canvas, or let it leave.
    pub(crate) fn set_modal(&self, modal: bool) {
        self.imp().modal.set(modal);
    }

    pub(crate) fn is_disabled(&self) -> bool {
        self.imp().disabled.get()
    }

    /// Show `ring` on this surface while `focused` has the keyboard's focus.
    pub(crate) fn put_ring(&self, ring: RingPaint, focused: &Canvas) {
        self.imp()
            .ring
            .replace(Some((ring, ObjectExt::downgrade(focused))));
        focused.imp().rung.set(Some(self));
        self.queue_draw();
    }

    /// Take the ring off that [`put_ring`](Self::put_ring) put on.
    pub(crate) fn take_ring_off(&self, focused: &Canvas) {
        self.imp().ring.take();
        focused.imp().rung.set(None);
        self.queue_draw();
    }
}

/// Subclasses of [`Canvas`] (only [`RangeCanvas`]): nothing to override.
pub(crate) trait CanvasImpl: WidgetImpl + ObjectSubclass<Type: IsA<Canvas>> {}

unsafe impl<T: CanvasImpl> IsSubclassable<T> for Canvas {}

/// What a range canvas does with a value assistive technology asks for.
pub(crate) type Adjust = Box<dyn Fn(f64)>;

mod range_imp {
    use super::*;

    /// A canvas that is an accessible range: GTK exports the AT-SPI Value
    /// interface (current, minimum and maximum value, from the accessible
    /// `value-*` properties) only for `GtkAccessibleRange` objects. Used
    /// for surfaces created with a range role (a themed slider, number
    /// input or progress indicator), so other canvases offer no Value.
    #[derive(Default)]
    pub struct RangeCanvas {
        pub(super) adjust: std::cell::OnceCell<Adjust>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RangeCanvas {
        const NAME: &'static str = "AluminiumRangeCanvas";
        type Type = super::RangeCanvas;
        type ParentType = super::Canvas;
        type Interfaces = (gtk4::AccessibleRange,);
    }

    impl ObjectImpl for RangeCanvas {}
    impl WidgetImpl for RangeCanvas {}
    impl CanvasImpl for RangeCanvas {}
    impl gtk4::subclass::accessible::AccessibleImpl for RangeCanvas {}

    impl gtk4::subclass::accessible_range::AccessibleRangeImpl for RangeCanvas {
        /// Assistive technology asks for a value. The value is the app's:
        /// the core hears of it, and sends the new one if the app takes it.
        ///
        /// Always `true`, also for a value that is refused: GTK (4.22)
        /// answers the D-Bus call of a range that says `false` with a
        /// failure and no error, on which GIO aborts the process.
        fn set_current_value(&self, value: f64) -> bool {
            if let Some(adjust) = self.adjust.get() {
                adjust(value);
            }
            true
        }
    }
}

glib::wrapper! {
    /// A [`Canvas`] that is a `GtkAccessibleRange` (see `range_imp`).
    pub struct RangeCanvas(ObjectSubclass<range_imp::RangeCanvas>)
        @extends Canvas, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::AccessibleRange, gtk4::Buildable,
            gtk4::ConstraintTarget;
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// A canvas with the accessible role `role` (fixed at construction).
    pub(crate) fn with_role(role: gtk4::AccessibleRole) -> Self {
        glib::Object::builder()
            .property("accessible-role", role)
            .build()
    }

    /// A canvas with the range role `role`, which assistive technology
    /// reads a value from (see [`RangeCanvas`]), and asks `adjust` to
    /// change.
    pub(crate) fn range_with_role(role: gtk4::AccessibleRole, adjust: Adjust) -> Self {
        let canvas = glib::Object::builder::<RangeCanvas>()
            .property("accessible-role", role)
            .build();
        let _ = canvas.imp().adjust.set(adjust);
        canvas.upcast()
    }

    /// Add `child` at `frame`, last.
    pub(crate) fn put(&self, child: &impl IsA<gtk4::Widget>, frame: Rect) {
        self.put_before(child, frame, None);
    }

    /// Add `child` at `frame`, immediately before the existing child
    /// `before` (last when `None`, or when `before` is not a child).
    pub(crate) fn put_before(
        &self,
        child: &impl IsA<gtk4::Widget>,
        frame: Rect,
        before: Option<&gtk4::Widget>,
    ) {
        let child = child.as_ref();
        self.imp().frames.borrow_mut().insert(child.clone(), frame);
        // GTK picks pointer targets in a child's overflow (a control taller
        // than its frame) unless the overflow is hidden. The child is
        // allocated exactly its frame, so this clips hit testing to the
        // frame, as `snapshot` clips painting.
        child.set_overflow(gtk4::Overflow::Hidden);
        let before = before.filter(|w| w.parent().as_ref() == Some(self.upcast_ref()));
        child.insert_before(self, before);
        self.queue_allocate();
    }

    /// Move the child `child` immediately before the child `before` (last
    /// when `None`). Its frame and state are unchanged.
    pub(crate) fn reorder(&self, child: &impl IsA<gtk4::Widget>, before: Option<&gtk4::Widget>) {
        let child = child.as_ref();
        if child.parent().as_ref() != Some(self.upcast_ref()) {
            return;
        }
        let before = before.filter(|w| w.parent().as_ref() == Some(self.upcast_ref()));
        if child.next_sibling().as_ref() == before && before.is_some() {
            return;
        }
        child.insert_before(self, before);
        self.queue_draw();
    }

    /// The children in sibling order (popovers left out).
    pub(crate) fn children(&self) -> Vec<gtk4::Widget> {
        let mut out = Vec::new();
        let mut child = self.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if !widget.is::<gtk4::Popover>() {
                out.push(widget);
            }
        }
        out
    }

    /// Parent `popover` (a context menu) to this canvas, which presents it
    /// on every allocation. It takes no frame and is drawn in its own
    /// surface; unparenting it removes it.
    pub(crate) fn add_popover(&self, popover: &impl IsA<gtk4::Popover>) {
        popover.as_ref().set_parent(self);
        self.queue_allocate();
    }

    /// Move and resize `child`. A no-op for a widget that is not a child.
    pub(crate) fn set_frame(&self, child: &impl IsA<gtk4::Widget>, frame: Rect) {
        let mut frames = self.imp().frames.borrow_mut();
        if let Some(slot) = frames.get_mut(child.as_ref()) {
            if *slot != frame {
                *slot = frame;
                drop(frames);
                self.queue_allocate();
                self.queue_draw();
            }
        }
    }

    /// The frame `child` was last given.
    pub(crate) fn frame_of(&self, child: &impl IsA<gtk4::Widget>) -> Option<Rect> {
        self.imp().frames.borrow().get(child.as_ref()).copied()
    }

    /// Remove `child`.
    pub(crate) fn remove(&self, child: &impl IsA<gtk4::Widget>) {
        let child = child.as_ref();
        if self.imp().frames.borrow_mut().remove(child).is_some() {
            child.unparent();
            self.queue_allocate();
        }
    }

    /// Set the scrollable extent of a scroll-content canvas.
    pub(crate) fn set_content_size(&self, width: f32, height: f32) {
        let imp = self.imp();
        if imp.content_size.get() != Some((width, height)) {
            imp.content_size.set(Some((width, height)));
            self.queue_resize();
        }
    }

    /// Turn this canvas into a surface painting `style`.
    pub(crate) fn set_surface_style(&self, style: SurfaceStyle) {
        let imp = self.imp();
        let old = imp.surface.replace(Some(style));
        if old != Some(style) {
            self.queue_draw();
            // The parent draws the shadow.
            if old.and_then(|s| s.shadow) != style.shadow {
                if let Some(parent) = self.parent() {
                    parent.queue_draw();
                }
            }
        }
    }

    /// The style on screen now (mid-animation, the interpolated one).
    pub(crate) fn surface_style(&self) -> Option<SurfaceStyle> {
        self.imp().surface.get()
    }

    /// Whether `(x, y)` is inside the canvas's frame.
    pub(crate) fn covers(&self, x: f64, y: f64) -> bool {
        let allocated = (self.width() as f32, self.height() as f32);
        let (w, h) = self.imp().exact_size.get().unwrap_or(allocated);
        x >= 0.0 && y >= 0.0 && x < f64::from(w) && y < f64::from(h)
    }

    /// Whether GTK looks beneath the canvas for what the pointer is over,
    /// where no child of it is: for a surface with no use for the pointer.
    pub(crate) fn set_pass_through(&self, pass: bool) {
        self.imp().pass_through.set(pass);
    }

    /// The handler the accessible press action runs, while one is set.
    pub(crate) fn press_handler(&self) -> Option<std::rc::Rc<dyn Fn()>> {
        self.imp().on_press.borrow().clone()
    }

    /// What pressing the surface through its accessible action does;
    /// `None` disables the action (the surface is not clickable).
    pub(crate) fn set_press_handler(&self, handler: Option<std::rc::Rc<dyn Fn()>>) {
        self.imp().on_press.replace(handler);
        self.sync_press_action();
    }

    /// What assistive technology may do with the surface, which `on_action`
    /// hears of.
    pub(crate) fn set_actions(&self, actions: AccessibilityActions, on_action: ActionHandler) {
        let before = self.imp().actions.replace(actions);
        self.imp().on_action.replace(Some(on_action));
        self.sync_press_action();
        for (name, action) in SELECT_ACTIONS {
            if before.offers(action) != actions.offers(action) {
                self.action_set_enabled(name, actions.offers(action));
            }
        }
    }

    /// Whether assistive technology may do anything with it that way.
    pub(crate) fn offers_actions(&self) -> bool {
        !self.imp().actions.get().is_empty()
    }

    fn sync_press_action(&self) {
        let offered = self.imp().actions.get().offers(AccessibilityAction::Press);
        let clicked = self.imp().on_press.borrow().is_some();
        self.action_set_enabled(PRESS_ACTION, offered || clicked);
    }

    /// Assistive technology asks for `action`. `false`: it is not offered.
    fn act(&self, action: AccessibilityAction) -> bool {
        let offered = self.imp().actions.get().offers(action);
        let handler = self.imp().on_action.borrow().clone();
        match handler.filter(|_| offered) {
            Some(handler) => {
                handler(action);
                true
            }
            None => false,
        }
    }

    /// Call `handler` with the canvas's size whenever its allocation
    /// changes, before the children are allocated.
    pub(crate) fn connect_resized(&self, handler: impl Fn(i32, i32) + 'static) {
        self.imp()
            .on_resize
            .replace(Some(std::rc::Rc::new(handler)));
    }
}

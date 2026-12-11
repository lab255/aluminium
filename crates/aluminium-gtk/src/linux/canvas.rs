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

use aluminium_core::protocol::Rect;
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
    pub radius: f32,
}

type ResizeHandler = std::rc::Rc<dyn Fn(i32, i32)>;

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
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "AluminiumCanvas";
        type Type = super::Canvas;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("alu-canvas");
            klass.set_accessible_role(gtk4::AccessibleRole::Group);
        }
    }

    impl ObjectImpl for Canvas {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
            self.frames.borrow_mut().clear();
            self.on_resize.borrow_mut().take();
        }
    }

    impl WidgetImpl for Canvas {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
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
                let frame = self.frames.borrow().get(&widget).copied();
                let frame = frame.unwrap_or_default();
                // GTK expects a measure before every allocation; the size
                // request cache makes repeat calls cheap.
                let _ = widget.measure(gtk4::Orientation::Horizontal, -1);
                let _ = widget.measure(gtk4::Orientation::Vertical, -1);
                let transform =
                    gsk::Transform::new().translate(&graphene::Point::new(frame.x, frame.y));
                widget.allocate(
                    frame.width.round().max(0.0) as i32,
                    frame.height.round().max(0.0) as i32,
                    -1,
                    Some(transform),
                );
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let bounds = graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32);
            let surface = self.surface.get();
            let outline = surface.map(|s| gsk::RoundedRect::from_rect(bounds, s.radius.max(0.0)));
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
                // Whatever a child draws outside its frame is clipped: the
                // frame is the contract, not a hint.
                snapshot.push_clip(&graphene::Rect::new(
                    frame.x,
                    frame.y,
                    frame.width.max(0.0),
                    frame.height.max(0.0),
                ));
                obj.snapshot_child(&widget, snapshot);
                snapshot.pop();
            }
            if let (Some(style), Some(outline)) = (surface, &outline) {
                snapshot.pop();
                // The border is drawn on top of the children, inside the
                // bounds, so it never shifts or shrinks the content area.
                if let (Some(color), true) = (style.border, style.border_width > 0.0) {
                    let w = style.border_width;
                    snapshot.append_border(outline, &[w; 4], &[color; 4]);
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

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Add `child` at `frame`.
    pub(crate) fn put(&self, child: &impl IsA<gtk4::Widget>, frame: Rect) {
        let child = child.as_ref();
        self.imp().frames.borrow_mut().insert(child.clone(), frame);
        // GTK picks pointer targets in a child's overflow (a control taller
        // than its frame) unless the overflow is hidden. The child is
        // allocated exactly its frame, so this clips hit testing to the
        // frame, as `snapshot` clips painting.
        child.set_overflow(gtk4::Overflow::Hidden);
        child.set_parent(self);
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
        if imp.surface.get() != Some(style) {
            imp.surface.set(Some(style));
            self.queue_draw();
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

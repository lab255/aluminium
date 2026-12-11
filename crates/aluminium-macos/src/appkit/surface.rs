//! `Surface`: a layer-backed container with background, border, corner
//! radius, material, and optional click and hover handling.

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use aluminium_core::protocol::{Event, Prop, WidgetId};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowOrderingMode,
};
use objc2_foundation::{ns_string, NSClassFromString, NSObjectProtocol, NSRect};

use super::app::Shared;
use super::color::{ns_color, set_layer_color, LayerColor};
use super::image::backing_layer;
use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_surface(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
) -> NativeWidget {
    let view = SurfaceView::new(mtm, shared, id);
    view.setWantsLayer(true);
    NativeWidget::Surface(view)
}

/// Apply a surface prop: background, border, corner radius, material, and
/// the click and hover capabilities. Other props do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let NativeWidget::Surface(view) = &entry.widget else {
        return;
    };
    match prop {
        Prop::Background(color) => {
            *view.ivars().background.borrow_mut() = Some(ns_color(color));
            view.refresh_colors();
        }
        Prop::BorderColor(color) => {
            *view.ivars().border.borrow_mut() = Some(ns_color(color));
            view.refresh_colors();
        }
        Prop::BorderWidth(width) => {
            if let Some(layer) = backing_layer(view) {
                let _: () = unsafe { msg_send![&*layer, setBorderWidth: f64::from(width)] };
            }
        }
        Prop::CornerRadius(radius) => {
            if let Some(layer) = backing_layer(view) {
                let _: () = unsafe { msg_send![&*layer, setCornerRadius: f64::from(radius)] };
                let _: () = unsafe { msg_send![&*layer, setMasksToBounds: true] };
            }
        }
        Prop::Material(value) => {
            // An unknown material keeps the current visual rather than
            // replacing it with a guess.
            if value.is_some_and(|m| ns_material(m).is_none()) {
                return;
            }
            view.ivars().material.set(value);
            view.update_visual();
        }
        Prop::Clickable(enabled) => view.set_clickable(enabled),
        Prop::Hoverable(enabled) => view.set_hoverable(enabled),
        _ => {}
    }
}

/// The visual-effect material for a protocol material (Glass falls back to
/// Popover where `NSGlassEffectView` is unavailable). `None` for a material
/// this backend does not know.
fn ns_material(material: aluminium_core::Material) -> Option<NSVisualEffectMaterial> {
    match material {
        aluminium_core::Material::Sidebar => Some(NSVisualEffectMaterial::Sidebar),
        aluminium_core::Material::Glass | aluminium_core::Material::Popover => {
            Some(NSVisualEffectMaterial::Popover)
        }
        other => {
            aluminium_core::unhandled!("appkit", "Material", &other);
            None
        }
    }
}

fn make_material_view(
    mtm: MainThreadMarker,
    material: aluminium_core::Material,
) -> Retained<NSView> {
    if material == aluminium_core::Material::Glass {
        if let Some(class) = NSClassFromString(ns_string!("NSGlassEffectView")) {
            // SAFETY: availability is checked at runtime; NSGlassEffectView
            // is an NSView subclass and supports the standard `new` family.
            let object: Retained<AnyObject> = unsafe { msg_send![class, new] };
            if let Ok(view) = object.downcast::<NSView>() {
                return view;
            }
        }
    }
    let effect = NSVisualEffectView::new(mtm);
    // apply_prop never stores an unknown material, so this is always Some.
    if let Some(ns) = ns_material(material) {
        effect.setMaterial(ns);
    }
    effect.setBlendingMode(if material == aluminium_core::Material::Sidebar {
        NSVisualEffectBlendingMode::BehindWindow
    } else {
        NSVisualEffectBlendingMode::WithinWindow
    });
    effect.setState(NSVisualEffectState::FollowsWindowActiveState);
    effect.into_super()
}

pub(super) struct SurfaceViewIvars {
    shared: Weak<Shared>,
    id: WidgetId,
    clickable: Cell<bool>,
    hoverable: Cell<bool>,
    pressed: Cell<bool>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
    /// The `Material` prop; `None` draws `background` on this view's layer.
    material: Cell<Option<aluminium_core::Material>>,
    /// The material's effect view, behind every child.
    effect: RefCell<Option<Retained<NSView>>>,
    /// With a material, a view above the effect that carries `background`
    /// as a tint.
    tint: RefCell<Option<Retained<NSView>>>,
    /// Background and border colours, kept as `NSColor`s so system colours
    /// can be resolved again when the appearance changes.
    background: RefCell<Option<Retained<NSColor>>>,
    border: RefCell<Option<Retained<NSColor>>>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumSurfaceView"]
    #[ivars = SurfaceViewIvars]
    pub(super) struct SurfaceView;

    unsafe impl NSObjectProtocol for SurfaceView {}

    impl SurfaceView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        /// Layers keep the static colours they were given; resolve the
        /// background and border again for the new appearance.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            self.refresh_colors();
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            if let Some(old) = self.ivars().tracking.borrow_mut().take() {
                self.removeTrackingArea(&old);
            }
            if !self.ivars().hoverable.get() {
                return;
            }
            let options = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    options,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&area);
            *self.ivars().tracking.borrow_mut() = Some(area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) { self.dispatch_hover(true); }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) { self.dispatch_hover(false); }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if self.ivars().clickable.get() {
                self.ivars().pressed.set(true);
            } else {
                let _: () = unsafe { msg_send![super(self), mouseDown: _event] };
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            if !self.ivars().clickable.get() {
                let _: () = unsafe { msg_send![super(self), mouseUp: _event] };
                return;
            }
            if !self.ivars().pressed.replace(false) { return; }
            let point = self.convertPoint_fromView(_event.locationInWindow(), None);
            let bounds = self.bounds();
            if point.x < bounds.origin.x || point.y < bounds.origin.y
                || point.x > bounds.origin.x + bounds.size.width
                || point.y > bounds.origin.y + bounds.size.height
            { return; }
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.dispatch(Event::Clicked { id: self.ivars().id });
            }
        }
    }
);

impl SurfaceView {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SurfaceViewIvars {
            shared,
            id,
            clickable: Cell::new(false),
            hoverable: Cell::new(false),
            pressed: Cell::new(false),
            tracking: RefCell::new(None),
            material: Cell::new(None),
            effect: RefCell::new(None),
            tint: RefCell::new(None),
            background: RefCell::new(None),
            border: RefCell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// Rebuild the material's views for the `material` ivar.
    fn update_visual(&self) {
        let old_effect = self.ivars().effect.borrow_mut().take();
        let old_tint = self.ivars().tint.borrow_mut().take();
        for old in old_effect.iter().chain(&old_tint) {
            old.removeFromSuperview();
        }
        if let Some(material) = self.ivars().material.get() {
            let effect = make_material_view(self.mtm(), material);
            fill(self, &effect);
            effect.setWantsLayer(true);
            // Keep the material behind every Surface child, including when
            // Material changes after children already exist.
            self.addSubview_positioned_relativeTo(&effect, NSWindowOrderingMode::Below, None);
            let tint = NSView::new(self.mtm());
            fill(self, &tint);
            tint.setWantsLayer(true);
            self.addSubview_positioned_relativeTo(
                &tint,
                NSWindowOrderingMode::Above,
                Some(&effect),
            );
            *self.ivars().effect.borrow_mut() = Some(effect);
            *self.ivars().tint.borrow_mut() = Some(tint);
        }
        self.refresh_colors();
    }

    /// Resolve the background and border for the current appearance into
    /// the layers: the background on this view's layer, or with a material
    /// on the tint view above the effect.
    fn refresh_colors(&self) {
        let background = self.ivars().background.borrow().clone();
        let border = self.ivars().border.borrow().clone();
        let tint = self.ivars().tint.borrow().clone();
        let own = if tint.is_some() {
            None
        } else {
            background.as_deref()
        };
        set_layer_color(self, self, LayerColor::Background, own);
        if let Some(tint) = &tint {
            set_layer_color(tint, self, LayerColor::Background, background.as_deref());
        }
        // Without a BorderColor prop, keep Core Animation's default.
        if let Some(border) = &border {
            set_layer_color(self, self, LayerColor::Border, Some(border));
        }
    }

    fn set_clickable(&self, enabled: bool) {
        self.ivars().clickable.set(enabled);
    }

    fn set_hoverable(&self, enabled: bool) {
        if self.ivars().hoverable.replace(enabled) != enabled {
            let _: () = unsafe { msg_send![self, updateTrackingAreas] };
        }
    }

    pub(super) fn clear_tracking_area(&self) {
        self.ivars().hoverable.set(false);
        if let Some(area) = self.ivars().tracking.borrow_mut().take() {
            self.removeTrackingArea(&area);
        }
    }

    /// Activate a clickable surface: deliver `Clicked`, as a completed
    /// mouse click inside the bounds does.
    pub(super) fn perform_press(&self) {
        if !self.ivars().clickable.get() {
            return;
        }
        if let Some(shared) = self.ivars().shared.upgrade() {
            shared.dispatch(Event::Clicked {
                id: self.ivars().id,
            });
        }
    }

    pub(super) fn dispatch_hover(&self, hovered: bool) {
        if self.ivars().hoverable.get() {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.dispatch(Event::HoverChanged {
                    id: self.ivars().id,
                    hovered,
                });
            }
        }
    }
}

/// Size `child` to `parent`'s bounds and keep it so.
fn fill(parent: &NSView, child: &NSView) {
    child.setFrame(parent.bounds());
    child.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
}

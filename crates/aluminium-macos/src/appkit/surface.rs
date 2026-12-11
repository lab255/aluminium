//! `Surface`: a layer-backed container with background, border, corner
//! radius, material, and optional click and hover handling.

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use aluminium_core::protocol::{Event, Prop, WidgetId};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{ns_string, NSClassFromString, NSObjectProtocol, NSRect};

use super::app::Shared;
use super::color::{ns_color, resolve_color};
use super::image::backing_layer;
use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_surface(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
) -> NativeWidget {
    let view = SurfaceView::new(mtm, shared, id);
    view.setWantsLayer(true);
    NativeWidget::Surface {
        view,
        effect: None,
        tint: None,
        background: None,
        material: None,
    }
}

/// Apply a surface prop: background, border, corner radius, material, and
/// the click and hover capabilities. Other props do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    match prop {
        Prop::Background(color) => {
            if let NativeWidget::Surface { background, .. } = &mut entry.widget {
                *background = Some(resolve_color(color));
                update_surface_background(&mut entry.widget);
            }
        }
        Prop::BorderColor(color) => {
            if let NativeWidget::Surface { view, .. } = &entry.widget {
                if let Some(layer) = backing_layer(view) {
                    let color = ns_color(resolve_color(color));
                    let cg = color.CGColor();
                    let _: () = unsafe { msg_send![&*layer, setBorderColor: &*cg] };
                }
            }
        }
        Prop::BorderWidth(width) => {
            if let NativeWidget::Surface { view, .. } = &entry.widget {
                if let Some(layer) = backing_layer(view) {
                    let _: () = unsafe { msg_send![&*layer, setBorderWidth: f64::from(width)] };
                }
            }
        }
        Prop::CornerRadius(radius) => {
            if let NativeWidget::Surface { view, .. } = &entry.widget {
                if let Some(layer) = backing_layer(view) {
                    let _: () = unsafe { msg_send![&*layer, setCornerRadius: f64::from(radius)] };
                    let _: () = unsafe { msg_send![&*layer, setMasksToBounds: true] };
                }
            }
        }
        Prop::Material(value) => {
            // An unknown material keeps the current visual rather than
            // replacing it with a guess.
            if value.is_some_and(|m| ns_material(m).is_none()) {
                return;
            }
            if let NativeWidget::Surface { material, .. } = &mut entry.widget {
                *material = value;
                update_surface_visual(&mut entry.widget);
            }
        }
        Prop::Clickable(enabled) => {
            if let NativeWidget::Surface { view, .. } = &entry.widget {
                view.set_clickable(enabled);
            }
        }
        Prop::Hoverable(enabled) => {
            if let NativeWidget::Surface { view, .. } = &entry.widget {
                view.set_hoverable(enabled);
            }
        }
        _ => {}
    }
}

fn update_surface_visual(widget: &mut NativeWidget) {
    let NativeWidget::Surface {
        view,
        effect,
        tint,
        background: _,
        material,
    } = widget
    else {
        return;
    };
    if let Some(old) = effect.take() {
        old.removeFromSuperview();
    }
    if let Some(old) = tint.take() {
        old.removeFromSuperview();
    }
    // The backing layer's color is reset by update_surface_background below,
    // which both paths reach; CALayer's setter takes a CGColor, so clearing it
    // with an Obj-C nil object here trips objc2's encoding check.
    let Some(material) = *material else {
        update_surface_background(widget);
        return;
    };
    let native = make_material_view(view.mtm(), material);
    native.setFrame(view.bounds());
    native.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    native.setWantsLayer(true);
    // Keep the material behind every Surface child, including when Material
    // changes dynamically after children already exist.
    let _: () = unsafe {
        msg_send![&**view, addSubview: &*native, positioned: -1isize, relativeTo: Option::<&NSView>::None]
    };
    *effect = Some(native);
    update_surface_background(widget);
}

fn update_surface_background(widget: &mut NativeWidget) {
    let NativeWidget::Surface {
        view,
        effect,
        tint,
        background,
        material,
    } = widget
    else {
        return;
    };
    if let Some(layer) = backing_layer(view) {
        let color = material
            .is_none()
            .then(|| background.map(ns_color))
            .flatten();
        let cg = color.as_ref().map(|color| color.CGColor());
        let _: () = unsafe { msg_send![&*layer, setBackgroundColor: cg.as_deref()] };
    }
    if material.is_none() {
        if let Some(old) = tint.take() {
            old.removeFromSuperview();
        }
        return;
    }
    let overlay = tint.get_or_insert_with(|| {
        let overlay = NSView::new(view.mtm());
        overlay.setFrame(view.bounds());
        overlay.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        overlay.setWantsLayer(true);
        let relative = effect.as_deref();
        let _: () = unsafe {
            msg_send![&**view, addSubview: &*overlay, positioned: 1isize, relativeTo: relative]
        };
        overlay
    });
    if let Some(layer) = backing_layer(overlay) {
        let color = background.map(ns_color);
        let cg = color.as_ref().map(|color| color.CGColor());
        let _: () = unsafe { msg_send![&*layer, setBackgroundColor: cg.as_deref()] };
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
        });
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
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

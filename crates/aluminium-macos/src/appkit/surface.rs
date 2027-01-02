//! `Surface`: a layer-backed container with background, border, corner
//! radius, material, and optional click and hover handling.
//!
//! The view hierarchy:
//!
//! ```text
//! SurfaceView              clips; background (no material), border, radius
//! ├── content              FlippedView holding the children
//! └── or, with a material:
//!     effect view          NSVisualEffectView or NSGlassEffectView
//!     └── content          background as a tint, children
//! ```
//!
//! Children live inside the effect view, so the material applies to them as
//! AppKit intends (vibrancy, glass), and their frames stay relative to the
//! surface because every level fills its parent.

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use aluminium_core::protocol::{
    AccessibilityAction, AccessibilityActions, AccessibilityRange, AccessibilityRole, CornerRadii,
    Event, FocusRingVisibility, ModalToolbar, PointerMask, Prop, Shadow, WidgetId,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_quartz_core::{CALayer, CAShapeLayer};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityGroupRole, NSApplication, NSAutoresizingMaskOptions,
    NSBezierPath, NSColor, NSControl, NSEvent, NSFocusRingType, NSScrollView, NSTextField,
    NSTextInputClient, NSTextView, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindow,
};
use objc2_foundation::{
    ns_string, NSArray, NSNumber, NSObjectProtocol, NSPoint, NSRange, NSRect, NSSize, NSString,
};

use super::app::Shared;
use super::color::{ns_color, set_layer_color, LayerColor};
use super::hover::Why;
use super::image::backing_layer;
use super::widget::{NativeWidget, WidgetEntry};
use super::window::{AluWindow, FlippedView};

pub(super) fn create_surface(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
) -> NativeWidget {
    let view = SurfaceView::new(mtm, shared, id);
    view.setWantsLayer(true);
    if let Some(layer) = backing_layer(&view) {
        // Clip from the start: children never draw outside the surface,
        // whether or not a corner radius ever arrives.
        // SAFETY: `masksToBounds` is a BOOL property.
        let _: () = unsafe { msg_send![&*layer, setMasksToBounds: true] };
    }
    let content = view.content();
    fill(&view, &content);
    content.setWantsLayer(true);
    view.addSubview(&content);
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
            view.ivars().explicit_border_width.set(true);
            view.ivars().role_border_width.set(false);
            if let Some(layer) = backing_layer(view) {
                let _: () = unsafe { msg_send![&*layer, setBorderWidth: f64::from(width)] };
            }
            view.update_border_stroke();
        }
        Prop::CornerRadius(radius) => {
            view.ivars().radii.set(Some(CornerRadii::all(radius)));
            view.update_shape();
        }
        Prop::CornerRadii(radii) => {
            view.ivars().radii.set(Some(radii));
            view.update_shape();
        }
        Prop::Shadow(shadow) => {
            *view.ivars().shadow.borrow_mut() = shadow.map(|s| (ns_color(s.color), s));
            view.update_shape();
            view.refresh_colors();
        }
        Prop::Opacity(opacity) => view.setAlphaValue(f64::from(opacity.clamp(0.0, 1.0))),
        Prop::Material(value) => {
            // An unknown material keeps the current visual rather than
            // replacing it with a guess.
            if value.is_some_and(|m| ns_material(m).is_none()) {
                return;
            }
            // Moving the content out of the window mid-composition would
            // drop the marked range but keep its provisional characters, so
            // the commit would land after them. Swap once it ends.
            if composing_inside(&view.content()) {
                view.ivars().pending_material.set(Some(value));
                if let Some(shared) = view.ivars().shared.upgrade() {
                    shared.materials_held.set(true);
                }
                return;
            }
            view.ivars().pending_material.set(None);
            view.ivars().material.set(value);
            view.update_visual();
            view.update_shape();
        }
        Prop::SurfaceRole(role) => {
            view.ivars().role.set(role);
            view.ring_changed();
            view.update_visual();
            view.update_shape();
            view.refresh_colors();
        }
        Prop::FocusRing(ring) => {
            view.ivars().focus_ring.set(ring);
            view.ring_changed();
        }
        Prop::Clickable(enabled) => view.set_clickable(enabled),
        Prop::AccessibilityActions(actions) => view.ivars().actions.set(actions),
        Prop::Focusable(enabled) => view.set_focusable(enabled),
        Prop::Hoverable(enabled) => view.set_hoverable(enabled),
        // A themed control's state, reported as the control's.
        Prop::Checked(checked) => view.update_control(|c| c.checked = checked),
        Prop::Indeterminate(on) => view.update_control(|c| c.indeterminate = on),
        Prop::Value(value) => view.update_control(|c| c.value = value),
        Prop::Range { min, max } => view.update_control(|c| c.range = (min, max)),
        Prop::AccessibilityRange(range) => view.update_control(|c| c.adjustable = range),
        Prop::Items(items) => view.update_control(|c| c.items = items),
        Prop::Selected(selected) => view.update_control(|c| c.selected = selected),
        _ => {}
    }
}

/// Test-only: `ALUMINIUM_TEST_OPAQUE_MATERIALS=1` (set by the visual
/// snapshot harness, docs/TESTING.md) draws materials and glass windows as
/// their opaque fallback, as with Reduce Transparency, so captures do not
/// depend on what is behind the window. Read when a material or window is
/// made.
pub(super) fn opaque_materials() -> bool {
    std::env::var_os("ALUMINIUM_TEST_OPAQUE_MATERIALS").is_some_and(|v| v == "1")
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
        if let Some(class) = super::availability::class(ns_string!("NSGlassEffectView")) {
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
    /// `Focusable`: takes first responder and sits in the key-view loop.
    focusable: Cell<bool>,
    hoverable: Cell<bool>,
    /// Whether the pointer is in its tracking area, whatever covers it there.
    inside: Cell<bool>,
    /// Whether the pointer is over it (`hover.rs`), and what was last reported: they
    /// differ only under an alert that blocks its window (`app_alert.rs`).
    hovered: Cell<bool>,
    reported_hover: Cell<bool>,
    pressed: Cell<bool>,
    /// `PointerEvents` (see `pointer.rs`).
    pointer: Cell<PointerMask>,
    /// `Shadow`, with its colour kept as an `NSColor` to resolve again
    /// when the appearance changes.
    shadow: RefCell<Option<(Retained<NSColor>, Shadow)>>,
    /// `CornerRadius` or `CornerRadii`; `None` until the app sets one (an
    /// explicit zero is kept over a role's radius).
    radii: Cell<Option<CornerRadii>>,
    /// Whether the app set `BorderWidth` (an explicit zero is kept over a
    /// role's outline).
    explicit_border_width: Cell<bool>,
    /// Whether the layer's border width is the role's 1 pt outline, to
    /// take away with the role.
    role_border_width: Cell<bool>,
    /// Whether the layer's border colour is the role's, to take away with
    /// the role.
    role_border_color: Cell<bool>,
    /// `Modal`: while this is the window's topmost visible modal surface,
    /// keys stay inside it (`keyboard.rs`).
    modal: Cell<bool>,
    /// What the toolbar does behind it (`ModalToolbar`).
    modal_toolbar: Cell<ModalToolbar>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
    /// The `Material` prop; `None` draws `background` on this view's layer.
    material: Cell<Option<aluminium_core::Material>>,
    /// A `Material` that arrived while an input method was composing in a
    /// child, applied when the composition ends.
    pending_material: Cell<Option<Option<aluminium_core::Material>>>,
    /// The children's parent: in this view, or in the effect view.
    content: Retained<FlippedView>,
    /// The material's effect view, filling this view.
    effect: RefCell<Option<Retained<NSView>>>,
    /// Background and border colours, kept as `NSColor`s so system colours
    /// can be resolved again when the appearance changes.
    background: RefCell<Option<Retained<NSColor>>>,
    border: RefCell<Option<Retained<NSColor>>>,
    /// The `AccessibilityRole` prop, overriding group (or button, when
    /// clickable).
    explicit_role: Cell<Option<AccessibilityRole>>,
    /// `FocusRing`: whether it has a focus ring.
    focus_ring: Cell<FocusRingVisibility>,
    /// Whether the ring shows while the surface has the focus.
    ring: Cell<bool>,
    /// `AccessibilityHidden`: no element, and no children.
    a11y_hidden: Cell<bool>,
    /// `AccessibilityActions`: what assistive technology may do.
    actions: Cell<AccessibilityActions>,
    /// Whether `AccessibilityHelp` set a help (AppKit also reports the
    /// tooltip as help, so the attribute alone does not say).
    explicit_help: Cell<bool>,
    /// The state a surface with a control's role (a themed control)
    /// reports to assistive technology.
    control: RefCell<ControlState>,
    /// `SurfaceRole`: the look painted where the app set none
    /// (`surface_role.rs`).
    role: Cell<Option<aluminium_core::SurfaceRole>>,
    /// The border drawn along unequal corners (`update_border_stroke`).
    border_stroke: RefCell<Option<Retained<CAShapeLayer>>>,
}

/// What a surface given a control's role reports as that control, from the
/// same props as the native kind: `Enabled`, `Checked` and `Indeterminate`
/// (checkbox, switch), `Value` and `Range` (slider, spin button, progress), or
/// `AccessibilityRange` (one assistive technology can set), `Items` and
/// `Selected` (pop-up button, radio group), and `Text` (a group's value: a date
/// picker's date in words).
#[derive(Debug, Clone)]
pub(super) struct ControlState {
    enabled: bool,
    checked: bool,
    indeterminate: bool,
    value: f64,
    range: (f64, f64),
    /// `AccessibilityRange`: over `value` and `range` while set, and what
    /// lets assistive technology set the value.
    adjustable: Option<Box<AccessibilityRange>>,
    items: Vec<String>,
    selected: usize,
    text: String,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            enabled: true,
            checked: false,
            indeterminate: false,
            value: 0.0,
            range: (0.0, 1.0),
            adjustable: None,
            items: Vec::new(),
            selected: 0,
            text: String::new(),
        }
    }
}

impl ControlState {
    fn value(&self) -> f64 {
        self.adjustable.as_ref().map_or(self.value, |r| r.value)
    }

    fn range(&self) -> (f64, f64) {
        self.adjustable
            .as_ref()
            .map_or(self.range, |r| (r.min, r.max))
    }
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
        /// background, border and shadow again for the new appearance.
        /// AppKit has also just set the layer's `shadowOpacity` to 0 (it
        /// applies the view's own `shadow`, which is nil), so the shadow
        /// is put back.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            if let (Some(_), Some(layer)) = (self.effective_shadow(), self.layer()) {
                layer.setShadowOpacity(1.0);
            }
            self.refresh_colors();
        }

        // A focusable surface takes first responder; the window's keyboard
        // dispatch reports its keys and presses it when clickable (see
        // `keyboard.rs`).

        // SAFETY: overrides NSResponder's method with the same signature.
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            self.ivars().focusable.get()
        }

        /// Tab reaches a focusable surface. A clickable one is a button,
        /// and like a button only when the user has turned on keyboard
        /// navigation.
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            let ivars = self.ivars();
            ivars.focusable.get()
                && !self.isHiddenOrHasHiddenAncestor()
                && (!ivars.clickable.get()
                    || NSApplication::sharedApplication(self.mtm()).isFullKeyboardAccessEnabled())
        }

        // Every surface is an element, so its children keep their place
        // under it as they do in the widget tree: a group, a button when
        // clickable, or the role its `AccessibilityRole` prop names.

        // A presentational surface (see `is_presentational`) is not one:
        // its children take its place under its parent.

        // SAFETY: overrides the NSAccessibility method with the same
        // signature.
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            !self.ivars().a11y_hidden.get() && !self.is_presentational()
        }

        // SAFETY: as above.
        #[unsafe(method(isAccessibilityEnabled))]
        fn is_accessibility_enabled(&self) -> bool {
            self.ivars().control.borrow().enabled
        }

        /// A themed control's value, as its native twin reports it.
        // SAFETY: as above; returns an autoreleased object or nil.
        #[unsafe(method_id(accessibilityValue))]
        fn accessibility_value(&self) -> Option<Retained<AnyObject>> {
            self.control_value()
        }

        // SAFETY: as above.
        #[unsafe(method_id(accessibilityMinValue))]
        fn accessibility_min_value(&self) -> Option<Retained<AnyObject>> {
            self.has_range()
                .then(|| NSNumber::new_f64(self.ivars().control.borrow().range().0).into())
        }

        // SAFETY: as above.
        #[unsafe(method_id(accessibilityMaxValue))]
        fn accessibility_max_value(&self) -> Option<Retained<AnyObject>> {
            self.has_range()
                .then(|| NSNumber::new_f64(self.ivars().control.borrow().range().1).into())
        }

        /// The value in words ("March"), read out in the number's place.
        // SAFETY: as above.
        #[unsafe(method_id(accessibilityValueDescription))]
        fn accessibility_value_description(&self) -> Option<Retained<NSString>> {
            self.value_words()
        }

        /// Assistive technology sets a surface with an
        /// `AccessibilityRange`; what it asks for goes to the core, and the
        /// value changes when the app says so.
        // SAFETY: as above; the argument is an object or nil.
        #[unsafe(method(setAccessibilityValue:))]
        fn set_accessibility_value(&self, value: Option<&AnyObject>) {
            let asked = value.and_then(|v| v.downcast_ref::<NSNumber>());
            if let Some(asked) = asked {
                self.adjust(|_| Some(asked.doubleValue()));
            }
        }

        // SAFETY: as above.
        #[unsafe(method(accessibilityPerformIncrement))]
        fn accessibility_perform_increment(&self) -> bool {
            self.adjust(|range| range.stepped(true))
        }

        // SAFETY: as above.
        #[unsafe(method(accessibilityPerformDecrement))]
        fn accessibility_perform_decrement(&self) -> bool {
            self.adjust(|range| range.stepped(false))
        }

        /// The value can be set, and stepped, only on an enabled surface
        /// with an `AccessibilityRange`: AppKit offers an attribute or
        /// action to clients when its selector is allowed here.
        // SAFETY: as above; the argument is a selector.
        #[unsafe(method(isAccessibilitySelectorAllowed:))]
        fn is_accessibility_selector_allowed(&self, selector: Sel) -> bool {
            let adjusts = selector == sel!(setAccessibilityValue:)
                || selector == sel!(accessibilityPerformIncrement)
                || selector == sel!(accessibilityPerformDecrement);
            if adjusts {
                self.is_adjustable()
            } else if selector == sel!(setAccessibilitySelected:) {
                self.selects_with(true).or(self.selects_with(false)).is_some()
            } else if selector == sel!(accessibilityPerformPress) {
                self.offers(AccessibilityAction::Press) || self.is_pressable()
            } else {
                // SAFETY: the superclass implementation, same argument.
                unsafe { msg_send![super(self), isAccessibilitySelectorAllowed: selector] }
            }
        }

        // SAFETY: as above; returns an autoreleased NSString.
        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            Some(self.ns_role().0)
        }

        // SAFETY: as above.
        #[unsafe(method_id(accessibilitySubrole))]
        fn accessibility_subrole(&self) -> Option<Retained<NSString>> {
            self.ns_role().1
        }

        // SAFETY: as above; returns an autoreleased array or nil.
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            if self.ivars().a11y_hidden.get() {
                Some(NSArray::new())
            } else {
                // SAFETY: the superclass implementation takes no arguments.
                unsafe { msg_send![super(self), accessibilityChildren] }
            }
        }

        /// A button needs a name; without an explicit one, read out the
        /// text inside the surface.
        // SAFETY: as above.
        #[unsafe(method_id(accessibilityLabel))]
        fn accessibility_label(&self) -> Option<Retained<NSString>> {
            // SAFETY: the superclass implementation takes no arguments.
            let own: Option<Retained<NSString>> = unsafe { msg_send![super(self), accessibilityLabel] };
            let named = own.as_ref().is_some_and(|label| label.length() > 0);
            if self.ivars().clickable.get() && !named {
                let mut texts = Vec::new();
                collect_texts(&self.content(), &mut texts);
                (!texts.is_empty()).then(|| NSString::from_str(&texts.join(" ")))
            } else {
                own
            }
        }

        // SAFETY: as above.
        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            if self.offers(AccessibilityAction::Press) {
                self.act(AccessibilityAction::Press)
            } else {
                let clickable = self.is_pressable();
                if clickable {
                    self.perform_press();
                }
                clickable
            }
        }

        /// Assistive technology sets `AXSelected`. (The app's own state goes
        /// past this, see `show_selected`.)
        // SAFETY: as above; the argument is a BOOL.
        #[unsafe(method(setAccessibilitySelected:))]
        fn set_accessibility_selected(&self, selected: bool) {
            if let Some(action) = self.selects_with(selected) {
                self.act(action);
            }
        }

        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(focusRingMaskBounds))]
        fn focus_ring_mask_bounds(&self) -> NSRect {
            match self.ivars().ring.get() {
                false => NSRect::ZERO,
                true => self.bounds(),
            }
        }

        /// The focus ring follows the surface's rounded corners.
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(drawFocusRingMask))]
        fn draw_focus_ring_mask(&self) {
            if !self.ivars().ring.get() {
                return;
            }
            let radius: f64 = backing_layer(self)
                // SAFETY: `cornerRadius` is a CGFloat property.
                .map(|layer| unsafe { msg_send![&*layer, cornerRadius] })
                .unwrap_or(0.0);
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(self.bounds(), radius, radius)
                .fill();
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
        fn mouse_entered(&self, event: &NSEvent) { self.crossed(event, true); }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, event: &NSEvent) { self.crossed(event, false); }

        /// Transparent to AppKit's hit test where the surface itself (not a
        /// child) is hit, unless it takes the pointer (see `pointer.rs`)
        /// or is focusable, so a click still focuses it. What a hover is over
        /// is asked for by itself (`hover.rs`).
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: the superclass implementation, same argument.
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            let own = hit.as_deref().is_some_and(|hit| self.is_own_view(hit));
            if own && !self.takes_pointer() && !self.takes_hover() {
                None
            } else {
                hit
            }
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.update_shape();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if self.ivars().clickable.get() {
                if let Some(shared) = self.ivars().shared.upgrade() {
                    // It heard of the press already, and that may be over.
                    if !shared.press_goes_on() {
                        return;
                    }
                    self.ivars().pressed.set(true);
                    shared.state.borrow_mut().pressed_surface = Some(self.ivars().id);
                }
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
            if let Some(shared) = self.ivars().shared.upgrade() {
                let mut st = shared.state.borrow_mut();
                if st.pressed_surface == Some(self.ivars().id) {
                    st.pressed_surface = None;
                }
            }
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
            focusable: Cell::new(false),
            hoverable: Cell::new(false),
            inside: Cell::new(false),
            hovered: Cell::new(false),
            reported_hover: Cell::new(false),
            pressed: Cell::new(false),
            pointer: Cell::new(PointerMask::NONE),
            shadow: RefCell::new(None),
            radii: Cell::new(None),
            explicit_border_width: Cell::new(false),
            role_border_width: Cell::new(false),
            role_border_color: Cell::new(false),
            modal: Cell::new(false),
            modal_toolbar: Cell::default(),
            tracking: RefCell::new(None),
            material: Cell::new(None),
            pending_material: Cell::new(None),
            content: FlippedView::new(mtm),
            effect: RefCell::new(None),
            background: RefCell::new(None),
            border: RefCell::new(None),
            explicit_role: Cell::new(None),
            focus_ring: Cell::default(),
            ring: Cell::new(true),
            a11y_hidden: Cell::new(false),
            actions: Cell::new(AccessibilityActions::NONE),
            explicit_help: Cell::new(false),
            control: RefCell::new(ControlState::default()),
            role: Cell::new(None),
            border_stroke: RefCell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// The surface's role: the `AccessibilityRole` prop, else button when
    /// clickable, else group.
    fn ns_role(&self) -> (Retained<NSString>, Option<Retained<NSString>>) {
        let role = self
            .ivars()
            .explicit_role
            .get()
            .unwrap_or(if self.ivars().clickable.get() {
                AccessibilityRole::Button
            } else {
                AccessibilityRole::Group
            });
        super::a11y::ns_role(role).unwrap_or_else(|| {
            // SAFETY: AppKit's role constant, read on the main thread.
            (unsafe { NSAccessibilityGroupRole }.retain(), None)
        })
    }

    /// Whether the app gave this surface an interactive role (a themed
    /// control): it is then focusable as that control is, and reports the
    /// control's state.
    pub(super) fn has_control_role(&self) -> bool {
        self.ivars()
            .explicit_role
            .get()
            .is_some_and(|r| r.is_interactive())
    }

    /// Whether this surface is field chrome, a native editor's themed
    /// frame (how `controls::field` builds it): an explicit `Group` role
    /// and something painted, a background, a border colour or a surface
    /// role's look. An editor inside draws no frame of its own
    /// (`text::set_native_frame`); one in a plain panel, card or popover
    /// keeps it.
    pub(super) fn paints_field_chrome(&self) -> bool {
        let ivars = self.ivars();
        ivars.explicit_role.get() == Some(AccessibilityRole::Group)
            && (ivars.background.borrow().is_some()
                || ivars.border.borrow().is_some()
                || ivars.role.get().is_some())
    }

    /// Whether this is a presentational surface: an explicit `Group` role,
    /// no accessible name, help or test identifier, and nothing the user
    /// can do with it (not clickable or focusable, no pointer events, no
    /// accessible action):
    /// themed chrome around a native editor. Assistive technology skips it
    /// and sees its content in its place, as in the headless tree.
    pub(super) fn is_presentational(&self) -> bool {
        let ivars = self.ivars();
        ivars.explicit_role.get() == Some(AccessibilityRole::Group)
            && self.explicit_label().is_none()
            && !ivars.explicit_help.get()
            && self
                .accessibilityIdentifier()
                .is_none_or(|id| id.length() == 0)
            && !ivars.clickable.get()
            && !ivars.focusable.get()
            && ivars.pointer.get().is_empty()
            && ivars.actions.get().is_empty()
            && ivars.control.borrow().text.is_empty()
    }

    /// `Text` on a surface: the value in words of a group or a colour well.
    pub(super) fn set_value_text(&self, text: String) {
        self.update_control(|c| c.text = text);
    }

    /// `Enabled` on a surface: assistive technology reports a disabled
    /// themed control as disabled, and cannot press it.
    pub(super) fn set_enabled(&self, enabled: bool) {
        self.update_control(|c| c.enabled = enabled);
    }

    pub(super) fn is_enabled(&self) -> bool {
        self.ivars().control.borrow().enabled
    }

    fn update_control(&self, f: impl FnOnce(&mut ControlState)) {
        f(&mut self.ivars().control.borrow_mut());
        self.control_changed();
    }

    /// Tell assistive technology that the value a control's role reports
    /// may have changed.
    pub(super) fn control_changed(&self) {
        let group = self.ivars().explicit_role.get() == Some(AccessibilityRole::Group);
        if self.has_control_role() || (group && !self.ivars().control.borrow().text.is_empty()) {
            // SAFETY: posting a notification about this element, with an
            // AppKit notification constant, on the main thread.
            unsafe {
                objc2_app_kit::NSAccessibilityPostNotification(
                    self,
                    objc2_app_kit::NSAccessibilityValueChangedNotification,
                )
            };
        }
    }

    /// Whether the surface's role reports a value range.
    fn has_range(&self) -> bool {
        matches!(
            self.ivars().explicit_role.get(),
            Some(
                AccessibilityRole::Slider
                    | AccessibilityRole::SpinButton
                    | AccessibilityRole::ProgressIndicator
            )
        )
    }

    /// The value a themed control reports, by its role, as its native twin
    /// does: a checkbox or switch 1 or 0 (2 when mixed), a slider, spin
    /// button or progress indicator its number (none while indeterminate),
    /// a radio button 1 while selected, a pop-up button or radio group the
    /// selected item's text.
    pub(super) fn control_value(&self) -> Option<Retained<AnyObject>> {
        let control = self.ivars().control.borrow();
        match self.ivars().explicit_role.get()? {
            AccessibilityRole::Checkbox | AccessibilityRole::Switch => {
                let state = if control.indeterminate {
                    2
                } else {
                    i32::from(control.checked)
                };
                Some(NSNumber::new_i32(state).into())
            }
            AccessibilityRole::ProgressIndicator if control.indeterminate => None,
            AccessibilityRole::Slider
            | AccessibilityRole::SpinButton
            | AccessibilityRole::ProgressIndicator => {
                Some(NSNumber::new_f64(control.value()).into())
            }
            // As AppKit's own radio buttons and tabs report it.
            AccessibilityRole::RadioButton => {
                Some(NSNumber::new_i32(i32::from(self.isAccessibilitySelected())).into())
            }
            AccessibilityRole::PopUpButton | AccessibilityRole::RadioGroup => {
                let item = control.items.get(control.selected)?;
                Some(NSString::from_str(item).into())
            }
            AccessibilityRole::Group | AccessibilityRole::ColorWell if !control.text.is_empty() => {
                Some(NSString::from_str(&control.text).into())
            }
            _ => None,
        }
    }

    /// The words an `AccessibilityRange` gives its value.
    fn value_words(&self) -> Option<Retained<NSString>> {
        let control = self.ivars().control.borrow();
        let range = control.adjustable.as_ref().filter(|_| self.has_range())?;
        range.words().map(NSString::from_str)
    }

    /// Whether assistive technology may click it.
    fn is_pressable(&self) -> bool {
        self.ivars().clickable.get() && self.ivars().control.borrow().enabled
    }

    /// Whether assistive technology may do `action` now.
    pub(super) fn offers(&self, action: AccessibilityAction) -> bool {
        self.ivars().actions.get().offers(action) && self.ivars().control.borrow().enabled
    }

    /// What setting `AXSelected` to `selected` asks for. The attribute is
    /// this element's alone: where more than one may be selected it adds and
    /// removes this one, and leaves the others.
    pub(super) fn selects_with(&self, selected: bool) -> Option<AccessibilityAction> {
        let ways = if selected {
            &[
                AccessibilityAction::AddToSelection,
                AccessibilityAction::Select,
            ][..]
        } else {
            &[AccessibilityAction::RemoveFromSelection]
        };
        ways.iter().copied().find(|way| self.offers(*way))
    }

    /// Hand `action` to the core; whether it was.
    fn act(&self, action: AccessibilityAction) -> bool {
        let Some(shared) = self.ivars().shared.upgrade() else {
            return false;
        };
        if !self.offers(action) || shared.refuse_change(self) {
            return false;
        }
        shared.dispatch(Event::AccessibilityAction {
            id: self.ivars().id,
            action,
        });
        true
    }

    /// `AccessibilitySelected`, which is the app's to set.
    pub(super) fn show_selected(&self, selected: bool) {
        // SAFETY: the superclass's NSAccessibility BOOL setter.
        let _: () = unsafe { msg_send![super(self), setAccessibilitySelected: selected] };
        // A radio button's value is whether it is selected.
        self.control_changed();
    }

    /// Whether assistive technology can set the value: an enabled slider or
    /// spin button with an `AccessibilityRange`.
    fn is_adjustable(&self) -> bool {
        let control = self.ivars().control.borrow();
        control.enabled && control.adjustable.is_some() && self.has_range()
    }

    /// Hand the value `asked` gives for the range to the core, as assistive
    /// technology setting it; whether it was.
    fn adjust(&self, asked: impl FnOnce(&AccessibilityRange) -> Option<f64>) -> bool {
        if !self.is_adjustable() {
            return false;
        }
        let value = self
            .ivars()
            .control
            .borrow()
            .adjustable
            .as_ref()
            .and_then(|range| asked(range));
        let (Some(value), Some(shared)) = (value, self.ivars().shared.upgrade()) else {
            return false;
        };
        if shared.refuse_change(self) {
            return false;
        }
        shared.dispatch(Event::AccessibilityAdjusted {
            id: self.ivars().id,
            value,
        });
        true
    }

    /// Whether a themed progress indicator is indeterminate.
    pub(super) fn is_indeterminate(&self) -> bool {
        self.ivars().control.borrow().indeterminate
    }

    pub(super) fn set_explicit_role(&self, role: Option<AccessibilityRole>) {
        self.ivars().explicit_role.set(role);
        self.ring_changed();
    }

    pub(super) fn set_explicit_help(&self, help: bool) {
        self.ivars().explicit_help.set(help);
    }

    pub(super) fn set_a11y_hidden(&self, hidden: bool) {
        self.ivars().a11y_hidden.set(hidden);
    }

    /// The view the surface's children are added to.
    pub(super) fn content(&self) -> Retained<FlippedView> {
        self.ivars().content.clone()
    }

    /// Apply a `Material` held while a child composed, unless one still
    /// is. Returns whether none is held any more.
    pub(super) fn apply_pending_material(&self) -> bool {
        if self.ivars().pending_material.get().is_none() {
            return true;
        }
        if composing_inside(&self.content()) {
            return false;
        }
        if let Some(material) = self.ivars().pending_material.take() {
            self.ivars().material.set(material);
            self.update_visual();
        }
        true
    }

    /// Rebuild the material's effect view for the `material` ivar and move
    /// the content into it, or back into this view without a material.
    /// The material drawn: none under `opaque_materials`, where the
    /// surface draws its background like a surface without one.
    fn effective_material(&self) -> Option<aluminium_core::Material> {
        self.ivars()
            .material
            .get()
            .or_else(|| self.role_look()?.material)
            .filter(|_| !opaque_materials())
    }

    /// Something that [`sync_ring`](Self::sync_ring) goes by changed.
    fn ring_changed(&self) {
        let window = self.window().and_then(|w| w.downcast::<AluWindow>().ok());
        match window {
            Some(window) => self.sync_ring(&window),
            None => self.set_ring(self.has_ring()),
        }
    }

    /// Have AppKit draw the focus ring, in `window`, or not. A list's, and
    /// one that the app asks for where the platform has none, shows only
    /// after the keyboard was used (`cues.rs`).
    pub(super) fn sync_ring(&self, window: &AluWindow) {
        let ivars = self.ivars();
        let by_rule = ivars.explicit_role.get() == Some(AccessibilityRole::List)
            || ivars.focus_ring.get() == FocusRingVisibility::Shown;
        self.set_ring(self.has_ring() && (!by_rule || window.cues().by_key()));
    }

    fn has_ring(&self) -> bool {
        let platform = self.role_look().is_none_or(|look| look.focus_ring);
        self.ivars().focus_ring.get().or_platform(platform)
    }

    /// A ring that is to come or go while the view has the focus does so by its
    /// mask, which is empty or full: AppKit keeps what it has drawn until that
    /// changes, and draws none for a `focusRingType` that is set later. So the
    /// type only says whether the surface ever has one.
    fn set_ring(&self, ring: bool) {
        let ever = match self.has_ring() {
            true => NSFocusRingType::Default,
            false => NSFocusRingType::None,
        };
        let changed = self.ivars().ring.replace(ring) != ring;
        if self.focusRingType() != ever {
            self.setFocusRingType(ever);
        }
        if changed {
            self.noteFocusRingMaskChanged();
        }
    }

    /// The look of the surface's `SurfaceRole`, if it has one.
    fn role_look(&self) -> Option<super::surface_role::RoleLook> {
        self.ivars().role.get().map(super::surface_role::role_look)
    }

    /// The `Shadow` prop, or the role's shadow when the app set none.
    fn effective_shadow(&self) -> Option<(Retained<NSColor>, Shadow)> {
        self.ivars()
            .shadow
            .borrow()
            .clone()
            .or_else(|| self.role_look()?.shadow)
    }

    /// The `SurfaceRole` prop, for the test driver.
    pub(super) fn surface_role(&self) -> Option<aluminium_core::SurfaceRole> {
        self.ivars().role.get()
    }

    /// `CornerRadius`/`CornerRadii`, or the role's radius when the app set
    /// none.
    fn effective_radii(&self) -> CornerRadii {
        self.ivars()
            .radii
            .get()
            .unwrap_or_else(|| CornerRadii::all(self.role_look().map_or(0.0, |look| look.radius)))
    }

    fn update_visual(&self) {
        let content = self.content();
        // Moving the content out of the window ends any editing inside it
        // (in the middle of a batch, when the delegate reports nothing), so
        // remember the edit and resume it once the content is back.
        let editing = Editing::inside(&content);
        content.removeFromSuperview();
        if let Some(old) = self.ivars().effect.borrow_mut().take() {
            old.removeFromSuperview();
        }
        match self.effective_material() {
            Some(material) => {
                let effect = make_material_view(self.mtm(), material);
                fill(self, &effect);
                effect.setWantsLayer(true);
                self.addSubview(&effect);
                fill(&effect, &content);
                if super::availability::responds(&*effect, sel!(setContentView:)) {
                    // NSGlassEffectView draws its content view inside the
                    // glass, and sizes it.
                    // SAFETY: `contentView` is an NSView property.
                    let _: () = unsafe { msg_send![&*effect, setContentView: &*content] };
                } else {
                    effect.addSubview(&content);
                }
                *self.ivars().effect.borrow_mut() = Some(effect);
            }
            None => {
                fill(self, &content);
                self.addSubview(&content);
            }
        }
        if let Some(editing) = editing {
            editing.resume();
        }
        self.refresh_colors();
    }

    /// Resolve the background and border for the current appearance into
    /// the layers: the background on this view's layer, or with a material
    /// on the content's, as a tint over the effect.
    fn refresh_colors(&self) {
        let look = self.role_look();
        let background = self
            .ivars()
            .background
            .borrow()
            .clone()
            .or_else(|| look.as_ref()?.background.clone());
        let explicit_border = self.ivars().border.borrow().clone();
        let role_border = look.as_ref().and_then(|l| l.border.clone());
        let border = explicit_border.clone().or_else(|| role_border.clone());
        let content = self.content();
        // With a material, the background tints the effect; with a shadow,
        // this view's layer cannot clip, so the content's layer, which
        // does, carries the background.
        let tinted = self.effective_material().is_some() || self.effective_shadow().is_some();
        let (own, tint) = if tinted {
            (None, background.as_deref())
        } else {
            (background.as_deref(), None)
        };
        set_layer_color(self, self, LayerColor::Background, own);
        set_layer_color(&content, self, LayerColor::Background, tint);
        // Without a BorderColor prop or a role's, Core Animation's default
        // (opaque black), put back when a role's colour goes with the role.
        if let Some(border) = &border {
            set_layer_color(self, self, LayerColor::Border, Some(border));
        } else if self.ivars().role_border_color.get() {
            set_layer_color(self, self, LayerColor::Border, Some(&NSColor::blackColor()));
        }
        self.ivars()
            .role_border_color
            .set(explicit_border.is_none() && role_border.is_some());
        // A role's outline is 1 pt (a BorderWidth prop sets its own width),
        // and goes with the role.
        if !self.ivars().explicit_border_width.get() {
            let outlined = explicit_border.is_none() && role_border.is_some();
            if outlined != self.ivars().role_border_width.get() {
                if let Some(layer) = backing_layer(self) {
                    let width = if outlined { 1.0f64 } else { 0.0 };
                    let _: () = unsafe { msg_send![&*layer, setBorderWidth: width] };
                }
                self.ivars().role_border_width.set(outlined);
            }
        }
        let shadow = self.effective_shadow().map(|(c, _)| c);
        set_layer_color(self, self, LayerColor::Shadow, shadow.as_deref());
        self.update_border_stroke();
    }

    /// The border along unequal corners. The layer's own border follows
    /// one radius for every corner, and the mask that rounds each corner
    /// apart cuts it off at the corners; so with unequal corners the border
    /// is a stroke of the same rounded path, twice its width and masked to
    /// the path (the inner half shows, inside the bounds as a layer border
    /// is), and the layer's own border is hidden so a translucent colour
    /// does not draw twice.
    fn update_border_stroke(&self) {
        let Some(host) = self.layer() else {
            return;
        };
        let radii = self.effective_radii();
        let bounds = self.bounds();
        let top_is_min_y = {
            let top = self.convertPointToLayer(NSPoint::new(0.0, 0.0));
            top.y <= bounds.size.height / 2.0
        };
        let width = host.borderWidth();
        let border = self
            .ivars()
            .border
            .borrow()
            .clone()
            .or_else(|| self.role_look()?.border);
        let existing = self.ivars().border_stroke.borrow().clone();
        let stroked = !CornerSpec::of(radii, top_is_min_y).uniform && width > 0.0;
        let (Some(border), true) = (border.clone(), stroked) else {
            if let Some(stroke) = existing {
                stroke.removeFromSuperlayer();
                *self.ivars().border_stroke.borrow_mut() = None;
                // The layer's own border again.
                if let Some(border) = &border {
                    set_layer_color(self, self, LayerColor::Border, Some(border));
                }
            }
            return;
        };
        let stroke = existing.unwrap_or_else(|| {
            let stroke = CAShapeLayer::new();
            // Above the content's layer, as the layer's own border is.
            stroke.setZPosition(1000.0);
            host.addSublayer(&stroke);
            *self.ivars().border_stroke.borrow_mut() = Some(stroke.clone());
            stroke
        });
        let path = rounded_path(bounds, radii, top_is_min_y);
        stroke.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), bounds.size));
        stroke.setPath(Some(&path));
        stroke.setLineWidth(width * 2.0);
        stroke.setFillColor(None);
        let mask = shape_mask(&path, bounds);
        // SAFETY: the mask is a new layer with no superlayer, owned by the
        // stroke from here on.
        unsafe { stroke.setMask(Some(&mask)) };
        super::color::with_appearance_of(self, || {
            stroke.setStrokeColor(Some(&border.CGColor()));
        });
        set_layer_color(self, self, LayerColor::Border, None);
    }

    fn set_clickable(&self, enabled: bool) {
        self.ivars().clickable.set(enabled);
    }

    pub(super) fn set_pointer_mask(&self, mask: PointerMask) {
        self.ivars().pointer.set(mask);
    }

    /// Drop a press in progress: its release reports no `Clicked`.
    pub(super) fn clear_press(&self) {
        self.ivars().pressed.set(false);
    }

    /// Whether the surface takes a press on itself (see the hit test).
    fn takes_pointer(&self) -> bool {
        super::pointer::takes_pointer(self.ivars().pointer.get(), self.ivars().clickable.get())
            || self.ivars().focusable.get()
            || self
                .ivars()
                .shared
                .upgrade()
                .is_some_and(|s| s.hit_all.get())
    }

    /// Whether a hit test that is for a hover finds the surface itself.
    fn takes_hover(&self) -> bool {
        let shared = self.ivars().shared.upgrade();
        self.is_hoverable() && shared.is_some_and(|s| s.hovers.hit.get())
    }

    /// Whether `view` is this surface or one of its own views (the content
    /// view, the effect view), as opposed to a child widget.
    fn is_own_view(&self, view: &NSView) -> bool {
        let content = self.content();
        std::ptr::eq(view, &**self)
            || std::ptr::eq(view, &**content)
            || self
                .ivars()
                .effect
                .borrow()
                .as_deref()
                .is_some_and(|effect| std::ptr::eq(view, effect))
    }

    /// Lay out the shape: corner radii and the shadow.
    ///
    /// Without a shadow, this view's layer clips to the rounded shape.
    /// With one, it cannot (the shadow is drawn outside its bounds), so it
    /// carries the shadow, along a path of the same shape, and the content
    /// and effect layers clip instead, as AppKit requires.
    ///
    /// Equal radii, or radii that are either one value or zero, are
    /// `cornerRadius` with `maskedCorners`, which the border follows.
    /// Unequal radii clip through a `CAShapeLayer` mask; the border is then
    /// drawn with the largest radius under the mask.
    pub(super) fn update_shape(&self) {
        let Some(host) = self.layer() else {
            return;
        };
        let shadow = self.effective_shadow().map(|(_, s)| s);
        let radii = self.effective_radii();
        let bounds = self.bounds();
        // Whether the layer's minimum y is the view's top edge, by AppKit's
        // own view-to-layer mapping (the layer's geometry flag alone does
        // not say: an ancestor's can flip it).
        let top_is_min_y = {
            let top = self.convertPointToLayer(NSPoint::new(0.0, 0.0));
            top.y <= bounds.size.height / 2.0
        };
        let corners = CornerSpec::of(radii, top_is_min_y);
        let mut clips: Vec<Retained<CALayer>> = Vec::new();
        let mut others: Vec<Retained<CALayer>> = Vec::new();
        let inner: Vec<Retained<CALayer>> = [Some(self.content().into_super())]
            .into_iter()
            .chain([self.ivars().effect.borrow().clone()])
            .flatten()
            .filter_map(|view| view.layer())
            .collect();
        if shadow.is_some() {
            clips.extend(inner);
            others.push(host.clone());
        } else {
            clips.push(host.clone());
            others.extend(inner);
        }
        let mask_path =
            (!corners.uniform).then(|| rounded_path(bounds, radii, corners.top_is_min_y));
        for layer in &clips {
            layer.setMasksToBounds(true);
            if corners.uniform {
                corners.apply(layer);
            } else {
                // The mask rounds each corner; a radius would round them
                // all to the largest.
                layer.setCornerRadius(0.0);
            }
            match mask_path.as_ref() {
                // Reshape the mask already there rather than replace it: a
                // mask is a standalone layer, so inside a `Transaction` its
                // new path animates from the old one, corner by corner.
                Some(path) => match layer.mask().and_then(|m| m.downcast::<CAShapeLayer>().ok()) {
                    Some(mask) => {
                        // Where the corners are on screen: mid-animation,
                        // the presentation's path, so an interrupted
                        // change carries on from there instead of jumping
                        // to the last target first; else the model's.
                        // SAFETY: `presentationLayer` returns a copy of the
                        // layer as displayed (or nil), read on the main
                        // thread.
                        let presented = unsafe { mask.presentationLayer() };
                        let from = presented
                            .and_then(|p| p.downcast::<CAShapeLayer>().ok())
                            .and_then(|p| p.path())
                            .or_else(|| mask.path());
                        mask.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), bounds.size));
                        mask.setPath(Some(path));
                        if let Some(shared) = self.ivars().shared.upgrade() {
                            super::animation::animate_layer(
                                &shared,
                                &mask,
                                ns_string!("path"),
                                from.as_deref().map(|p| {
                                    // SAFETY: a CGPath is a CoreFoundation
                                    // object, toll-free an object.
                                    unsafe { &*(p as *const CGPath).cast::<AnyObject>() }
                                }),
                            );
                        }
                    }
                    None => {
                        let mask = shape_mask(path, bounds);
                        // SAFETY: the mask is a new layer with no
                        // superlayer, owned by `layer` from here on.
                        unsafe { layer.setMask(Some(&mask)) };
                    }
                },
                // SAFETY: clearing the mask is always valid.
                None => unsafe { layer.setMask(None) },
            }
        }
        for layer in &others {
            layer.setMasksToBounds(false);
            // SAFETY: clearing the mask is always valid.
            unsafe { layer.setMask(None) };
        }
        // This view's layer draws the background and border rounded
        // either way, unless the mask on it does.
        if corners.uniform || shadow.is_some() {
            corners.apply(&host);
        }
        match shadow {
            Some(shadow) => {
                host.setShadowOpacity(1.0);
                // Positive y is down. The offset is in the layer's own
                // space, whose y runs down when its minimum y is the top
                // edge (as in this flipped hierarchy) and up otherwise.
                let down = if corners.top_is_min_y { 1.0 } else { -1.0 };
                host.setShadowOffset(CGSize::new(
                    f64::from(shadow.offset_x),
                    down * f64::from(shadow.offset_y),
                ));
                // `blur` is a blur radius in the CSS sense, about twice
                // Core Animation's `shadowRadius`.
                host.setShadowRadius(f64::from(shadow.blur) / 2.0);
                let path = rounded_path(bounds, radii, corners.top_is_min_y);
                host.setShadowPath(Some(&path));
            }
            None => {
                host.setShadowOpacity(0.0);
                host.setShadowPath(None);
            }
        }
        self.update_border_stroke();
    }

    pub(super) fn is_clickable(&self) -> bool {
        self.ivars().clickable.get()
    }

    /// `Modal`.
    pub(super) fn set_modal(&self, modal: bool) {
        self.ivars().modal.set(modal);
    }

    pub(super) fn is_modal(&self) -> bool {
        self.ivars().modal.get()
    }

    /// `ModalToolbar`.
    pub(super) fn set_modal_toolbar(&self, toolbar: ModalToolbar) {
        self.ivars().modal_toolbar.set(toolbar);
    }

    pub(super) fn modal_toolbar(&self) -> ModalToolbar {
        self.ivars().modal_toolbar.get()
    }

    /// The label set on the surface (`AccessibilityLabel`), without the
    /// name `accessibilityLabel` makes up for an unlabelled clickable
    /// surface from the text inside it.
    pub(super) fn explicit_label(&self) -> Option<String> {
        // SAFETY: NSView's `accessibilityLabel` takes no arguments and
        // returns an NSString or nil; `NSView` is this class's superclass.
        let own: Option<Retained<NSString>> = unsafe {
            msg_send![
                super(self, <NSView as objc2::ClassType>::class()),
                accessibilityLabel
            ]
        };
        own.map(|label| label.to_string())
            .filter(|label| !label.is_empty())
    }

    pub(super) fn is_focusable(&self) -> bool {
        self.ivars().focusable.get()
    }

    fn set_focusable(&self, enabled: bool) {
        self.ivars().focusable.set(enabled);
        if !enabled {
            // No longer focusable: give up keyboard focus.
            if let Some(window) = self.window() {
                let focused = window
                    .firstResponder()
                    .is_some_and(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), self));
                if focused {
                    window.makeFirstResponder(None);
                }
            }
        }
    }

    fn set_hoverable(&self, enabled: bool) {
        if self.ivars().hoverable.replace(enabled) != enabled {
            let _: () = unsafe { msg_send![self, updateTrackingAreas] };
            // The next area says so again.
            self.set_inside(false);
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
            if shared.refuse_change(self) {
                return;
            }
            shared.dispatch(Event::Clicked {
                id: self.ivars().id,
            });
        }
    }

    pub(super) fn id(&self) -> WidgetId {
        self.ivars().id
    }

    pub(super) fn is_hoverable(&self) -> bool {
        self.ivars().hoverable.get()
    }

    pub(super) fn is_hovered(&self) -> bool {
        self.ivars().hovered.get()
    }

    /// Whether the surface is shown and hoverable.
    pub(super) fn may_hover(&self) -> bool {
        self.is_hoverable() && !self.isHiddenOrHasHiddenAncestor()
    }

    /// Whether AppKit says that the pointer is in its tracking area.
    pub(super) fn is_inside(&self) -> bool {
        self.ivars().inside.get()
    }

    /// The pointer came into the surface's tracking area, or left it.
    pub(super) fn set_inside(&self, inside: bool) {
        self.ivars().inside.set(inside);
    }

    /// Whether `point` of the window is in what is in view of the surface.
    pub(super) fn has(&self, point: NSPoint) -> bool {
        let at = self.convertPoint_fromView(point, None);
        self.mouse_inRect(at, self.visibleRect())
    }

    /// AppKit says that the pointer did either.
    fn crossed(&self, event: &NSEvent, inside: bool) {
        self.set_inside(inside);
        let (Some(shared), Some(window)) = (self.ivars().shared.upgrade(), self.window()) else {
            return;
        };
        let point = event.locationInWindow();
        if inside {
            let point = shared.hovers.entered_at(self, &window, point);
            return shared.hover_moved(&window, point, Why::Entered);
        }
        if self.is_hovered() && shared.is_over(&window, self) {
            // It left an area that was there before, and is in this one: the
            // hover goes on, and is watched.
            return shared.watch_hovers();
        }
        shared.hover_moved(&window, point, Why::Left);
        // Something else may have the pointer at the same place.
        if self.is_hovered() && !shared.state.borrow().applying {
            self.dispatch_hover(false);
        }
    }

    /// The pointer came or went. Under an alert that blocks the window the
    /// report waits until the alert is gone.
    pub(super) fn dispatch_hover(&self, hovered: bool) {
        self.ivars().hovered.set(hovered);
        // The end of a hover is told when `Hoverable` went off, too.
        let ends = !hovered && self.ivars().reported_hover.get();
        if let Some(shared) = self.ivars().shared.upgrade() {
            shared.hovers.set(self.ivars().id, hovered);
            if self.is_hoverable() || ends {
                if shared.is_blocked(self.window()) {
                    return;
                }
                self.ivars().reported_hover.set(hovered);
                shared.dispatch(Event::HoverChanged {
                    id: self.ivars().id,
                    hovered,
                });
            }
        }
    }

    /// Report the hover state if an alert kept a change of it back.
    pub(super) fn report_hover(&self) {
        let hovered = self.ivars().hovered.get();
        if hovered != self.ivars().reported_hover.get() {
            self.dispatch_hover(hovered);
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

/// The text of the labels under `view`, in subview order.
fn collect_texts(view: &NSView, texts: &mut Vec<String>) {
    for child in view.subviews().iter() {
        // What the user cannot see or assistive apps are not told about
        // is not part of the name: hidden views, a label whose cell (its
        // element) is out of the tree, and accessibility-hidden surfaces
        // and scroll views with their content.
        if child.isHidden() {
            continue;
        }
        if let Some(surface) = child.downcast_ref::<SurfaceView>() {
            if surface.ivars().a11y_hidden.get() {
                continue;
            }
        }
        if let Some(scroll) = child.downcast_ref::<NSScrollView>() {
            if !scroll.isAccessibilityElement() {
                continue;
            }
        }
        if let Some(field) = child.downcast_ref::<NSTextField>() {
            let exposed = field
                .cell()
                .is_none_or(|cell| cell.isAccessibilityElement());
            if !field.isEditable() && exposed {
                let text = field.stringValue().to_string();
                if !text.is_empty() {
                    texts.push(text);
                }
            }
        }
        collect_texts(&child, texts);
    }
}

/// Keyboard focus in a view about to leave its window: the focused view
/// (a field, whose field editor was first responder; a text view; or any
/// other view, such as a clickable surface) and, when editing text, the
/// selection.
struct Editing {
    window: Retained<NSWindow>,
    view: Retained<NSView>,
    selection: Option<NSRange>,
}

impl Editing {
    /// The focus under `container`, if it is there.
    fn inside(container: &NSView) -> Option<Self> {
        let window = container.window()?;
        let responder = window.firstResponder()?;
        let (view, selection) = match responder.downcast::<NSTextView>() {
            Ok(text) => (focused_view(&text)?, Some(text.selectedRange())),
            Err(responder) => (responder.downcast::<NSView>().ok()?, None),
        };
        if !view.isDescendantOf(container) {
            return None;
        }
        Some(Self {
            window,
            view,
            selection,
        })
    }

    /// Focus the view again, which resumes editing its text, and restore
    /// the selection.
    fn resume(self) {
        if !self.window.makeFirstResponder(Some(&self.view)) {
            return;
        }
        let Some(selection) = self.selection else {
            return;
        };
        let editor = match self.view.downcast_ref::<NSControl>() {
            Some(control) => control
                .currentEditor()
                .and_then(|e| e.downcast::<NSTextView>().ok()),
            None => self.view.downcast::<NSTextView>().ok(),
        };
        if let Some(editor) = editor {
            let length = editor.string().length();
            if selection.location + selection.length <= length {
                editor.setSelectedRange(selection);
            }
        }
    }
}

/// The view a text view edits for: the field, for a field editor (its
/// delegate), or the text view itself.
fn focused_view(text: &NSTextView) -> Option<Retained<NSView>> {
    if text.isFieldEditor() {
        // SAFETY: a field editor's delegate is the field it edits.
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![text, delegate] };
        delegate?.downcast::<NSView>().ok()
    } else {
        Some(text.retain().into_super().into_super())
    }
}

/// Whether an input method is composing in a text widget under `container`.
fn composing_inside(container: &NSView) -> bool {
    let Some(responder) = container
        .window()
        .and_then(|window| window.firstResponder())
    else {
        return false;
    };
    let Ok(text) = responder.downcast::<NSTextView>() else {
        return false;
    };
    text.hasMarkedText() && focused_view(&text).is_some_and(|view| view.isDescendantOf(container))
}

/// How a surface's corner radii map onto `cornerRadius` and
/// `maskedCorners`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CornerSpec {
    radius: f64,
    /// `CACornerMask` bits.
    masked: usize,
    /// One radius (or zero) everywhere: no mask needed.
    uniform: bool,
    /// Whether the layer's minimum y is the top edge.
    top_is_min_y: bool,
}

impl CornerSpec {
    pub(super) fn of(radii: CornerRadii, top_is_min_y: bool) -> Self {
        // `CACornerMask`: kCALayerMinXMinYCorner 1, MaxXMinY 2, MinXMaxY 4,
        // MaxXMaxY 8.
        let (tl, tr, bl, br) = if top_is_min_y {
            (1, 2, 4, 8)
        } else {
            (4, 8, 1, 2)
        };
        let corners = [
            (radii.top_left, tl),
            (radii.top_right, tr),
            (radii.bottom_right, br),
            (radii.bottom_left, bl),
        ];
        let radius = corners.iter().map(|(r, _)| *r).fold(0.0f32, f32::max);
        let uniform = corners.iter().all(|(r, _)| *r == 0.0 || *r == radius);
        let masked = if uniform {
            corners
                .iter()
                .filter(|(r, _)| *r > 0.0)
                .map(|(_, bit)| bit)
                .sum()
        } else {
            15
        };
        Self {
            radius: f64::from(radius),
            masked: if radius == 0.0 { 15 } else { masked },
            uniform,
            top_is_min_y,
        }
    }

    /// Set the radius and the rounded corners on `layer`. The radius is
    /// limited to half the layer's shorter side, as `rounded_path` limits
    /// it: past that Core Animation draws nothing in a masking layer, and a
    /// pill radius (999) would make the surface vanish. The surface applies
    /// it again whenever its frame changes (`update_shape`).
    fn apply(&self, layer: &CALayer) {
        let size = layer.bounds().size;
        let limit = (size.width.min(size.height) / 2.0).max(0.0);
        layer.setCornerRadius(self.radius.min(limit));
        // SAFETY: `maskedCorners` is a `CACornerMask` (NSUInteger) property.
        let _: () = unsafe { msg_send![layer, setMaskedCorners: self.masked] };
    }
}

/// A rounded rectangle with a radius per corner, each limited to half the
/// shorter side.
pub(super) fn rounded_path(
    bounds: NSRect,
    radii: CornerRadii,
    top_is_min_y: bool,
) -> objc2_core_foundation::CFRetained<CGPath> {
    let (w, h) = (bounds.size.width, bounds.size.height);
    let limit = (w.min(h) / 2.0).max(0.0);
    let r = |v: f32| f64::from(v).min(limit).max(0.0);
    let (top, bottom) = if top_is_min_y { (0.0, h) } else { (h, 0.0) };
    let (tl, tr, br, bl) = (
        r(radii.top_left),
        r(radii.top_right),
        r(radii.bottom_right),
        r(radii.bottom_left),
    );
    let path = CGMutablePath::new();
    let none = std::ptr::null();
    // Corner arcs go through each corner point with `addArcToPoint`.
    // SAFETY: every call appends to a path this function owns, with no
    // transform.
    unsafe {
        CGMutablePath::move_to_point(Some(&path), none, tl, top);
        CGMutablePath::add_arc_to_point(Some(&path), none, w, top, w, bottom, tr);
        CGMutablePath::add_arc_to_point(Some(&path), none, w, bottom, 0.0, bottom, br);
        CGMutablePath::add_arc_to_point(Some(&path), none, 0.0, bottom, 0.0, top, bl);
        CGMutablePath::add_arc_to_point(Some(&path), none, 0.0, top, w, top, tl);
        CGMutablePath::close_subpath(Some(&path));
    }
    // SAFETY: a mutable path is a path.
    unsafe { objc2_core_foundation::CFRetained::cast_unchecked(path) }
}

/// A mask layer for `bounds` showing `path`.
fn shape_mask(path: &CGPath, bounds: NSRect) -> Retained<CALayer> {
    let mask = CAShapeLayer::new();
    mask.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), bounds.size));
    mask.setPath(Some(path));
    Retained::into_super(mask)
}

/// Whether `view` sits in a list row: its nearest surface ancestor has the
/// `ListItem` role (a `List`'s rows; see `icons::ROW_ICON_BOX`).
pub(super) fn in_list_row(view: &NSView) -> bool {
    // SAFETY: `superview` is a weak property read on the main thread; each
    // ancestor is retained while it is inspected.
    let mut up = unsafe { view.superview() };
    // The content view, then the effect view when there is a material.
    for _ in 0..3 {
        let Some(ancestor) = up else { return false };
        if let Some(surface) = ancestor.downcast_ref::<SurfaceView>() {
            return surface.ivars().explicit_role.get() == Some(AccessibilityRole::ListItem);
        }
        up = unsafe { ancestor.superview() };
    }
    false
}

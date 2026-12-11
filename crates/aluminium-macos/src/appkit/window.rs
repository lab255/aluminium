//! Windows, the flipped root view, and appearance reporting.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{Event, WindowId};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBackingStoreType, NSColor, NSColorSpace, NSView, NSWindow, NSWindowStyleMask,
    NSWindowTitleVisibility,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use super::app::Shared;
use super::color::ns_color;
use super::violation;

pub(super) struct WindowEntry {
    pub(super) window: Retained<NSWindow>,
    /// Flipped content view; direct widget children go here.
    pub(super) root: Retained<FlippedView>,
    /// Content size requested by `CreateWindow`, to detect OS adjustments.
    pub(super) requested: (f32, f32),
}

impl Shared {
    pub(super) fn report_appearance(
        self: &Rc<Self>,
        window: WindowId,
        appearance: aluminium_core::Appearance,
    ) {
        let changed = {
            let mut st = self.state.borrow_mut();
            if st.appearances.get(&window) == Some(&appearance) {
                false
            } else {
                st.appearances.insert(window, appearance);
                true
            }
        };
        if changed {
            self.dispatch(Event::WindowAppearanceChanged { window, appearance });
        }
    }

    pub(super) fn report_all_appearances(self: &Rc<Self>) {
        let roots = self
            .state
            .borrow()
            .windows
            .iter()
            .map(|(&id, entry)| (id, entry.root.clone()))
            .collect::<Vec<_>>();
        for (id, root) in roots {
            self.report_appearance(id, appearance_from(&root.effectiveAppearance()));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_window(
        self: &Rc<Self>,
        id: WindowId,
        title: &str,
        size: (f32, f32),
        min_size: (f32, f32),
        transparent: bool,
        background: aluminium_core::WindowBackground,
        movable: bool,
        appearance: aluminium_core::WindowAppearance,
    ) {
        let (mtm, delegate, autosave, cascade_from) = {
            let st = self.state.borrow();
            (
                st.mtm,
                st.delegate.clone(),
                st.frame_autosave,
                st.cascade_from,
            )
        };
        let content_rect = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(f64::from(size.0), f64::from(size.1)),
        );
        let mut style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        if transparent {
            style |= NSWindowStyleMask::FullSizeContentView;
        }
        // SAFETY: Standard window creation; we disable release-when-closed
        // below so the `Retained` we hold stays the sole owner.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                content_rect,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: Required for windows created outside a window controller so
        // that closing does not free the object behind our back.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(title));
        window.setContentMinSize(NSSize::new(f64::from(min_size.0), f64::from(min_size.1)));
        window.setMovableByWindowBackground(movable);
        if transparent {
            window.setTitlebarAppearsTransparent(true);
            window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        }
        match background {
            aluminium_core::WindowBackground::Default => {}
            aluminium_core::WindowBackground::Solid(color) => {
                // A window takes a dynamic colour and redraws it per
                // appearance. Whether it is opaque comes from its alpha,
                // which no system colour varies by appearance.
                let color = ns_color(color);
                let opaque = color
                    .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                    .is_none_or(|c| c.alphaComponent() >= 1.0);
                window.setOpaque(opaque);
                window.setBackgroundColor(Some(&color));
            }
            aluminium_core::WindowBackground::Glass => {
                window.setOpaque(false);
                window.setBackgroundColor(Some(&NSColor::clearColor()));
            }
            other => aluminium_core::unhandled!("appkit", "WindowBackground", &other),
        }
        apply_window_appearance(&window, appearance);

        // A flipped content view makes the core's y-down frames map directly
        // onto `setFrame:` with no coordinate conversion.
        let root = FlippedView::new_root(mtm, Rc::downgrade(self), id);
        window.setContentView(Some(&root));
        if let Some(delegate) = &delegate {
            window.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
        }
        let restored = autosave && {
            let name = frame_autosave_name(id);
            // Naming the frame restores a saved one when it exists; the
            // explicit `setFrameUsingName:` reports whether it did. Any
            // size change is reported to the core after the window shows.
            window.setFrameAutosaveName(&name);
            window.setFrameUsingName(&name)
        };
        let cascade_from = if restored {
            // Leave the user's frame alone and keep cascading from the
            // last placed window.
            cascade_from
        } else {
            Some(match cascade_from {
                None => {
                    window.center();
                    window.cascadeTopLeftFromPoint(NSPoint::new(0.0, 0.0))
                }
                Some(point) => window.cascadeTopLeftFromPoint(point),
            })
        };

        let mut st = self.state.borrow_mut();
        st.cascade_from = cascade_from;
        st.window_by_ptr
            .insert(Retained::as_ptr(&window) as usize, id);
        st.windows.insert(
            id,
            WindowEntry {
                window,
                root,
                requested: size,
            },
        );
        // Shown after the whole batch so the first paint is fully laid out.
        st.pending_show.push(id);
    }

    pub(super) fn close_window(self: &Rc<Self>, id: WindowId) {
        // Unregister under the borrow, then release it before any AppKit
        // call: closing can end an editing session and re-enter the
        // delegate (see `apply_mutation`), which must find the maps
        // already clean.
        let entry = {
            let mut st = self.state.borrow_mut();
            let Some(entry) = st.windows.remove(&id) else {
                violation(format_args!("CloseWindow for unknown {id:?}"));
                return;
            };
            st.window_by_ptr
                .remove(&(Retained::as_ptr(&entry.window) as usize));
            st.pending_show.retain(|w| *w != id);
            st.appearances.remove(&id);
            st.pending_appearances.remove(&id);
            if st.windows.is_empty() {
                st.cascade_from = None;
            }
            entry
        };
        // Detach first so closing produces no further delegate callbacks.
        entry.window.setDelegate(None);
        let editor = self
            .field_editors
            .borrow_mut()
            .remove(&(Retained::as_ptr(&entry.window) as usize));
        entry.window.orderOut(None);
        entry.window.close();
        drop(editor);
        if self.state.borrow().windows.is_empty() {
            self.stop_all_timers();
        }
    }
}

/// The user-defaults key a window's frame is saved under.
pub(super) fn frame_autosave_name(id: WindowId) -> Retained<NSString> {
    NSString::from_str(&format!("aluminium-window-{}", id.0))
}

pub(super) fn apply_window_appearance(
    window: &NSWindow,
    appearance: aluminium_core::WindowAppearance,
) {
    use aluminium_core::WindowAppearance;
    // SAFETY: AppKit's appearance name constants, read on the main thread.
    let name = match appearance {
        WindowAppearance::System => None,
        WindowAppearance::Light => Some(unsafe { NSAppearanceNameAqua }),
        WindowAppearance::Dark => Some(unsafe { NSAppearanceNameDarkAqua }),
        other => {
            // Keep whatever override the window already has.
            aluminium_core::unhandled!("appkit", "WindowAppearance", &other);
            return;
        }
    };
    let value = name.and_then(NSAppearance::appearanceNamed);
    window.setAppearance(value.as_deref());
}

/// Light or dark, as AppKit itself decides it for an appearance, rather
/// than by the spelling of its name. A name can say "Dark" for an
/// appearance that draws light: one made with `appearanceNamed:` from a
/// high-contrast dark name, for instance, which AppKit draws as Aqua.
pub(super) fn appearance_from(appearance: &NSAppearance) -> aluminium_core::Appearance {
    // SAFETY: AppKit's appearance name constants, read on the main thread.
    let (aqua, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let best = appearance.bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[aqua, dark]));
    if best.is_some_and(|name| &*name == dark) {
        aluminium_core::Appearance::Dark
    } else {
        aluminium_core::Appearance::Light
    }
}

pub(super) struct FlippedViewIvars {
    root: RefCell<Option<(Weak<Shared>, WindowId)>>,
    /// `AccessibilityHidden` on the widget this view belongs to: it then
    /// answers no accessibility children, taking its subtree out.
    a11y_hidden: Cell<bool>,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond calling super
    // initializers (done in `new`); `FlippedView` has no `Drop` impl.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumFlippedView"]
    #[ivars = FlippedViewIvars]
    /// Plain container view with a top-left, y-down coordinate system so the
    /// core's frames apply verbatim.
    pub(super) struct FlippedView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for FlippedView {}

    impl FlippedView {
        // SAFETY: `isFlipped` returns BOOL; overriding it is supported.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            let Some((weak, window)) = self.ivars().root.borrow().as_ref().cloned() else {
                return;
            };
            let Some(shared) = weak.upgrade() else { return };
            let appearance = appearance_from(&self.effectiveAppearance());
            if shared.state.borrow().applying {
                shared.state.borrow_mut().pending_appearances.insert(window, appearance);
                return;
            }
            shared.report_appearance(window, appearance);
        }

        // SAFETY: overrides the NSAccessibility method with the same
        // signature; returns an autoreleased array or nil.
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            if self.ivars().a11y_hidden.get() {
                Some(NSArray::new())
            } else {
                // SAFETY: the superclass implementation takes no arguments.
                unsafe { msg_send![super(self), accessibilityChildren] }
            }
        }
    }
);

impl FlippedView {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FlippedViewIvars {
            root: RefCell::new(None),
            a11y_hidden: Cell::new(false),
        });
        // SAFETY: `NSView`'s designated initializer, called on an allocated
        // instance with initialized ivars.
        unsafe {
            msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))]
        }
    }

    /// Take this view's subtree out of the accessibility tree, or put it
    /// back.
    pub(super) fn set_a11y_hidden(&self, hidden: bool) {
        self.ivars().a11y_hidden.set(hidden);
    }

    fn new_root(mtm: MainThreadMarker, shared: Weak<Shared>, window: WindowId) -> Retained<Self> {
        let view = Self::new(mtm);
        *view.ivars().root.borrow_mut() = Some((shared, window));
        view
    }
}

//! Windows, the flipped root view, and appearance reporting.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::protocol::{
    Event, Key, Modifiers, WidgetId, WindowActivation, WindowControls, WindowId, WindowInsets,
    WindowPlacement, WindowStyle,
};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBackingStoreType, NSColor, NSColorSpace, NSEvent, NSEventType, NSMenuItem, NSResponder,
    NSView, NSWindow, NSWindowStyleMask, NSWindowTitleVisibility, NSWindowToolbarStyle,
};
use objc2_foundation::{
    NSArray, NSObjectProtocol, NSPoint, NSRange, NSRect, NSSize, NSString, NSUndoManager,
};

use super::app::Shared;
use super::color::ns_color;
use super::surface::SurfaceView;
use super::violation;

pub(super) struct WindowEntry {
    pub(super) window: Retained<NSWindow>,
    /// Flipped content view; direct widget children go here.
    pub(super) root: Retained<FlippedView>,
    /// Content size requested by `CreateWindow`, to detect OS adjustments.
    pub(super) requested: (f32, f32),
    /// The style it was created with.
    pub(super) style: WindowStyle,
    /// The insets last reported with `WindowInsetsChanged` (zero until
    /// one is sent).
    pub(super) insets: WindowInsets,
    /// The content size the core last heard of (`CreateWindow`'s or a
    /// `WindowResized`), so a change AppKit makes while a batch is
    /// applied (a toolbar added to a window whose content sits below it)
    /// is reported after the batch.
    pub(super) content_size: (f32, f32),
    /// The window's toolbar, from `SetToolbar` (see `toolbar.rs`).
    pub(super) toolbar: Option<super::toolbar::Toolbar>,
    /// The sidebar layout hosting the root's split view (`sidebar.rs`).
    pub(super) sidebar: Option<super::sidebar::SidebarHost>,
    /// The name its frame is saved under; empty when it is not saved.
    pub(super) autosave: String,
    /// Whether opening it activates the app.
    pub(super) activation: WindowActivation,
    /// Where to put it as it first shows: `Auto` once a saved frame has
    /// been restored.
    pub(super) placement: WindowPlacement,
    /// A status item's popover panel (`status_popover.rs`).
    pub(super) status_popover: Option<super::status_popover::StatusPopover>,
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

    /// Report every window whose backing scale differs from the one last
    /// reported (1.0 for a new window): after a window is shown, and when
    /// AppKit says a window's backing properties changed (another display,
    /// another resolution).
    pub(super) fn report_scales(self: &Rc<Self>) {
        if self.state.borrow().applying {
            self.state.borrow_mut().scale_dirty = true;
            return;
        }
        let windows = self
            .state
            .borrow()
            .windows
            .iter()
            .map(|(&id, entry)| (id, entry.window.clone()))
            .collect::<Vec<_>>();
        for (window, native) in windows {
            let scale = native.backingScaleFactor() as f32;
            let changed = {
                let mut st = self.state.borrow_mut();
                if !st.windows.contains_key(&window) {
                    continue; // closed by an earlier report's reply
                }
                let last = st.scales.entry(window).or_insert(1.0);
                let changed = *last != scale;
                *last = scale;
                changed
            };
            if changed {
                self.dispatch(Event::WindowScaleChanged { window, scale });
            }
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
        window_style: WindowStyle,
        subtitle: &str,
        autosave_name: &str,
        activation: WindowActivation,
        controls: WindowControls,
        placement: WindowPlacement,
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
        let popover_of = match placement {
            WindowPlacement::StatusItem { id } => Some(id),
            _ => None,
        };
        let mut style = super::window_controls::style_mask(controls);
        let full_size = window_style == WindowStyle::FullSizeContent;
        if transparent || full_size {
            style |= NSWindowStyleMask::FullSizeContentView;
        }
        if popover_of.is_some() {
            // No title bar: the core's popover surface is the whole panel.
            style = NSWindowStyleMask::Borderless;
        }
        let window = AluWindow::create(
            mtm,
            Rc::downgrade(self),
            content_rect,
            style,
            controls,
            popover_of.is_some(),
        );
        // SAFETY: Required for windows created outside a window controller so
        // that closing does not free the object behind our back.
        unsafe { window.setReleasedWhenClosed(false) };
        // Hover `Move`s (`pointer.rs`) come from mouse-moved events.
        window.setAcceptsMouseMovedEvents(true);
        window.setTitle(&NSString::from_str(title));
        window.setContentMinSize(NSSize::new(f64::from(min_size.0), f64::from(min_size.1)));
        window.setMovableByWindowBackground(movable);
        if transparent {
            window.setTitlebarAppearsTransparent(true);
            window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        }
        apply_window_style(&window, window_style);
        super::window_controls::apply(&window, controls);
        if !subtitle.is_empty() {
            window.setSubtitle(&NSString::from_str(subtitle));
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
            // The opaque fallback (test-only, `opaque_materials`): the
            // default window background.
            aluminium_core::WindowBackground::Glass if super::surface::opaque_materials() => {}
            aluminium_core::WindowBackground::Glass => {
                window.setOpaque(false);
                window.setBackgroundColor(Some(&NSColor::clearColor()));
            }
            other => aluminium_core::unhandled!("appkit", "WindowBackground", &other),
        }
        apply_window_appearance(&window, appearance);
        let status_popover = popover_of.map(|item| {
            super::status_popover::style(&window, title);
            // The app the user is in, before showing the panel activates
            // this one.
            let current = objc2_app_kit::NSRunningApplication::currentApplication();
            let previous = objc2_app_kit::NSWorkspace::sharedWorkspace()
                .frontmostApplication()
                .filter(|app| app.processIdentifier() != current.processIdentifier());
            super::status_popover::StatusPopover { item, previous }
        });

        // A flipped content view makes the core's y-down frames map directly
        // onto `setFrame:` with no coordinate conversion.
        let root = FlippedView::new_root(mtm, Rc::downgrade(self), id);
        window.setContentView(Some(&root));
        if let Some(delegate) = &delegate {
            window.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
        }
        // Only a window the app named is saved and restored, under the
        // app's name for it: never by open order, which varies (a menu-bar
        // app opens its windows in any order). Unnamed, `size` always wins.
        // A name another open window has is that window's: this one opens
        // as if unnamed (AppKit does not always refuse the name).
        let autosave = autosave
            && !autosave_name.is_empty()
            && !self
                .state
                .borrow()
                .windows
                .values()
                .any(|entry| entry.autosave == autosave_name);
        let restored = autosave && {
            let name = NSString::from_str(autosave_name);
            // Naming the frame restores a saved one when it exists; the
            // explicit `setFrameUsingName:` reports whether it restored.
            // Any size change is reported to the core after the window
            // shows.
            window.setFrameAutosaveName(&name) && window.setFrameUsingName(&name)
        };
        if restored {
            if controls.resizable {
                clamp_to_min_content_size(&window, min_size);
            } else {
                // Only its place: the size is the app's.
                restore_content_size(&window, content_rect.size);
            }
        }
        let cascade_from = if restored || status_popover.is_some() {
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
        // The first window is the focus window until one becomes key.
        st.focus_window.get_or_insert(id);
        st.window_by_ptr
            .insert(Retained::as_ptr(&window) as usize, id);
        st.windows.insert(
            id,
            WindowEntry {
                window,
                root,
                requested: size,
                style: window_style,
                insets: WindowInsets::ZERO,
                content_size: size,
                toolbar: None,
                sidebar: None,
                activation,
                placement: if restored {
                    WindowPlacement::Auto
                } else {
                    placement
                },
                autosave: if autosave {
                    autosave_name.to_string()
                } else {
                    String::new()
                },
                status_popover,
            },
        );
        // Shown after the whole batch so the first paint is fully laid out.
        st.pending_show.push(id);
    }

    /// `SetWindowSubtitle`.
    pub(super) fn set_window_subtitle(&self, id: WindowId, subtitle: &str) {
        let window = self.native_window(id);
        match window {
            Some(window) => window.setSubtitle(&NSString::from_str(subtitle)),
            None => violation(format_args!("SetWindowSubtitle for unknown {id:?}")),
        }
    }

    /// The `NSWindow` of window `id`.
    pub(super) fn native_window(&self, id: WindowId) -> Option<Retained<NSWindow>> {
        self.state
            .borrow()
            .windows
            .get(&id)
            .map(|entry| entry.window.clone())
    }

    /// Report each `FullSizeContent` window whose insets differ from the
    /// ones last reported (zero for a new window), as
    /// `WindowInsetsChanged`; and each window whose content size AppKit
    /// changed while a batch was applied, as `WindowResized`. Runs after
    /// every batch, and when a window resizes, changes full screen or
    /// moves to a display with another scale.
    pub(super) fn report_chrome(self: &Rc<Self>) {
        if self.state.borrow().applying {
            return;
        }
        let windows = self
            .state
            .borrow()
            .windows
            .iter()
            .map(|(&id, entry)| (id, entry.window.clone()))
            .collect::<Vec<_>>();
        for (id, native) in windows {
            let content = content_size(&native);
            let size = (content.width as f32, content.height as f32);
            let resized = {
                let mut st = self.state.borrow_mut();
                let Some(entry) = st.windows.get_mut(&id) else {
                    continue; // closed by an earlier report's reply
                };
                let last = entry.content_size;
                entry.content_size = size;
                (last.0 - size.0).abs() > 0.25 || (last.1 - size.1).abs() > 0.25
            };
            if resized {
                self.dispatch(Event::WindowResized {
                    window: id,
                    width: size.0,
                    height: size.1,
                });
            }
            let insets = content_insets(&native);
            let report = {
                let mut st = self.state.borrow_mut();
                let Some(entry) = st.windows.get_mut(&id) else {
                    continue;
                };
                if entry.style != WindowStyle::FullSizeContent || entry.insets == insets {
                    false
                } else {
                    entry.insets = insets;
                    true
                }
            };
            if report {
                self.dispatch(Event::WindowInsetsChanged { window: id, insets });
            }
        }
    }

    /// Note a `WindowResized` the core is about to hear of.
    pub(super) fn note_content_size(&self, id: WindowId, size: (f32, f32)) {
        if let Some(entry) = self.state.borrow_mut().windows.get_mut(&id) {
            entry.content_size = size;
        }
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
            if st.focus_window == Some(id) {
                st.focus_window = None;
            }
            st.appearances.remove(&id);
            st.scales.remove(&id);
            st.pending_appearances.remove(&id);
            if st.windows.is_empty() {
                st.cascade_from = None;
            }
            entry
        };
        // Its alert or panel goes first, while the window is still up.
        self.close_dialogs_of(id, &entry.window);
        self.close_color_panel_of(&entry.window);
        // Its widgets go with it; their focus loss is not reported.
        let focused = self.state.borrow().focused;
        if focused
            .and_then(|id| self.window_of(id))
            .is_some_and(|w| std::ptr::eq(&*w, &*entry.window))
        {
            self.state.borrow_mut().focused = None;
        }
        let mut entry = entry;
        if let Some(popover) = entry.status_popover.take() {
            self.status_popover_closed(&entry.window, popover);
        }
        // Detach first so closing produces no further delegate callbacks.
        entry.window.setDelegate(None);
        let editor = self
            .field_editors
            .borrow_mut()
            .remove(&(Retained::as_ptr(&entry.window) as usize));
        entry.window.orderOut(None);
        entry.window.close();
        drop(editor);
        // Timers keep running: zero windows is a running state, and the
        // core stops the timers that die with a window itself (see "Lifecycle
        // and quit policy" in `docs/BACKEND_CONTRACT.md`).
    }
}

/// Apply a `WindowStyle` to a new window. `Unified` and `FullSizeContent`
/// share the title bar's row with the toolbar (`NSWindowToolbarStyle
/// Unified`); `FullSizeContent` also runs the content under a transparent
/// title bar (the style mask is set at creation). `Plain` keeps a toolbar
/// in its own row below the title (`Expanded`).
fn apply_window_style(window: &NSWindow, style: WindowStyle) {
    match style {
        WindowStyle::Unified => window.setToolbarStyle(NSWindowToolbarStyle::Unified),
        WindowStyle::FullSizeContent => {
            window.setToolbarStyle(NSWindowToolbarStyle::Unified);
            window.setTitlebarAppearsTransparent(true);
        }
        WindowStyle::Plain => window.setToolbarStyle(NSWindowToolbarStyle::Expanded),
        other => aluminium_core::unhandled!("appkit", "WindowStyle", &other),
    }
}

/// The part of `window`'s content view that its title bar and toolbar
/// cover: the content view's bounds less `contentLayoutRect`, the area
/// AppKit says content can use unobscured. Zero for a window whose content
/// starts below its title bar. Whole points: the title bar's height is.
pub(super) fn content_insets(window: &NSWindow) -> WindowInsets {
    let Some(content) = window.contentView() else {
        return WindowInsets::ZERO;
    };
    let bounds = content.frame();
    let layout = window.contentLayoutRect();
    let top = bounds.size.height - (layout.origin.y + layout.size.height);
    let leading = layout.origin.x - bounds.origin.x;
    let trailing = bounds.size.width - (layout.origin.x + layout.size.width);
    let clean = |v: f64| (v.max(0.0) * 2.0).round() as f32 / 2.0;
    WindowInsets::new(clean(top), clean(leading), clean(trailing))
}

/// Grow a window whose restored frame is smaller than its minimum
/// content size (a frame saved before the app raised the minimum), keeping
/// its top-left corner.
fn clamp_to_min_content_size(window: &NSWindow, min_size: (f32, f32)) {
    let frame = window.frame();
    let content = window.contentRectForFrameRect(frame);
    let width = content.size.width.max(f64::from(min_size.0));
    let height = content.size.height.max(f64::from(min_size.1));
    restore_content_size(window, NSSize::new(width, height));
}

/// Give a window whose frame was restored the content size `size`,
/// keeping its top-left corner.
fn restore_content_size(window: &NSWindow, size: NSSize) {
    let frame = window.frame();
    let content = window.contentRectForFrameRect(frame);
    if content.size == size {
        return;
    }
    let grown = window.frameRectForContentRect(NSRect::new(content.origin, size));
    // y-up: keep the top edge where it was.
    let top = frame.origin.y + frame.size.height;
    let origin = NSPoint::new(frame.origin.x, top - grown.size.height);
    window.setFrame_display(NSRect::new(origin, grown.size), false);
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

/// Light or dark, as AppKit draws an appearance: dark exactly when the
/// label colour resolves light under it. Neither the name nor
/// `bestMatchFromAppearancesWithNames:` is enough: an appearance made with
/// `appearanceNamed:` from a high-contrast dark name draws light, yet
/// matches DarkAqua when the app itself is dark.
pub(super) fn appearance_from(appearance: &NSAppearance) -> aluminium_core::Appearance {
    let label_brightness = super::color::with_appearance(appearance, || {
        NSColor::labelColor()
            .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
            .map(|c| (c.redComponent() + c.greenComponent() + c.blueComponent()) / 3.0)
    });
    let dark = match label_brightness {
        Some(brightness) => brightness > 0.5,
        None => {
            // SAFETY: AppKit's appearance name constants, read on the main
            // thread.
            let (aqua, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
            appearance
                .bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[aqua, dark]))
                .is_some_and(|name| &*name == dark)
        }
    };
    if dark {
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
    /// The root over a hosted sidebar layout (`sidebar.rs`): where it has
    /// no widget, the pointer goes to the split view under it.
    pass_through: Cell<bool>,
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

        /// The window's content view hears when the window moves to a
        /// display with another scale.
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            let Some((weak, _)) = self.ivars().root.borrow().as_ref().cloned() else {
                return;
            };
            if let Some(shared) = weak.upgrade() {
                shared.report_scales();
                shared.report_chrome();
            }
        }

        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: the superclass implementation, same argument.
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            if self.ivars().pass_through.get()
                && hit.as_deref().is_some_and(|h| std::ptr::eq(h, self as &NSView))
            {
                None
            } else {
                hit
            }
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
            pass_through: Cell::new(false),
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

    /// Let the pointer through where this view has no subview.
    pub(super) fn set_pass_through(&self, pass: bool) {
        self.ivars().pass_through.set(pass);
    }

    fn new_root(mtm: MainThreadMarker, shared: Weak<Shared>, window: WindowId) -> Retained<Self> {
        let view = Self::new(mtm);
        *view.ivars().root.borrow_mut() = Some((shared, window));
        view
    }
}

pub(super) struct AluWindowIvars {
    shared: Weak<Shared>,
    /// What the user may do to the window (`window_controls.rs`).
    controls: WindowControls,
    /// The last key-down this window dispatched, so the same event
    /// arriving again through another route (`performKeyEquivalent:`, then
    /// `sendEvent:`) goes straight to AppKit. Holding it keeps its address
    /// from being reused by a later event.
    seen: RefCell<Option<Retained<NSEvent>>>,
    /// How deep in `makeFirstResponder:` calls we are. Moving focus into a
    /// text field makes the field, then its field editor, first responder
    /// through nested calls; only the state after the outermost one
    /// counts.
    responder_depth: Cell<u32>,
    /// When a list in it shows its focus ring (`cues.rs`).
    cues: super::cues::Cues,
    /// The toolbar search field the app last focused (see
    /// [`AluWindow::search_focus_asked`]).
    search: RefCell<Option<SearchFocus>>,
    /// A status item's popover panel: borderless, yet it becomes key
    /// (`status_popover.rs`).
    popover: bool,
}

/// A toolbar search field the app gave the focus, which may still be opening.
struct SearchFocus {
    field: Retained<NSView>,
    began: Instant,
    /// `beginSearchInteraction` is bringing it on screen.
    revealed: bool,
    /// The app or the user wanted something else since, which the end of the
    /// animation must not undo.
    superseded: bool,
    /// The toolbar took the focus from the field, and it is about to come
    /// back.
    away: bool,
    /// The selection to restore with the focus.
    selected: Option<NSRange>,
}

/// How long after the app's focus the field's animation may still end (it
/// takes about 0.2 s on an idle machine).
const REVEAL_LIMIT: Duration = Duration::from_secs(2);

define_class!(
    // SAFETY: NSWindow has no subclassing requirements beyond calling its
    // designated initializer (done in `new`); `AluWindow` has no `Drop`.
    #[unsafe(super(NSWindow, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumWindow"]
    #[ivars = AluWindowIvars]
    /// The window: tracks focus and runs keyboard dispatch (see `focus.rs`
    /// and `keyboard.rs`).
    pub(super) struct AluWindow;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluWindow {}

    impl AluWindow {
        // SAFETY: overrides NSWindow's method with the same signature.
        #[unsafe(method(makeFirstResponder:))]
        fn make_first_responder(&self, responder: Option<&NSResponder>) -> bool {
            let depth = &self.ivars().responder_depth;
            if depth.get() == 0 {
                self.search_focus_moves(responder);
            }
            depth.set(depth.get() + 1);
            if depth.get() == 1 {
                if let Some(target) = responder.and_then(|r| r.downcast_ref::<NSView>()) {
                    self.dismiss_calendar_before_focus(target);
                }
            }
            if let Some(surface) = responder.and_then(|r| r.downcast_ref::<SurfaceView>()) {
                surface.sync_ring(self);
            }
            let shared = self.ivars().shared.upgrade();
            let shared = shared.filter(|_| depth.get() == 1);
            let before = shared.as_ref().and_then(|shared| shared.field_before(self));
            // SAFETY: the superclass implementation, same arguments.
            let made: bool = unsafe { msg_send![super(self), makeFirstResponder: responder] };
            depth.set(depth.get() - 1);
            if depth.get() == 0 {
                if let Some(shared) = shared {
                    shared.focus_moved(self, before);
                    shared.sync_focus();
                }
            }
            made
        }

        // AppKit's Tab ends here. A date picker's does past the last of its
        // parts, and Shift-Tab before the first; AppKit has no public word
        // for which part has the focus, and needs none so.
        // SAFETY: overrides NSWindow's method with the same signature.
        #[unsafe(method(selectKeyViewFollowingView:))]
        fn select_following(&self, view: &NSView) {
            let shared = self.ivars().shared.upgrade();
            if !shared.is_some_and(|shared| shared.leave_view(self, view, true)) {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), selectKeyViewFollowingView: view] };
            }
        }

        // SAFETY: as above.
        #[unsafe(method(selectKeyViewPrecedingView:))]
        fn select_preceding(&self, view: &NSView) {
            let shared = self.ivars().shared.upgrade();
            if !shared.is_some_and(|shared| shared.leave_view(self, view, false)) {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), selectKeyViewPrecedingView: view] };
            }
        }

        // The zoom button, a double click on the title bar, the Zoom menu
        // item and assistive apps all end here.
        // SAFETY: as above.
        #[unsafe(method(zoom:))]
        fn zoom_window(&self, sender: Option<&AnyObject>) {
            if self.ivars().controls.zoomable {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), zoom: sender] };
            }
        }

        // SAFETY: as above.
        #[unsafe(method(performZoom:))]
        fn perform_zoom(&self, sender: Option<&AnyObject>) {
            if self.ivars().controls.zoomable {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), performZoom: sender] };
            } else {
                objc2_app_kit::NSBeep(); // as `performClose:` refuses
            }
        }

        // `performMiniaturize:` refuses by the style mask; this one, which
        // an assistive app's "minimized" reaches, does not.
        // SAFETY: as above.
        #[unsafe(method(miniaturize:))]
        fn miniaturize_window(&self, sender: Option<&AnyObject>) {
            if self.ivars().controls.minimizable {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), miniaturize: sender] };
            }
        }

        // Web editors can keep history entirely outside NSUndoManager.
        // Give a menu selection the same keydown as the shortcut. When
        // WebKit declines it, performKeyEquivalent: below does the native
        // action directly, without generating another key.
        // SAFETY: standard one-argument responder actions.
        #[unsafe(method(undo:))]
        fn undo(&self, sender: Option<&AnyObject>) {
            if self.web_history(sender, false) {
                return;
            }
            // The window's own has none of a page's edits (`history` in
            // `aluminium-apple-web`).
            if let Some(history) = self.page_history() {
                if history.canUndo() {
                    history.undo();
                }
                return;
            }
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), undo: sender] };
        }

        // SAFETY: as above.
        #[unsafe(method(redo:))]
        fn redo(&self, sender: Option<&AnyObject>) {
            if self.web_history(sender, true) {
                return;
            }
            // The window's own has none of a page's edits (`history` in
            // `aluminium-apple-web`).
            if let Some(history) = self.page_history() {
                if history.canRedo() {
                    history.redo();
                }
                return;
            }
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), redo: sender] };
        }

        // SAFETY: as above.
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            if (item.action() == Some(sel!(undo:)) || item.action() == Some(sel!(redo:)))
                && self.web_focus().is_some()
            {
                return true.into();
            }
            if !self.ivars().controls.zoomable && item.action() == Some(sel!(performZoom:)) {
                return false.into();
            }
            // SAFETY: the superclass implementation, same argument.
            unsafe { msg_send![super(self), validateMenuItem: item] }
        }

        // SAFETY: as above.
        #[unsafe(method(resignKeyWindow))]
        fn resign_key_window(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), resignKeyWindow] };
            self.search_focus_over();
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.window_resigned_key(self);
                if self.ivars().popover {
                    shared.status_popover_resigned_key(self);
                }
            }
        }

        // A borderless window cannot become key unless it says so.
        // SAFETY: as above.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            if self.ivars().popover {
                return true.into();
            }
            // SAFETY: the superclass implementation takes no arguments.
            unsafe { msg_send![super(self), canBecomeKeyWindow] }
        }

        // SAFETY: as above.
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            if self.ivars().popover {
                return false.into();
            }
            // SAFETY: the superclass implementation takes no arguments.
            unsafe { msg_send![super(self), canBecomeMainWindow] }
        }

        // SAFETY: as above.
        #[unsafe(method(becomeKeyWindow))]
        fn become_key_window(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), becomeKeyWindow] };
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.window_became_key(self);
            }
        }

        // SAFETY: as above.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            let native = || {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), sendEvent: event] };
                true
            };
            let Some(shared) = self.ivars().shared.upgrade() else {
                native();
                return;
            };
            shared.state.borrow_mut().in_event += 1;
            if event.r#type() == NSEventType::KeyDown {
                self.search_focus_for_key();
            }
            if super::keyboard::turns_away(event) {
                self.search_focus_over();
            }
            let key = super::cues::begin(&shared, self, event);
            let before = shared.begin_input(self, event);
            // WebKit sends a key the page left unhandled back here: the
            // same event, dispatched again on purpose.
            if event.r#type() == NSEventType::KeyDown
                && (super::keyboard::is_web_resend(event) || !self.already_seen(event))
            {
                shared.handle_key(self, event, &native);
            } else if !shared.context_click(self, event) {
                shared.route_pointer(self, event);
                native();
            }
            shared.finish_input(self, event, before);
            shared.event_done();
            super::cues::finish(&shared, self, key);
        }

        // SAFETY: as above.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            let native = || -> bool {
                // SAFETY: the superclass implementation, same argument.
                unsafe { msg_send![super(self), performKeyEquivalent: event] }
            };
            if event.r#type() == NSEventType::KeyDown {
                self.search_focus_for_key();
            }
            // AppKit offers Command keys here before `sendEvent:`. Function
            // keys too, and a page would have F6 before it can lead out of
            // it. Of other keys `sendEvent:` decides.
            let ours = event.r#type() == NSEventType::KeyDown
                && (super::keyboard::is_command_key(event)
                    || (super::keyboard::is_f6(event) && self.web_focus().is_some()))
                && (super::keyboard::is_web_resend(event) || !self.already_seen(event));
            match self.ivars().shared.upgrade().filter(|_| ours) {
                Some(shared) => {
                    shared.state.borrow_mut().in_event += 1;
                    let key = super::cues::begin(&shared, self, event);
                    let handled = shared.handle_key(self, event, &native);
                    shared.event_done();
                    super::cues::finish(&shared, self, key);
                    handled
                }
                None => native(),
            }
        }
    }
);

impl AluWindow {
    pub(super) fn cues(&self) -> &super::cues::Cues {
        &self.ivars().cues
    }

    fn web_focus(&self) -> Option<WidgetId> {
        if !self.isKeyWindow() {
            return None;
        }
        self.ivars().shared.upgrade()?.web_view_responder(self)
    }

    /// The undo manager of the page that has the focus.
    fn page_history(&self) -> Option<Retained<NSUndoManager>> {
        self.web_focus()?;
        self.firstResponder()?.undoManager()
    }

    fn web_history(&self, sender: Option<&AnyObject>, redo: bool) -> bool {
        if !sender.is_some_and(|s| s.downcast_ref::<NSMenuItem>().is_some()) {
            return false;
        }
        let Some(id) = self.web_focus() else {
            return false;
        };
        let mut modifiers = Modifiers::META;
        if redo {
            modifiers |= Modifiers::SHIFT;
        }
        let Some(event) = super::keyboard::key_event(self, Key::Character('z'), modifiers) else {
            return false;
        };
        let shared = self.ivars().shared.upgrade();
        let changes = shared.map_or(0, |s| s.modal_changes(self));
        super::keyboard::remember_web_key(&event, id, changes);
        self.firstResponder()
            .is_some_and(|r| r.performKeyEquivalent(&event))
    }

    /// The app gives the toolbar search field `field` the focus; an earlier
    /// such request is history.
    pub(super) fn search_focus_asked(&self, field: Retained<NSView>) {
        *self.ivars().search.borrow_mut() = Some(SearchFocus {
            field,
            began: Instant::now(),
            revealed: false,
            superseded: false,
            away: false,
            selected: None,
        });
    }

    /// The app or the user wants something else than the search field the
    /// app focused: another window is key, a menu or dialog is open, the
    /// user pressed Escape, Tab or the mouse.
    pub(super) fn search_focus_over(&self) {
        if let Some(search) = self.ivars().search.borrow_mut().as_mut() {
            search.superseded = true;
        }
    }

    /// The search field the app focused loses the focus, which comes back to
    /// it, with the selection `selected`.
    pub(super) fn search_focus_away(&self, selected: Option<NSRange>) {
        if let Some(search) = self.ivars().search.borrow_mut().as_mut() {
            search.away = true;
            search.selected = selected;
        }
    }

    /// A key goes to this window: to the search field, if the focus is about
    /// to come back to it, and not to the window, where a letter is lost and
    /// Return presses the default button.
    fn search_focus_for_key(&self) {
        let field = {
            let search = self.ivars().search.borrow();
            let away = search.as_ref().filter(|search| search.away);
            away.map(|search| search.field.clone())
        };
        if let Some(field) = field.filter(|_| self.isKeyWindow()) {
            super::toolbar::take_focus_back(&field);
        }
    }

    /// `beginSearchInteraction` is about to bring that field on screen. When
    /// its animation ends AppKit focuses the field (again), even if
    /// something else took focus in the meantime; the field asks
    /// [`late_reveal_focus`](Self::late_reveal_focus) first.
    pub(super) fn search_reveal_began(&self) {
        if let Some(search) = self.ivars().search.borrow_mut().as_mut() {
            search.revealed = true;
        }
    }

    /// Whether the app focused `field` so lately that it may still be
    /// opening, and no one focused anything else since.
    pub(super) fn search_focus_stands(&self, field: &NSView) -> bool {
        self.ivars().search.borrow().as_ref().is_some_and(|search| {
            !search.superseded
                && std::ptr::eq(&*search.field, field)
                && (search.away || search.began.elapsed() < REVEAL_LIMIT)
        })
    }

    /// The selection to restore, as the focus is back.
    pub(super) fn search_focus_back(&self) -> Option<NSRange> {
        self.ivars().search.borrow_mut().as_mut()?.selected.take()
    }

    /// `field` is asked to take focus (`selectText:`). Whether that is
    /// AppKit ending its reveal after the app or the user focused something
    /// else, whose choice stands. One that `makeFirstResponder:` sends is
    /// somebody choosing the field.
    pub(super) fn late_reveal_focus(&self, field: &NSView) -> bool {
        if self.ivars().responder_depth.get() > 0 {
            return false;
        }
        let mut slot = self.ivars().search.borrow_mut();
        let late = slot.as_ref().is_some_and(|search| {
            search.revealed
                && search.superseded
                && std::ptr::eq(&*search.field, field)
                && search.began.elapsed() < REVEAL_LIMIT
        });
        if late {
            *slot = None; // it comes once
        }
        late
    }

    // Moving the first responder before dismissing the calendar can
    // leave the panel visible, or prevent the next click reopening it.
    // Keep the dismissal inside the outer focus move: ordering the
    // panel out can itself change the first responder.
    fn dismiss_calendar_before_focus(&self, target: &NSView) {
        let Some(shared) = self.ivars().shared.upgrade() else {
            return;
        };
        let current = shared.state.borrow().focused;
        let Some(picker) = current.and_then(|id| shared.date_picker(id)) else {
            return;
        };
        // The reported focus is app-wide. Another window can move its
        // own first responder while the calendar still has the keyboard.
        let in_this_window = |view: &NSView| {
            view.window()
                .is_some_and(|w| std::ptr::eq(&*w, self as &NSWindow))
        };
        if in_this_window(&picker) && in_this_window(target) && !target.isDescendantOf(&picker) {
            super::pickers::close_calendar_in(&picker);
        }
    }

    /// `responder` is about to become first responder. A widget of ours, or
    /// whatever a user's event focuses, supersedes the app's focus of a
    /// search field (AppKit's own moves do not); the field itself chosen
    /// again makes it good.
    fn search_focus_moves(&self, responder: Option<&NSResponder>) {
        let Some(shared) = self.ivars().shared.upgrade() else {
            return;
        };
        let chosen = shared.state.borrow().in_event > 0
            || responder.is_some_and(|r| shared.widget_for_responder(r).is_some());
        if let Some(search) = self.ivars().search.borrow_mut().as_mut() {
            let field: &NSResponder = &search.field;
            if responder.is_some_and(|r| std::ptr::eq(r, field)) {
                search.superseded = false;
                search.away = false;
            } else if chosen {
                search.superseded = true;
            }
        }
    }

    /// A new window, as an `NSWindow`.
    fn create(
        mtm: MainThreadMarker,
        shared: Weak<Shared>,
        content_rect: NSRect,
        style: NSWindowStyleMask,
        controls: WindowControls,
        popover: bool,
    ) -> Retained<NSWindow> {
        let this = Self::alloc(mtm).set_ivars(AluWindowIvars {
            shared,
            controls,
            seen: RefCell::new(None),
            responder_depth: Cell::new(0),
            cues: Default::default(),
            search: RefCell::new(None),
            popover,
        });
        // SAFETY: NSWindow's designated initializer; we disable
        // release-when-closed in `create_window` so the `Retained` we hold
        // stays the sole owner.
        let window: Retained<Self> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: content_rect,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
        window.into_super()
    }

    /// Whether this key-down was dispatched already; records it if not.
    fn already_seen(&self, event: &NSEvent) -> bool {
        let mut seen = self.ivars().seen.borrow_mut();
        if seen.as_deref().is_some_and(|e| std::ptr::eq(e, event)) {
            return true;
        }
        *seen = Some(event.retain());
        false
    }
}

/// The size the core lays out in: `window`'s content view's, or the
/// root's while a sidebar layout hosts it (the content view then runs
/// under the title bar, the root does not).
pub(super) fn content_size(window: &NSWindow) -> NSSize {
    match window.contentView() {
        Some(view) => match view.downcast::<super::sidebar::WindowHost>() {
            Ok(host) => {
                host.relayout();
                host.root_size()
            }
            Err(view) => view.frame().size,
        },
        None => window.contentRectForFrameRect(window.frame()).size,
    }
}

/// `setContentSize:` for the size the core lays out in (see
/// [`content_size`]).
pub(super) fn set_content_size(window: &NSWindow, size: NSSize) {
    let top = window
        .contentView()
        .and_then(|view| view.downcast::<super::sidebar::WindowHost>().ok())
        .map_or(0.0, |host| host.top_inset());
    window.setContentSize(NSSize::new(size.width, size.height + top));
}

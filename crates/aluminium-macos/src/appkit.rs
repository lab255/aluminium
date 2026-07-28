//! The AppKit implementation of the Aluminium backend contract.
//!
//! Architecture: a single [`Shared`] controller (`Rc`) owns the [`UiCore`]
//! plus a flat `WidgetId -> native view` map. One Objective-C delegate object
//! ([`AluDelegate`]) receives every target/action callback, text-field
//! delegate notification, and window delegate callback, translates it into a
//! protocol [`Event`], and feeds it to the core; the returned mutation batch
//! is applied synchronously, all on the main thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    Event, Mutation, NativeParent, Prop, Rect, Rgba, TextAlign, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::style::DEFAULT_FONT_SIZE;
use aluminium_core::{AluError, Backend, UiCore};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSApplicationTerminateReply, NSBackingStoreType, NSButton, NSColor, NSControl,
    NSControlStateValueOff, NSControlStateValueOn, NSControlTextEditingDelegate, NSEvent,
    NSEventModifierFlags, NSEventType, NSLineBreakMode, NSMenu, NSMenuItem, NSScrollView, NSSlider,
    NSTextAlignment, NSTextField, NSTextFieldDelegate, NSView, NSWindow, NSWindowDelegate,
    NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSProcessInfo, NSRect, NSSize,
    NSString,
};

use crate::measure::{system_font, MacTextMeasurer};

// ---------------------------------------------------------------------------
// Backend entry point
// ---------------------------------------------------------------------------

/// The macOS (AppKit) backend.
///
/// Owns nothing until [`Backend::run`] is called; `run` takes over the main
/// thread, builds the UI through the core's mutation protocol, and drives
/// `NSApplication`'s event loop until the core emits [`Mutation::Quit`].
pub struct MacosBackend {
    _private: (),
}

impl MacosBackend {
    /// Create the backend. Must later be `run` from the process main thread.
    pub fn new() -> Self {
        Self { _private: () }
    }
}

impl Default for MacosBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for MacosBackend {
    fn run(self, core: UiCore) -> Result<(), AluError> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Err(AluError::Backend(
                "the AppKit backend must run on the main thread".into(),
            ));
        };

        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

        core.set_measurer(MacTextMeasurer::new());

        let shared = Rc::new(Shared {
            core,
            state: RefCell::new(State {
                mtm,
                delegate: None,
                windows: HashMap::new(),
                window_by_ptr: HashMap::new(),
                widgets: HashMap::new(),
                widget_by_ptr: HashMap::new(),
                pending_show: Vec::new(),
                applying: false,
                quit: false,
                stopped: false,
            }),
        });
        let delegate = AluDelegate::new(mtm, Rc::downgrade(&shared));
        shared.state.borrow_mut().delegate = Some(delegate.clone());
        // Route `terminate:` (Dock Quit, logout, quit Apple events) through
        // `applicationShouldTerminate:` so the core stays in charge. The
        // application delegate property is weak; `State.delegate` owns it.
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

        install_main_menu(mtm, &app, &delegate);

        let batch = shared.core.init();
        shared.apply(batch);

        if shared.state.borrow().quit {
            return Ok(());
        }

        // Required when launching unbundled (e.g. `cargo run`) so the window
        // comes to the front.
        app.activate();
        app.run();
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Controller state
// ---------------------------------------------------------------------------

/// A native widget handle, one variant per [`WidgetKind`].
enum NativeWidget {
    Label(Retained<NSTextField>),
    Button(Retained<NSButton>),
    TextInput(Retained<NSTextField>),
    Checkbox(Retained<NSButton>),
    Slider(Retained<NSSlider>),
    Scroll {
        scroll: Retained<NSScrollView>,
        /// Flipped document view that scroll children are parented into.
        content: Retained<FlippedView>,
    },
}

struct WidgetEntry {
    kind: WidgetKind,
    widget: NativeWidget,
    /// Current font parameters, so `FontSize` and `Bold` compose.
    font_size: f32,
    bold: bool,
}

struct WindowEntry {
    window: Retained<NSWindow>,
    /// Flipped content view; direct widget children go here.
    root: Retained<FlippedView>,
    /// Content size requested by `CreateWindow`, to detect OS adjustments.
    requested: (f32, f32),
}

/// Mutable backend state behind the [`Shared`] controller.
struct State {
    mtm: MainThreadMarker,
    /// The one delegate object receiving all AppKit callbacks. Set once
    /// before `init` and never changed. This is the delegate's only strong
    /// reference — AppKit's delegate/target properties are weak, and the
    /// delegate refers back to [`Shared`] weakly — so it drops with the
    /// controller when `run` returns.
    delegate: Option<Retained<AluDelegate>>,
    windows: HashMap<WindowId, WindowEntry>,
    /// NSWindow pointer -> id, for window delegate callbacks.
    window_by_ptr: HashMap<usize, WindowId>,
    widgets: HashMap<WidgetId, WidgetEntry>,
    /// NSControl pointer -> id, for target/action + text delegate dispatch.
    widget_by_ptr: HashMap<usize, WidgetId>,
    /// Windows created in the current batch, shown after it is applied.
    pending_show: Vec<WindowId>,
    /// True while a mutation batch is being applied; suppresses any event
    /// AppKit might echo for programmatic property sets.
    applying: bool,
    quit: bool,
    stopped: bool,
}

/// The controller: the core plus all native handles, everything on the main
/// thread. `run`'s `Rc` is the only strong handle — the delegate object
/// holds a `Weak` — so the core and all native views are released when
/// `run` returns.
struct Shared {
    core: UiCore,
    state: RefCell<State>,
}

/// Contract-violation handling: loud in debug, ignored (logged) in release.
fn violation(args: fmt::Arguments<'_>) {
    if cfg!(debug_assertions) {
        panic!("aluminium-macos: protocol violation: {args}");
    } else {
        eprintln!("aluminium-macos: ignoring protocol violation: {args}");
    }
}

impl Shared {
    /// Translate one user interaction into a core event and apply the
    /// resulting batch. Never re-entered: AppKit delivers callbacks one at a
    /// time on the main thread, and `applying` filters programmatic echoes.
    fn dispatch(self: &Rc<Self>, event: Event) {
        if self.state.borrow().applying {
            return;
        }
        let batch = self.core.handle_event(event);
        self.apply(batch);
    }

    /// Apply a mutation batch in order, then perform deferred work: show
    /// newly created windows and stop the event loop on `Quit`.
    fn apply(self: &Rc<Self>, batch: Vec<Mutation>) {
        self.state.borrow_mut().applying = true;
        for mutation in batch {
            self.apply_mutation(mutation);
        }
        let (pending, quit, mtm) = {
            let mut st = self.state.borrow_mut();
            st.applying = false;
            (std::mem::take(&mut st.pending_show), st.quit, st.mtm)
        };
        for id in pending {
            let shown = {
                let st = self.state.borrow();
                st.windows
                    .get(&id)
                    .map(|entry| (entry.window.clone(), entry.requested))
            };
            let Some((window, requested)) = shown else {
                continue; // window closed within its creation batch
            };
            window.makeKeyAndOrderFront(None);
            // Contract: report the actual content size if the OS granted a
            // different one (e.g. clamped by the minimum content size).
            let actual = window.contentRectForFrameRect(window.frame()).size;
            let (w, h) = (actual.width as f32, actual.height as f32);
            if (w - requested.0).abs() > 0.5 || (h - requested.1).abs() > 0.5 {
                self.dispatch(Event::WindowResized {
                    window: id,
                    width: w,
                    height: h,
                });
            }
        }
        if quit {
            self.stop_event_loop(mtm);
        }
    }

    /// Apply one mutation.
    ///
    /// Invariant (here and in every helper below): no `state` borrow is
    /// held across a call into AppKit. AppKit calls can synchronously
    /// re-enter the delegate — e.g. removing or unfocusing a text field
    /// with an active editing session fires its cell's action — and every
    /// callback starts by borrowing `state`, so a borrow held across the
    /// call would panic. Native handles are cloned out under a short
    /// borrow and the AppKit work happens after it is released.
    fn apply_mutation(self: &Rc<Self>, mutation: Mutation) {
        match mutation {
            Mutation::CreateWindow {
                window,
                title,
                width,
                height,
                min_width,
                min_height,
            } => self.create_window(window, &title, (width, height), (min_width, min_height)),
            Mutation::SetWindowTitle { window, title } => {
                let handle = self
                    .state
                    .borrow()
                    .windows
                    .get(&window)
                    .map(|entry| entry.window.clone());
                match handle {
                    Some(win) => win.setTitle(&NSString::from_str(&title)),
                    None => violation(format_args!("SetWindowTitle for unknown {window:?}")),
                }
            }
            Mutation::Create {
                id,
                kind,
                parent,
                props,
            } => self.create_widget(id, kind, parent, props),
            Mutation::SetProp { id, prop } => {
                // The entry is taken out of the map while the prop lands: a
                // re-entrant callback looking the widget up mid-set finds
                // nothing and returns.
                let entry = self.state.borrow_mut().widgets.remove(&id);
                match entry {
                    Some(mut entry) => {
                        apply_prop(&mut entry, prop);
                        self.state.borrow_mut().widgets.insert(id, entry);
                    }
                    None => violation(format_args!("SetProp for unknown widget {id}")),
                }
            }
            Mutation::SetFrame { id, frame } => {
                let view = self
                    .state
                    .borrow()
                    .widgets
                    .get(&id)
                    .map(|entry| entry.view().retain());
                match view {
                    Some(view) => view.setFrame(ns_rect(frame)),
                    None => violation(format_args!("SetFrame for unknown widget {id}")),
                }
            }
            Mutation::SetScrollContentSize { id, width, height } => {
                let content = {
                    let st = self.state.borrow();
                    match st.widgets.get(&id) {
                        Some(WidgetEntry {
                            widget: NativeWidget::Scroll { content, .. },
                            ..
                        }) => Some(content.clone()),
                        Some(_) => {
                            violation(format_args!("SetScrollContentSize for non-scroll {id}"));
                            None
                        }
                        None => {
                            violation(format_args!("SetScrollContentSize for unknown widget {id}"));
                            None
                        }
                    }
                };
                if let Some(content) = content {
                    content.setFrameSize(NSSize::new(f64::from(width), f64::from(height)));
                }
            }
            Mutation::Destroy { id } => self.destroy_widget(id),
            Mutation::CloseWindow { window } => self.close_window(window),
            Mutation::Quit => self.state.borrow_mut().quit = true,
        }
    }

    fn create_window(
        self: &Rc<Self>,
        id: WindowId,
        title: &str,
        size: (f32, f32),
        min_size: (f32, f32),
    ) {
        let (mtm, delegate) = {
            let st = self.state.borrow();
            (st.mtm, st.delegate.clone())
        };
        let content_rect = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(f64::from(size.0), f64::from(size.1)),
        );
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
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

        // A flipped content view makes the core's y-down frames map directly
        // onto `setFrame:` with no coordinate conversion.
        let root = FlippedView::new(mtm);
        window.setContentView(Some(&root));
        if let Some(delegate) = &delegate {
            window.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
        }
        window.center();

        let mut st = self.state.borrow_mut();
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

    fn create_widget(
        self: &Rc<Self>,
        id: WidgetId,
        kind: WidgetKind,
        parent: NativeParent,
        props: Vec<Prop>,
    ) {
        let (mtm, delegate) = {
            let st = self.state.borrow();
            (st.mtm, st.delegate.clone())
        };
        let Some(delegate) = delegate else {
            violation(format_args!("Create {id} before delegate installation"));
            return;
        };
        let target: &AnyObject = &delegate;
        let action = Some(sel!(aluAction:));

        let widget = match kind {
            WidgetKind::Label => {
                let label = NSTextField::labelWithString(ns_string!(""), mtm);
                // Support embedded newlines by default; `Wrap` switches the
                // line-break mode.
                label.setUsesSingleLineMode(false);
                label.setMaximumNumberOfLines(0);
                label.setLineBreakMode(NSLineBreakMode::ByClipping);
                NativeWidget::Label(label)
            }
            WidgetKind::Button => {
                // SAFETY: `aluAction:` is defined on `AluDelegate` (the
                // target), taking a single object argument.
                let button = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        ns_string!(""),
                        Some(target),
                        action,
                        mtm,
                    )
                };
                NativeWidget::Button(button)
            }
            WidgetKind::TextInput => {
                let field = NSTextField::textFieldWithString(ns_string!(""), mtm);
                // SAFETY: `AluDelegate` conforms to `NSTextFieldDelegate`.
                unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
                // `textFieldWithString:` (unlike `initWithFrame:`) enables
                // `sendsActionOnEndEditing`, which fires the action on any
                // end of editing (Tab, click-away, teardown of a focused
                // field). The action maps to `Submitted`, which the
                // contract defines as Enter only, so disable it.
                if let Some(cell) = field.cell() {
                    cell.setSendsActionOnEndEditing(false);
                }
                // SAFETY: same selector contract as for buttons.
                unsafe {
                    field.setTarget(Some(target));
                    field.setAction(action);
                }
                NativeWidget::TextInput(field)
            }
            WidgetKind::Checkbox => {
                // SAFETY: same selector contract as for buttons.
                let button = unsafe {
                    NSButton::checkboxWithTitle_target_action(
                        ns_string!(""),
                        Some(target),
                        action,
                        mtm,
                    )
                };
                NativeWidget::Checkbox(button)
            }
            WidgetKind::Slider => {
                // SAFETY: same selector contract as for buttons.
                let slider = unsafe {
                    NSSlider::sliderWithValue_minValue_maxValue_target_action(
                        0.0,
                        0.0,
                        1.0,
                        Some(target),
                        action,
                        mtm,
                    )
                };
                // Contract: `ValueChanged` streams continuously during drag.
                slider.setContinuous(true);
                NativeWidget::Slider(slider)
            }
            WidgetKind::Scroll => {
                let scroll = NSScrollView::new(mtm);
                scroll.setBorderType(objc2_app_kit::NSBorderType::NoBorder);
                scroll.setDrawsBackground(false);
                scroll.setHasVerticalScroller(true);
                scroll.setHasHorizontalScroller(false);
                scroll.setAutohidesScrollers(true);
                let content = FlippedView::new(mtm);
                scroll.setDocumentView(Some(&content));
                NativeWidget::Scroll { scroll, content }
            }
        };

        let mut entry = WidgetEntry {
            kind,
            widget,
            font_size: DEFAULT_FONT_SIZE,
            bold: false,
        };
        // Match the core's measurement font (system font at the default
        // size) even before any FontSize prop arrives.
        update_font(&entry);

        // Resolve the native parent under a short borrow; `addSubview` and
        // the prop setters below run with no borrow held (see the
        // `apply_mutation` invariant).
        let parent_view: Retained<FlippedView> = {
            let st = self.state.borrow();
            match parent {
                NativeParent::Window(window) => match st.windows.get(&window) {
                    Some(win) => win.root.clone(),
                    None => {
                        violation(format_args!("Create {id} in unknown window {window:?}"));
                        return;
                    }
                },
                NativeParent::ScrollContent(scroll_id) => match st.widgets.get(&scroll_id) {
                    Some(WidgetEntry {
                        widget: NativeWidget::Scroll { content, .. },
                        ..
                    }) => content.clone(),
                    Some(_) => {
                        violation(format_args!("Create {id} parent {scroll_id} not a Scroll"));
                        return;
                    }
                    None => {
                        violation(format_args!("Create {id} in unknown scroll {scroll_id}"));
                        return;
                    }
                },
            }
        };
        parent_view.addSubview(entry.view());

        // Apply `Range` before `Value` regardless of prop order: AppKit
        // clamps the slider's value to the current min/max.
        for prop in props
            .iter()
            .filter(|p| matches!(p, Prop::Range { .. }))
            .cloned()
        {
            apply_prop(&mut entry, prop);
        }
        for prop in props
            .into_iter()
            .filter(|p| !matches!(p, Prop::Range { .. }))
        {
            apply_prop(&mut entry, prop);
        }

        let mut st = self.state.borrow_mut();
        // Register controls that emit events for pointer-based dispatch.
        if let Some(control) = entry.control() {
            st.widget_by_ptr
                .insert(control as *const NSControl as *const () as usize, id);
        }
        st.widgets.insert(id, entry);
    }

    fn destroy_widget(self: &Rc<Self>, id: WidgetId) {
        // Unregister under the borrow, then release it: removing a focused
        // text field ends its editing session, which can synchronously
        // fire its action. The re-entrant callback must be able to borrow
        // `state`; it then finds the id gone (and `applying` set) and
        // returns.
        let entry = {
            let mut st = self.state.borrow_mut();
            let Some(entry) = st.widgets.remove(&id) else {
                violation(format_args!("Destroy for unknown widget {id}"));
                return;
            };
            if let Some(control) = entry.control() {
                st.widget_by_ptr
                    .remove(&(control as *const NSControl as *const () as usize));
            }
            entry
        };
        if let NativeWidget::TextInput(field) = &entry.widget {
            // Detach the delegate so no callbacks arrive for a dead id.
            // SAFETY: clearing the delegate is always valid.
            unsafe { field.setDelegate(None) };
        }
        entry.view().removeFromSuperview();
    }

    fn close_window(self: &Rc<Self>, id: WindowId) {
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
            entry
        };
        // Detach first so closing produces no further delegate callbacks.
        entry.window.setDelegate(None);
        entry.window.orderOut(None);
        entry.window.close();
    }

    /// Exit `NSApplication::run` cleanly: `stop:` takes effect only after an
    /// event is processed, so post a no-op event to wake the loop.
    fn stop_event_loop(self: &Rc<Self>, mtm: MainThreadMarker) {
        {
            let mut st = self.state.borrow_mut();
            if st.stopped {
                return;
            }
            st.stopped = true;
        }
        let app = NSApplication::sharedApplication(mtm);
        app.stop(None);
        if let Some(wake) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::ApplicationDefined,
            NSPoint::new(0.0, 0.0),
            NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            0,
            0,
        ) {
            app.postEvent_atStart(&wake, true);
        }
    }
}

// ---------------------------------------------------------------------------
// Widget helpers
// ---------------------------------------------------------------------------

impl WidgetEntry {
    /// The outermost view for this widget (frame target, superview child).
    fn view(&self) -> &NSView {
        match &self.widget {
            NativeWidget::Label(field) | NativeWidget::TextInput(field) => field,
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => button,
            NativeWidget::Slider(slider) => slider,
            NativeWidget::Scroll { scroll, .. } => scroll,
        }
    }

    /// The widget as an `NSControl`, when it is one.
    fn control(&self) -> Option<&NSControl> {
        match &self.widget {
            NativeWidget::Label(field) | NativeWidget::TextInput(field) => Some(field),
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => Some(button),
            NativeWidget::Slider(slider) => Some(slider),
            NativeWidget::Scroll { .. } => None,
        }
    }
}

/// Apply one property. Props that don't apply to the widget's kind are
/// ignored, per the contract.
fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    match prop {
        Prop::Text(text) => match &entry.widget {
            NativeWidget::Label(field) => field.setStringValue(&NSString::from_str(&text)),
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => {
                button.setTitle(&NSString::from_str(&text));
            }
            // Controlled-input rule: writing a value the field already has
            // would reset the caret/selection, so only unequal text lands.
            NativeWidget::TextInput(field) if field.stringValue().to_string() != text => {
                field.setStringValue(&NSString::from_str(&text));
            }
            _ => {}
        },
        Prop::Placeholder(text) => {
            if let NativeWidget::TextInput(field) = &entry.widget {
                field.setPlaceholderString(Some(&NSString::from_str(&text)));
            }
        }
        Prop::Checked(checked) => {
            if let NativeWidget::Checkbox(button) = &entry.widget {
                // AppKit does not fire the action for programmatic setState,
                // so this cannot echo a `Toggled` event.
                button.setState(if checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
        }
        Prop::Value(value) => {
            if let NativeWidget::Slider(slider) = &entry.widget {
                // Programmatic setDoubleValue does not fire the action.
                slider.setDoubleValue(value);
            }
        }
        Prop::Range { min, max } => {
            if let NativeWidget::Slider(slider) = &entry.widget {
                slider.setMinValue(min);
                slider.setMaxValue(max);
            }
        }
        Prop::Enabled(enabled) => {
            if let Some(control) = entry.control() {
                control.setEnabled(enabled);
            }
        }
        Prop::FontSize(size) => {
            entry.font_size = size;
            update_font(entry);
        }
        Prop::Bold(bold) => {
            if matches!(entry.kind, WidgetKind::Label) {
                entry.bold = bold;
                update_font(entry);
            }
        }
        Prop::TextColor(color) => {
            if let NativeWidget::Label(field) = &entry.widget {
                match color {
                    Some(Rgba { r, g, b, a }) => {
                        field.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                            f64::from(r) / 255.0,
                            f64::from(g) / 255.0,
                            f64::from(b) / 255.0,
                            f64::from(a) / 255.0,
                        )));
                    }
                    // `None` restores the adaptive default (dark-mode aware).
                    None => field.setTextColor(Some(&NSColor::labelColor())),
                }
            }
        }
        Prop::Wrap(wrap) => {
            if let NativeWidget::Label(field) = &entry.widget {
                field.setLineBreakMode(if wrap {
                    NSLineBreakMode::ByWordWrapping
                } else {
                    NSLineBreakMode::ByClipping
                });
            }
        }
        Prop::Align(align) => {
            if let NativeWidget::Label(field) = &entry.widget {
                field.setAlignment(match align {
                    TextAlign::Start => NSTextAlignment::Natural,
                    TextAlign::Center => NSTextAlignment::Center,
                    TextAlign::End => NSTextAlignment::Right,
                });
            }
        }
    }
}

/// Push the entry's current font parameters to the native control. Kept in
/// lockstep with [`MacTextMeasurer`] via [`system_font`].
fn update_font(entry: &WidgetEntry) {
    if matches!(entry.kind, WidgetKind::Slider | WidgetKind::Scroll) {
        return;
    }
    if let Some(control) = entry.control() {
        control.setFont(Some(&system_font(entry.font_size, entry.bold)));
    }
}

fn ns_rect(frame: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(f64::from(frame.x), f64::from(frame.y)),
        NSSize::new(f64::from(frame.width), f64::from(frame.height)),
    )
}

// ---------------------------------------------------------------------------
// Main menu
// ---------------------------------------------------------------------------

/// A minimal main menu: one App menu containing Quit (Cmd+Q). Quit routes
/// through `aluQuit:` so the core stays in charge of shutdown.
fn install_main_menu(mtm: MainThreadMarker, app: &NSApplication, delegate: &AluDelegate) {
    let menubar = NSMenu::new(mtm);
    let app_item = NSMenuItem::new(mtm);
    menubar.addItem(&app_item);

    let app_menu = NSMenu::new(mtm);
    let process_name = NSProcessInfo::processInfo().processName();
    let quit_title = NSString::from_str(&format!("Quit {process_name}"));
    // SAFETY: `aluQuit:` is defined on `AluDelegate`, set as target below.
    let quit_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &quit_title,
            Some(sel!(aluQuit:)),
            ns_string!("q"),
        )
    };
    // SAFETY: the target implements the item's action selector.
    unsafe { quit_item.setTarget(Some(delegate)) };
    app_menu.addItem(&quit_item);
    app_item.setSubmenu(Some(&app_menu));

    app.setMainMenu(Some(&menubar));
}

// ---------------------------------------------------------------------------
// Objective-C classes
// ---------------------------------------------------------------------------

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond calling super
    // initializers (done in `new`); `FlippedView` has no `Drop` impl.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumFlippedView"]
    #[ivars = ()]
    /// Plain container view with a top-left, y-down coordinate system so the
    /// core's frames apply verbatim.
    struct FlippedView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for FlippedView {}

    impl FlippedView {
        // SAFETY: `isFlipped` returns BOOL; overriding it is supported.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl FlippedView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: `NSView`'s designated initializer, called on an allocated
        // instance with initialized ivars.
        unsafe {
            msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))]
        }
    }
}

struct DelegateIvars {
    /// Weak, because the strong edge already runs `run` -> [`Shared`] ->
    /// `State.delegate` -> [`AluDelegate`]; a strong reference here would
    /// close an `Rc` cycle and leak the core after `run` returns. Every
    /// callback upgrades or returns.
    shared: Weak<Shared>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `AluDelegate` has no
    // `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumDelegate"]
    #[ivars = DelegateIvars]
    /// The single Objective-C object receiving all control actions, text
    /// notifications, and window delegate callbacks.
    struct AluDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluDelegate {}

    impl AluDelegate {
        // Shared action for every control; dispatched by widget kind.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluAction:))]
        fn alu_action(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let event = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = sender as *const AnyObject as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(entry) = st.widgets.get(&id) else {
                    return;
                };
                match &entry.widget {
                    NativeWidget::Button(_) => Event::Clicked { id },
                    NativeWidget::Checkbox(button) => Event::Toggled {
                        id,
                        value: button.state() == NSControlStateValueOn,
                    },
                    NativeWidget::Slider(slider) => Event::ValueChanged {
                        id,
                        value: slider.doubleValue(),
                    },
                    // A text field's action fires on Enter.
                    NativeWidget::TextInput(_) => Event::Submitted { id },
                    _ => return,
                }
            };
            shared.dispatch(event);
        }

        // Quit menu item: ask the core to close every window; it responds
        // with `CloseWindow`s and a final `Quit`.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluQuit:))]
        fn alu_quit(&self, _sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let mut ids: Vec<WindowId> =
                shared.state.borrow().windows.keys().copied().collect();
            ids.sort();
            for window in ids {
                shared.dispatch(Event::WindowCloseRequested { window });
            }
        }
    }

    // SAFETY: `NSControlTextEditingDelegate` has no safety requirements.
    unsafe impl NSControlTextEditingDelegate for AluDelegate {
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let Some(object) = notification.object() else {
                return;
            };
            let event = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&object) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(WidgetEntry {
                    widget: NativeWidget::TextInput(field),
                    ..
                }) = st.widgets.get(&id)
                else {
                    return;
                };
                Event::TextChanged {
                    id,
                    text: field.stringValue().to_string(),
                }
            };
            shared.dispatch(event);
        }
    }

    // SAFETY: `NSTextFieldDelegate` has no safety requirements.
    unsafe impl NSTextFieldDelegate for AluDelegate {}

    // SAFETY: `NSWindowDelegate` has no safety requirements.
    unsafe impl NSWindowDelegate for AluDelegate {
        // Contract: report the request and let the core decide; never close
        // the window ourselves, hence the constant `false`.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, sender: &NSWindow) -> bool {
            let Some(shared) = self.ivars().shared.upgrade() else {
                // The macro converts only the tail expression to `Bool`.
                return false.into();
            };
            let id = {
                let st = shared.state.borrow();
                let ptr = sender as *const NSWindow as usize;
                if st.applying {
                    None
                } else {
                    st.window_by_ptr.get(&ptr).copied()
                }
            };
            if let Some(window) = id {
                shared.dispatch(Event::WindowCloseRequested { window });
            }
            false
        }

        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, notification: &NSNotification) {
            self.notify_resized(notification);
        }

        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowDidEndLiveResize:))]
        fn window_did_end_live_resize(&self, notification: &NSNotification) {
            self.notify_resized(notification);
        }
    }

    // SAFETY: `NSApplicationDelegate` has no safety requirements.
    unsafe impl NSApplicationDelegate for AluDelegate {
        // Dock "Quit", logout, and quit Apple events arrive as
        // `terminate:` rather than the menu item's `aluQuit:`. Route them
        // through the core exactly like Cmd-Q. AppKit is never allowed to
        // proceed with its own termination while the controller is alive —
        // `TerminateNow` would `exit()` the process inside this callback
        // and `Backend::run` would never return (contract step 5). When
        // the core answers with `Quit`, applying that batch already
        // stopped the event loop, so we cancel AppKit's termination and
        // let `-[NSApplication run]` unwind normally; the process then
        // exits through `main` moments later, so quit gestures still work.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(
            &self,
            _sender: &NSApplication,
        ) -> NSApplicationTerminateReply {
            let Some(shared) = self.ivars().shared.upgrade() else {
                // The controller is gone, so `run` has already returned;
                // nothing is left to shut down in order.
                return NSApplicationTerminateReply::TerminateNow;
            };
            let mut ids: Vec<WindowId> = shared.state.borrow().windows.keys().copied().collect();
            ids.sort();
            for window in ids {
                shared.dispatch(Event::WindowCloseRequested { window });
            }
            NSApplicationTerminateReply::TerminateCancel
        }
    }
);

impl AluDelegate {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { shared });
        // SAFETY: `NSObject`'s `init` called on an allocated instance with
        // initialized ivars.
        unsafe { msg_send![super(this), init] }
    }

    /// Deliver `WindowResized` with the window's current content-area size.
    fn notify_resized(&self, notification: &NSNotification) {
        let Some(shared) = self.ivars().shared.upgrade() else {
            return;
        };
        let Some(object) = notification.object() else {
            return;
        };
        let Ok(window) = object.downcast::<NSWindow>() else {
            return;
        };
        let event = {
            let st = shared.state.borrow();
            if st.applying {
                return;
            }
            let ptr = Retained::as_ptr(&window) as usize;
            let Some(&id) = st.window_by_ptr.get(&ptr) else {
                return;
            };
            let content = window.contentRectForFrameRect(window.frame());
            Event::WindowResized {
                window: id,
                width: content.size.width as f32,
                height: content.size.height as f32,
            }
        };
        shared.dispatch(event);
    }
}

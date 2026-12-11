//! The AppKit implementation of the Aluminium backend contract.
//!
//! Architecture: a single [`Shared`] controller (`Rc`) owns the [`UiCore`]
//! plus a flat `WidgetId -> native view` map. One Objective-C delegate object
//! ([`AluDelegate`]) receives every target/action callback, text-field
//! delegate notification, and window delegate callback, translates it into a
//! protocol [`Event`], and feeds it to the core; the returned mutation batch
//! is applied synchronously, all on the main thread.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    ColorValue, Event, FileDialogKind, FileDialogOptions, ImageFit, Mutation, NativeParent, Prop,
    Rect, Rgba, TextAlign, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::style::DEFAULT_FONT_SIZE;
use aluminium_core::{AluError, Backend, UiCore};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSApplicationTerminateReply, NSAutoresizingMaskOptions,
    NSBackingStoreType, NSBox, NSBoxType, NSButton, NSColor, NSControl, NSControlStateValueOff,
    NSControlStateValueOn, NSControlTextEditingDelegate, NSEvent, NSEventModifierFlags,
    NSEventType, NSImage, NSImageSymbolConfiguration, NSLineBreakMode, NSMenu, NSMenuItem,
    NSModalResponseOK, NSOpenPanel, NSPopUpButton, NSProgressIndicator, NSProgressIndicatorStyle,
    NSSavePanel, NSScrollView, NSSecureTextField, NSSecureTextFieldCell, NSSlider, NSStepper,
    NSSwitch, NSTextAlignment, NSTextDelegate, NSTextField, NSTextFieldCell, NSTextFieldDelegate,
    NSTextView, NSTextViewDelegate, NSTitlePosition, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{
    ns_string, NSArray, NSClassFromString, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSProcessInfo, NSRect, NSSize, NSString, NSTimer,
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
                timers: HashMap::new(),
                timer_by_ptr: HashMap::new(),
                appearances: HashMap::new(),
                pending_appearances: HashMap::new(),
                pending_file_dialogs: Vec::new(),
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

        shared.report_all_appearances();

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
    SecureInput(Retained<NSSecureTextField>),
    Checkbox(Retained<NSButton>),
    Slider(Retained<NSSlider>),
    Scroll {
        scroll: Retained<NSScrollView>,
        /// Flipped document view that scroll children are parented into.
        content: Retained<FlippedView>,
    },
    TextArea {
        /// The enclosing scroll view; this is the frame target.
        scroll: Retained<NSScrollView>,
        /// The editable document view; this is the event source.
        text: Retained<NSTextView>,
    },
    /// Plain layer-backed view; the backing layer's `contentsGravity`
    /// implements all three [`ImageFit`] modes (see [`backing_layer`]).
    Image {
        view: Retained<NSView>,
        symbol: Option<String>,
        tint: Option<Rgba>,
    },
    ProgressBar(Retained<NSProgressIndicator>),
    Select(Retained<NSPopUpButton>),
    Switch(Retained<NSSwitch>),
    RadioGroup {
        /// Dedicated per-group container sized to the frame; the rows are
        /// placed inside it mechanically (see [`layout_radio_rows`]).
        container: Retained<FlippedView>,
        /// One radio-style `NSButton` per item, rebuilt by `Prop::Items`.
        buttons: Vec<Retained<NSButton>>,
        /// Owner-managed selection: the group always has one, per the
        /// contract, and AppKit's same-superview auto-grouping is not
        /// relied on.
        selected: usize,
        /// Carries `Prop::Enabled` onto rows a later `Items` creates.
        enabled: bool,
        /// Target for the rows' `aluRadio:` action; rows are created at
        /// `Items` time, long after `create_widget`'s delegate borrow ends.
        target: Retained<AluDelegate>,
    },
    NumberInput {
        /// Frame target holding the field + stepper composite.
        container: Retained<FlippedView>,
        /// The editable half; commits arrive via `controlTextDidEndEditing:`.
        field: Retained<NSTextField>,
        /// The arrow half; steps and clamps natively, sends `aluStep:`.
        stepper: Retained<NSStepper>,
        /// Last committed value: the revert target for unparsable edits and
        /// the dedupe reference for no-op commits.
        value: f64,
    },
    Divider(Retained<NSBox>),
    /// Stand-in for a widget kind this backend does not implement: an empty
    /// view, so frames, props and destroy for its id stay valid.
    Placeholder(Retained<NSView>),
    Surface {
        view: Retained<SurfaceView>,
        effect: Option<Retained<NSView>>,
        tint: Option<Retained<NSView>>,
        background: Option<Rgba>,
        material: Option<aluminium_core::Material>,
    },
}

struct WidgetEntry {
    kind: WidgetKind,
    widget: NativeWidget,
    /// Current font parameters, so `FontSize` and `Bold` compose.
    font_size: f32,
    bold: bool,
    family: aluminium_core::FontFamily,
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
    timers: HashMap<u64, Retained<NSTimer>>,
    timer_by_ptr: HashMap<usize, u64>,
    appearances: HashMap<WindowId, aluminium_core::Appearance>,
    pending_appearances: HashMap<WindowId, aluminium_core::Appearance>,
    pending_file_dialogs: Vec<(u64, WindowId, FileDialogKind, FileDialogOptions)>,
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
        let (pending, appearances, dialogs, quit, mtm) = {
            let mut st = self.state.borrow_mut();
            st.applying = false;
            (
                std::mem::take(&mut st.pending_show),
                std::mem::take(&mut st.pending_appearances),
                std::mem::take(&mut st.pending_file_dialogs),
                st.quit,
                st.mtm,
            )
        };
        for (window, appearance) in appearances {
            self.report_appearance(window, appearance);
        }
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
        for (id, window, kind, options) in dialogs {
            let path = self.show_file_dialog(window, kind, options);
            self.dispatch(Event::FileDialogCompleted { id, path });
        }
        if quit {
            self.stop_all_timers();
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
                titlebar_transparent,
                background,
                movable_by_background,
                appearance,
                ..
            } => self.create_window(
                window,
                &title,
                (width, height),
                (min_width, min_height),
                titlebar_transparent,
                background,
                movable_by_background,
                appearance,
            ),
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
                ..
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
                let view = {
                    let st = self.state.borrow();
                    st.widgets.get(&id).map(|entry| {
                        (
                            entry.view().retain(),
                            matches!(entry.widget, NativeWidget::Switch(_)),
                        )
                    })
                };
                match view {
                    Some((view, is_switch)) => {
                        // Surface tracking areas need no per-frame rebuild:
                        // they are created with `InVisibleRect`, which
                        // follows the view's geometry automatically.
                        let rect = if is_switch {
                            // NSSwitch draws distorted when stretched: keep
                            // the control at its natural fitting size and
                            // center it in the core's frame instead.
                            centered_natural(&view, ns_rect(frame))
                        } else {
                            ns_rect(frame)
                        };
                        view.setFrame(rect);
                        // Composite widgets place their internal children
                        // per frame (mechanical placement, not layout).
                        self.place_children(id);
                    }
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
            Mutation::SetWindowAppearance { window, appearance } => {
                // Clone the handle out first: `setAppearance:` synchronously
                // fires `viewDidChangeEffectiveAppearance`, which borrows
                // `state`, so the borrow must not span the AppKit call.
                let win = {
                    let st = self.state.borrow();
                    st.windows.get(&window).map(|win| win.window.clone())
                };
                if let Some(win) = win {
                    apply_window_appearance(&win, appearance);
                }
            }
            Mutation::StartTimer { id, ms } => self.start_timer(id, ms),
            Mutation::StopTimer { id } => self.stop_timer(id),
            Mutation::ShowFileDialog {
                id,
                window,
                kind,
                options,
            } => self
                .state
                .borrow_mut()
                .pending_file_dialogs
                .push((id, window, kind, options)),
            other => aluminium_core::unhandled!("appkit", "Mutation", &other),
        }
    }

    fn show_file_dialog(
        &self,
        window: WindowId,
        kind: FileDialogKind,
        options: FileDialogOptions,
    ) -> Option<PathBuf> {
        let mtm = {
            let st = self.state.borrow();
            if !st.windows.contains_key(&window) {
                return None;
            }
            st.mtm
        };
        match kind {
            FileDialogKind::Open => {
                let panel = NSOpenPanel::openPanel(mtm);
                configure_file_panel(&panel, &options);
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(false);
                panel.setAllowsMultipleSelection(false);
                modal_panel_path(&panel)
            }
            FileDialogKind::Save => {
                let panel = NSSavePanel::savePanel(mtm);
                configure_file_panel(&panel, &options);
                if let Some(filename) = options.default_filename.as_deref() {
                    panel.setNameFieldStringValue(&NSString::from_str(filename));
                }
                modal_panel_path(&panel)
            }
            other => {
                aluminium_core::unhandled!("appkit", "FileDialogKind", &other);
                None
            }
        }
    }

    fn start_timer(self: &Rc<Self>, id: u64, ms: u64) {
        self.stop_timer(id);
        let delegate = self.state.borrow().delegate.clone();
        let Some(delegate) = delegate else { return };
        // SAFETY: `aluTimer:` is a standard one-argument action on the
        // retained delegate. The scheduled factory installs on the current
        // (main) run loop, which is the only thread this backend uses.
        let interval = ms as f64 / 1000.0;
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                interval,
                delegate.as_ref(),
                sel!(aluTimer:),
                None,
                true,
            )
        };
        // Let the OS coalesce wakeups (Apple recommends >= 10% of the
        // interval); ticks drive UI updates, not precise timing.
        timer.setTolerance(interval * 0.1);
        let ptr = Retained::as_ptr(&timer) as usize;
        let mut st = self.state.borrow_mut();
        st.timer_by_ptr.insert(ptr, id);
        st.timers.insert(id, timer);
    }

    fn stop_timer(&self, id: u64) {
        let timer = self.state.borrow_mut().timers.remove(&id);
        if let Some(timer) = timer {
            self.state
                .borrow_mut()
                .timer_by_ptr
                .remove(&(Retained::as_ptr(&timer) as usize));
            timer.invalidate();
        }
    }

    fn stop_all_timers(&self) {
        let timers = {
            let mut st = self.state.borrow_mut();
            st.timer_by_ptr.clear();
            st.timers
                .drain()
                .map(|(_, timer)| timer)
                .collect::<Vec<_>>()
        };
        for timer in timers {
            timer.invalidate();
        }
    }

    fn report_appearance(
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

    fn report_all_appearances(self: &Rc<Self>) {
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
    fn create_window(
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
        let (mtm, delegate) = {
            let st = self.state.borrow();
            (st.mtm, st.delegate.clone())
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
                let color = resolve_color(color);
                window.setOpaque(color.a == 255);
                window.setBackgroundColor(Some(&ns_color(color)));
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
                button.setAlignment(NSTextAlignment::Center);
                NativeWidget::Button(button)
            }
            WidgetKind::TextInput => {
                let field = NSTextField::textFieldWithString(ns_string!(""), mtm);
                install_centered_text_cell(&field, mtm);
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
            WidgetKind::SecureInput => {
                let field =
                    NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), NSRect::ZERO);
                install_centered_secure_text_cell(&field, mtm);
                unsafe {
                    field.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                    field.setTarget(Some(target));
                    field.setAction(action);
                }
                if let Some(cell) = field.cell() {
                    cell.setSendsActionOnEndEditing(false);
                }
                NativeWidget::SecureInput(field)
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
            WidgetKind::TextArea => {
                let scroll = NSScrollView::new(mtm);
                // Bezel to match `NSTextField`, so both text widgets read as
                // editable fields.
                scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
                scroll.setHasVerticalScroller(true);
                scroll.setHasHorizontalScroller(false);
                scroll.setAutohidesScrollers(true);
                let text = NSTextView::initWithFrame(
                    NSTextView::alloc(mtm),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
                );
                // The standard document-view recipe: the text view tracks
                // the scroll view's width and grows vertically with its
                // content, which the scroll view then scrolls.
                text.setVerticallyResizable(true);
                text.setHorizontallyResizable(false);
                text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
                text.setMinSize(NSSize::new(0.0, 0.0));
                text.setMaxSize(NSSize::new(UNBOUNDED, UNBOUNDED));
                // SAFETY: the container is owned by the text view's text
                // system, which the view keeps alive; it is used only within
                // this scope.
                if let Some(container) = unsafe { text.textContainer() } {
                    container.setWidthTracksTextView(true);
                    container.setContainerSize(NSSize::new(0.0, UNBOUNDED));
                }
                // Plain text only; `Prop::Text` round-trips verbatim.
                text.setRichText(false);
                text.setAllowsUndo(true);
                // `Enabled(false)` clears editability but the text must stay
                // selectable/copyable, so selectability is fixed here.
                text.setSelectable(true);
                text.setEditable(true);
                // The delegate's `textDidChange:` maps to `TextChanged`.
                text.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                scroll.setDocumentView(Some(&text));
                NativeWidget::TextArea { scroll, text }
            }
            WidgetKind::Image => {
                // A plain layer-backed view: `contentsGravity` covers all
                // three fit modes, whereas `NSImageView` has no aspect-fill
                // scaling.
                let view = NSView::new(mtm);
                view.setWantsLayer(true);
                if let Some(layer) = backing_layer(&view) {
                    // Cover must crop to the frame; Contain and Stretch
                    // never overflow, so clipping unconditionally is safe.
                    // SAFETY: `masksToBounds` is a BOOL property.
                    let _: () = unsafe { msg_send![&*layer, setMasksToBounds: true] };
                    // The layer default is `resize` (stretch); the contract
                    // default is Contain, applied here in case no `Fit`
                    // prop ever arrives.
                    if let Some(gravity) = gravity_for(ImageFit::Contain) {
                        // SAFETY: `contentsGravity` is a copied NSString property.
                        let _: () = unsafe { msg_send![&*layer, setContentsGravity: gravity] };
                    }
                }
                NativeWidget::Image {
                    view,
                    symbol: None,
                    tint: None,
                }
            }
            WidgetKind::ProgressBar => {
                let bar = NSProgressIndicator::new(mtm);
                bar.setStyle(NSProgressIndicatorStyle::Bar);
                bar.setIndeterminate(false);
                // A determinate bar (and an indeterminate one that is not
                // yet animating) must still be drawn.
                bar.setDisplayedWhenStopped(true);
                NativeWidget::ProgressBar(bar)
            }
            WidgetKind::Select => {
                let popup = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
                    false,
                );
                // SAFETY: same selector contract as for buttons.
                unsafe {
                    popup.setTarget(Some(target));
                    popup.setAction(action);
                }
                NativeWidget::Select(popup)
            }
            WidgetKind::Switch => {
                let switch = NSSwitch::new(mtm);
                // SAFETY: same selector contract as for buttons.
                unsafe {
                    switch.setTarget(Some(target));
                    switch.setAction(action);
                }
                NativeWidget::Switch(switch)
            }
            WidgetKind::RadioGroup => {
                // A dedicated per-group container: the window's shared
                // content view hosts unrelated widgets, so AppKit's
                // same-superview + same-action auto-grouping cannot be
                // relied on there. The rows live in their own plain view
                // and selection is managed explicitly (see `aluRadio:`).
                // Rows themselves are created when `Prop::Items` lands.
                NativeWidget::RadioGroup {
                    container: FlippedView::new(mtm),
                    buttons: Vec::new(),
                    selected: 0,
                    enabled: true,
                    target: delegate.clone(),
                }
            }
            WidgetKind::NumberInput => {
                // The canonical AppKit pairing: an editable text field plus
                // an `NSStepper`, kept in sync through the committed value.
                let container = FlippedView::new(mtm);
                let field = NSTextField::textFieldWithString(ns_string!("0"), mtm);
                // Commits arrive through `controlTextDidEndEditing:` (Enter
                // and focus loss both end editing), so the field needs the
                // delegate but no target/action of its own.
                // SAFETY: `AluDelegate` conforms to `NSTextFieldDelegate`.
                unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
                // As for `TextInput`: end-of-editing must not fire an action.
                if let Some(cell) = field.cell() {
                    cell.setSendsActionOnEndEditing(false);
                }
                let stepper = NSStepper::new(mtm);
                // A spin box saturates at the range bounds; it never wraps.
                stepper.setValueWraps(false);
                stepper.setAutorepeat(true);
                stepper.setIncrement(1.0);
                // SAFETY: `aluStep:` is defined on `AluDelegate` (the
                // target), taking a single object argument.
                unsafe {
                    stepper.setTarget(Some(target));
                    stepper.setAction(Some(sel!(aluStep:)));
                }
                container.addSubview(&field);
                container.addSubview(&stepper);
                NativeWidget::NumberInput {
                    container,
                    field,
                    stepper,
                    value: 0.0,
                }
            }
            WidgetKind::Divider => {
                // A separator-type `NSBox` draws itself horizontal or
                // vertical from its own frame aspect, so `SetFrame` alone
                // handles orientation — including a later flip.
                let separator = NSBox::new(mtm);
                separator.setBoxType(NSBoxType::Separator);
                separator.setTitlePosition(NSTitlePosition::NoTitle);
                NativeWidget::Divider(separator)
            }
            WidgetKind::Surface => {
                let view = SurfaceView::new(mtm, Rc::downgrade(self), id);
                view.setWantsLayer(true);
                NativeWidget::Surface {
                    view,
                    effect: None,
                    tint: None,
                    background: None,
                    material: None,
                }
            }
            other => {
                // An empty view keeps the id valid for the frames, props and
                // destroy the core will still send for it.
                aluminium_core::unhandled!("appkit", "WidgetKind", &other);
                NativeWidget::Placeholder(NSView::new(mtm))
            }
        };

        let mut entry = WidgetEntry {
            kind,
            widget,
            font_size: DEFAULT_FONT_SIZE,
            bold: false,
            family: aluminium_core::FontFamily::System,
        };
        // Match the core's measurement font (system font at the default
        // size) even before any FontSize prop arrives.
        update_font(&entry);

        // Resolve the native parent under a short borrow; `addSubview` and
        // the prop setters below run with no borrow held (see the
        // `apply_mutation` invariant).
        enum ParentView {
            Flipped(Retained<FlippedView>),
            Surface(Retained<SurfaceView>),
            Detached,
        }
        let parent_view = {
            let st = self.state.borrow();
            match parent {
                NativeParent::Window(window) => match st.windows.get(&window) {
                    Some(win) => ParentView::Flipped(win.root.clone()),
                    None => {
                        violation(format_args!("Create {id} in unknown window {window:?}"));
                        return;
                    }
                },
                NativeParent::ScrollContent(scroll_id) => match st.widgets.get(&scroll_id) {
                    Some(WidgetEntry {
                        widget: NativeWidget::Scroll { content, .. },
                        ..
                    }) => ParentView::Flipped(content.clone()),
                    Some(_) => {
                        violation(format_args!("Create {id} parent {scroll_id} not a Scroll"));
                        return;
                    }
                    None => {
                        violation(format_args!("Create {id} in unknown scroll {scroll_id}"));
                        return;
                    }
                },
                NativeParent::SurfaceContent(surface_id) => match st.widgets.get(&surface_id) {
                    Some(WidgetEntry {
                        widget: NativeWidget::Surface { view, .. },
                        ..
                    }) => ParentView::Surface(view.clone()),
                    Some(_) => {
                        violation(format_args!(
                            "Create {id} parent {surface_id} not a Surface"
                        ));
                        return;
                    }
                    None => {
                        violation(format_args!("Create {id} in unknown surface {surface_id}"));
                        return;
                    }
                },
                other => {
                    aluminium_core::unhandled!("appkit", "NativeParent", &other);
                    ParentView::Detached
                }
            }
        };
        match parent_view {
            ParentView::Flipped(view) => view.addSubview(entry.view()),
            ParentView::Surface(view) => view.addSubview(entry.view()),
            ParentView::Detached => {}
        }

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
        // Register widgets that emit events for pointer-based dispatch.
        for source in entry.event_sources() {
            st.widget_by_ptr
                .insert(source as *const NSView as *const () as usize, id);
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
            for source in entry.event_sources() {
                st.widget_by_ptr
                    .remove(&(source as *const NSView as *const () as usize));
            }
            entry
        };
        match &entry.widget {
            // Detach the delegate so no callbacks arrive for a dead id.
            // SAFETY: clearing the delegate is always valid.
            NativeWidget::TextInput(field) => unsafe { field.setDelegate(None) },
            NativeWidget::SecureInput(field) => unsafe { field.setDelegate(None) },
            NativeWidget::NumberInput { field, .. } => unsafe { field.setDelegate(None) },
            NativeWidget::TextArea { text, .. } => text.setDelegate(None),
            NativeWidget::Surface { view, .. } => view.clear_tracking_area(),
            _ => {}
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
        if self.state.borrow().windows.is_empty() {
            self.stop_all_timers();
        }
    }

    /// Re-place the internal children of a composite widget after its frame
    /// changes. Placement is mechanical per the contract, not layout: a
    /// radio group stacks natural-height rows on the core's measured pitch;
    /// a number input puts the stepper at the trailing edge and gives the
    /// field the rest. No-op for every other widget.
    fn place_children(self: &Rc<Self>, id: WidgetId) {
        enum Composite {
            Radio(Vec<Retained<NSButton>>),
            Number(
                Retained<FlippedView>,
                Retained<NSTextField>,
                Retained<NSStepper>,
            ),
        }
        // Handles are cloned out under a short borrow; the AppKit frame
        // work happens after it is released (see `apply_mutation`).
        let composite = {
            let st = self.state.borrow();
            match st.widgets.get(&id).map(|entry| &entry.widget) {
                Some(NativeWidget::RadioGroup { buttons, .. }) => {
                    Some(Composite::Radio(buttons.clone()))
                }
                Some(NativeWidget::NumberInput {
                    container,
                    field,
                    stepper,
                    ..
                }) => Some(Composite::Number(
                    container.clone(),
                    field.clone(),
                    stepper.clone(),
                )),
                _ => None,
            }
        };
        match composite {
            Some(Composite::Radio(buttons)) => layout_radio_rows(&buttons),
            Some(Composite::Number(container, field, stepper)) => {
                layout_number_halves(&container, &field, &stepper);
            }
            None => {}
        }
    }

    /// Record a committed `NumberInput` value and reflect it natively: the
    /// stepper tracks it (so the next arrow click steps from it) and the
    /// field displays its canonical form. Emits nothing itself — callers
    /// decide whether the commit warrants a `ValueChanged`.
    fn set_committed_number(self: &Rc<Self>, id: WidgetId, value: f64) {
        let halves = {
            let mut st = self.state.borrow_mut();
            match st.widgets.get_mut(&id).map(|entry| &mut entry.widget) {
                Some(NativeWidget::NumberInput {
                    field,
                    stepper,
                    value: stored,
                    ..
                }) => {
                    *stored = value;
                    Some((field.clone(), stepper.clone()))
                }
                _ => None,
            }
        };
        if let Some((field, stepper)) = halves {
            stepper.setDoubleValue(value);
            field.setStringValue(&NSString::from_str(&number_text(value)));
        }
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

/// Stand-in for an unbounded text-area extent. Large enough for any real
/// document, small enough to stay numerically safe as a `CGFloat`.
const UNBOUNDED: f64 = 1.0e6;

/// The Core Animation layer backing an `Image` view, as an opaque object.
/// The typed `CALayer` API sits behind an `objc2-quartz-core` dependency
/// this crate doesn't take; the image widget needs only three layer
/// properties, so they go through `msg_send!` instead.
fn backing_layer(view: &NSView) -> Option<Retained<AnyObject>> {
    // SAFETY: `-[NSView layer]` takes no arguments and returns `CALayer *`
    // or nil.
    unsafe { msg_send![view, layer] }
}

fn update_symbol_image(view: &NSView, name: Option<&str>, tint: Option<Rgba>) {
    let image = name.and_then(|name| {
        let base = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(name),
            None,
        );
        let base = base?;
        let color = match tint {
            Some(Rgba { r, g, b, a }) => NSColor::colorWithSRGBRed_green_blue_alpha(
                f64::from(r) / 255.0,
                f64::from(g) / 255.0,
                f64::from(b) / 255.0,
                f64::from(a) / 255.0,
            ),
            None => NSColor::secondaryLabelColor(),
        };
        let configuration = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color);
        base.imageWithSymbolConfiguration(&configuration)
    });
    if image.is_none() && name.is_some() {
        eprintln!(
            "aluminium-macos: unknown SF Symbol {:?}",
            name.unwrap_or_default()
        );
    }
    if let Some(layer) = backing_layer(view) {
        let _: () = unsafe { msg_send![&*layer, setContents: image.as_deref()] };
    }
}

/// The `kCAGravity*` constant for a fit mode, spelled by its documented
/// string value so no QuartzCore linkage is needed. `None` for a fit this
/// backend does not know; the caller then leaves the current gravity alone.
fn gravity_for(fit: ImageFit) -> Option<&'static NSString> {
    match fit {
        ImageFit::Contain => Some(ns_string!("resizeAspect")),
        ImageFit::Cover => Some(ns_string!("resizeAspectFill")),
        ImageFit::Stretch => Some(ns_string!("resize")),
        other => {
            aluminium_core::unhandled!("appkit", "ImageFit", &other);
            None
        }
    }
}

/// Gap between a number input's field and its stepper, in points.
const NUMBER_STEPPER_GAP: f64 = 4.0;

/// A committed number as the field displays it: plain decimal without
/// trailing zeros (`5`, `2.5`), per the contract. Rust's `f64` `Display` is
/// shortest-round-trip and never uses exponent notation, which is exactly
/// that format.
fn number_text(value: f64) -> String {
    format!("{value}")
}

/// Place a radio group's rows on the core's measure model: row `i` starts at
/// `i × (row_h + RADIO_ROW_GAP)`, where `row_h` is the tallest button's
/// natural height — exactly the core's per-row height (one text line; the
/// group's vertical chrome inset is zero). Each button is centered in its
/// row on an integer offset. Rows are top-aligned: a frame taller than
/// measured leaves the slack at the bottom rather than drifting rows onto
/// fractional offsets.
fn layout_radio_rows(buttons: &[Retained<NSButton>]) {
    let mut row_h = 0.0f64;
    for button in buttons {
        button.sizeToFit();
        row_h = row_h.max(button.frame().size.height);
    }
    let pitch = row_h + f64::from(aluminium_core::layout::RADIO_ROW_GAP);
    for (i, button) in buttons.iter().enumerate() {
        let height = button.frame().size.height;
        // The container is flipped, so row `i` spans y = i * pitch down.
        let top = pitch * i as f64;
        button.setFrameOrigin(NSPoint::new(0.0, (top + (row_h - height) / 2.0).round()));
    }
}

/// Place a number input's halves: the stepper at its natural size on the
/// trailing edge; the field at its natural bezel height filling the
/// remaining width. Both are vertically centered on integer offsets — the
/// field's bezel does not stretch, so giving it the full frame height would
/// top-anchor the text and draw the bezel short of the frame.
fn layout_number_halves(container: &NSView, field: &NSTextField, stepper: &NSStepper) {
    let bounds = container.bounds().size;
    stepper.sizeToFit();
    let stepper_size = stepper.frame().size;
    let field_width = (bounds.width - stepper_size.width - NUMBER_STEPPER_GAP).max(0.0);
    let field_height = field.fittingSize().height.min(bounds.height);
    field.setFrame(NSRect::new(
        NSPoint::new(0.0, ((bounds.height - field_height) / 2.0).round()),
        NSSize::new(field_width, field_height),
    ));
    stepper.setFrame(NSRect::new(
        NSPoint::new(
            field_width + NUMBER_STEPPER_GAP,
            ((bounds.height - stepper_size.height) / 2.0).round(),
        ),
        stepper_size,
    ));
}

/// A frame-sized control that must not stretch (NSSwitch): the control's
/// natural fitting size, centered in `frame` on integer offsets. A frame
/// smaller than the fitting size overhangs symmetrically rather than
/// squashing the control.
fn centered_natural(view: &NSView, frame: NSRect) -> NSRect {
    let fit = view.fittingSize();
    NSRect::new(
        NSPoint::new(
            frame.origin.x + ((frame.size.width - fit.width) / 2.0).round(),
            frame.origin.y + ((frame.size.height - fit.height) / 2.0).round(),
        ),
        fit,
    )
}

impl WidgetEntry {
    /// The outermost view for this widget (frame target, superview child).
    fn view(&self) -> &NSView {
        match &self.widget {
            NativeWidget::Label(field) | NativeWidget::TextInput(field) => field,
            NativeWidget::SecureInput(field) => field,
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => button,
            NativeWidget::Slider(slider) => slider,
            NativeWidget::Scroll { scroll, .. } | NativeWidget::TextArea { scroll, .. } => scroll,
            NativeWidget::Image { view, .. } => view,
            NativeWidget::ProgressBar(bar) => bar,
            NativeWidget::Select(popup) => popup,
            NativeWidget::Switch(switch) => switch,
            NativeWidget::RadioGroup { container, .. }
            | NativeWidget::NumberInput { container, .. } => container,
            NativeWidget::Divider(separator) => separator,
            NativeWidget::Surface { view, .. } => view,
            NativeWidget::Placeholder(view) => view,
        }
    }

    /// The widget as an `NSControl`, when it is one. Composites return
    /// `None` — their `Enabled` and font handling address each half
    /// explicitly.
    fn control(&self) -> Option<&NSControl> {
        match &self.widget {
            NativeWidget::Label(field) | NativeWidget::TextInput(field) => Some(field),
            NativeWidget::SecureInput(field) => Some(field),
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => Some(button),
            NativeWidget::Slider(slider) => Some(slider),
            NativeWidget::Select(popup) => Some(popup),
            NativeWidget::Switch(switch) => Some(switch),
            NativeWidget::Scroll { .. }
            | NativeWidget::TextArea { .. }
            | NativeWidget::Image { .. }
            | NativeWidget::ProgressBar(_)
            | NativeWidget::RadioGroup { .. }
            | NativeWidget::NumberInput { .. }
            | NativeWidget::Divider(_) => None,
            NativeWidget::Surface { .. } | NativeWidget::Placeholder(_) => None,
        }
    }

    /// The views whose pointers identify this widget in callbacks: the
    /// control itself for target/action senders and text-field
    /// notifications, the text area's inner text view for `textDidChange:`
    /// (the notification object is the document view, not the enclosing
    /// scroll view), the radio group's container (row buttons come and go
    /// with `Items`, so `aluRadio:` resolves the sender through its
    /// superview instead), and both halves of the number composite (the
    /// stepper sends `aluStep:`; the field posts end-editing
    /// notifications). Empty for widgets that emit no events.
    fn event_sources(&self) -> Vec<&NSView> {
        match &self.widget {
            NativeWidget::TextArea { text, .. } => vec![text.as_ref()],
            NativeWidget::RadioGroup { container, .. } => {
                let container: &NSView = container;
                vec![container]
            }
            NativeWidget::NumberInput { field, stepper, .. } => {
                vec![field.as_ref(), stepper.as_ref()]
            }
            NativeWidget::Scroll { .. }
            | NativeWidget::Image { .. }
            | NativeWidget::ProgressBar(_)
            | NativeWidget::Divider(_) => Vec::new(),
            NativeWidget::Surface { .. } => Vec::new(),
            _ => self
                .control()
                .map(|control| control.as_ref())
                .into_iter()
                .collect(),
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
            NativeWidget::SecureInput(field) if field.stringValue().to_string() != text => {
                field.setStringValue(&NSString::from_str(&text))
            }
            // Same rule for the text area.
            NativeWidget::TextArea { text: view, .. } if view.string().to_string() != text => {
                view.setString(&NSString::from_str(&text));
            }
            _ => {}
        },
        Prop::Placeholder(text) => match &entry.widget {
            NativeWidget::TextInput(field) => {
                field.setPlaceholderString(Some(&NSString::from_str(&text)))
            }
            NativeWidget::SecureInput(field) => {
                field.setPlaceholderString(Some(&NSString::from_str(&text)))
            }
            _ => {}
        },
        Prop::Checked(checked) => {
            let state = if checked {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            };
            match &entry.widget {
                // AppKit does not fire the action for programmatic setState,
                // so neither of these can echo a `Toggled` event.
                NativeWidget::Checkbox(button) => button.setState(state),
                NativeWidget::Switch(switch) => switch.setState(state),
                _ => {}
            }
        }
        Prop::Value(value) => match &mut entry.widget {
            NativeWidget::Slider(slider) => {
                // Programmatic setDoubleValue does not fire the action.
                slider.setDoubleValue(value);
            }
            NativeWidget::ProgressBar(bar) => {
                // The indicator retains `doubleValue` while indeterminate
                // and shows it again when `Indeterminate(false)` lands, so
                // no shadow copy of the latest value is needed.
                bar.setDoubleValue(value);
            }
            NativeWidget::NumberInput {
                field,
                stepper,
                value: stored,
                ..
            } => {
                // Clamped to the range on application, silently, per the
                // contract (`headless.rs` is the reference).
                let clamped = value.clamp(stepper.minValue(), stepper.maxValue());
                *stored = clamped;
                stepper.setDoubleValue(clamped);
                let text = number_text(clamped);
                // Controlled-input rule, as for `TextInput`: rewriting an
                // equal value would reset the caret mid-edit.
                if field.stringValue().to_string() != text {
                    field.setStringValue(&NSString::from_str(&text));
                }
            }
            _ => {}
        },
        Prop::Range { min, max } => match &mut entry.widget {
            NativeWidget::Slider(slider) => {
                slider.setMinValue(min);
                slider.setMaxValue(max);
            }
            NativeWidget::ProgressBar(bar) => {
                bar.setMinValue(min);
                bar.setMaxValue(max);
            }
            NativeWidget::NumberInput {
                field,
                stepper,
                value: stored,
                ..
            } => {
                stepper.setMinValue(min);
                stepper.setMaxValue(max);
                // A newly applied range re-clamps the committed value —
                // silently, per the contract.
                let clamped = stored.clamp(min, max);
                *stored = clamped;
                stepper.setDoubleValue(clamped);
                let text = number_text(clamped);
                if field.stringValue().to_string() != text {
                    field.setStringValue(&NSString::from_str(&text));
                }
            }
            _ => {}
        },
        Prop::Enabled(enabled) => match &mut entry.widget {
            // A text view is not a control: enabling maps to editability,
            // and the text stays selectable/copyable either way.
            NativeWidget::TextArea { text, .. } => text.setEditable(enabled),
            // Composites forward to every interactive half; the stored
            // flag carries the state onto rows a later `Items` creates.
            NativeWidget::RadioGroup {
                buttons,
                enabled: stored,
                ..
            } => {
                *stored = enabled;
                for button in buttons.iter() {
                    button.setEnabled(enabled);
                }
            }
            NativeWidget::NumberInput { field, stepper, .. } => {
                field.setEnabled(enabled);
                stepper.setEnabled(enabled);
            }
            _ => {
                if let Some(control) = entry.control() {
                    control.setEnabled(enabled);
                }
            }
        },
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
                match color.map(resolve_color) {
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
        Prop::Source(path) => {
            if let NativeWidget::Image { view, symbol, .. } = &mut entry.widget {
                *symbol = None;
                let image =
                    NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&path));
                if image.is_none() {
                    // Contract: a path that fails to load renders empty;
                    // log and move on, never panic.
                    eprintln!("aluminium-macos: could not load image {path:?}");
                }
                if let Some(layer) = backing_layer(view) {
                    // SAFETY: `contents` accepts an `NSImage *` (or nil) on
                    // macOS; AppKit picks the best representation for the
                    // backing store's scale.
                    let _: () = unsafe { msg_send![&*layer, setContents: image.as_deref()] };
                }
            }
        }
        Prop::Symbol(name) => {
            if let NativeWidget::Image { view, symbol, tint } = &mut entry.widget {
                *symbol = Some(name);
                update_symbol_image(view, symbol.as_deref(), *tint);
            }
        }
        Prop::ImageTint(color) => {
            if let NativeWidget::Image { view, symbol, tint } = &mut entry.widget {
                *tint = Some(resolve_color(color));
                update_symbol_image(view, symbol.as_deref(), *tint);
            }
        }
        Prop::Fit(fit) => {
            if let NativeWidget::Image { view, .. } = &entry.widget {
                // An unknown fit keeps the current gravity.
                if let (Some(layer), Some(gravity)) = (backing_layer(view), gravity_for(fit)) {
                    // SAFETY: `contentsGravity` is a copied NSString property.
                    let _: () = unsafe { msg_send![&*layer, setContentsGravity: gravity] };
                }
            }
        }
        Prop::Indeterminate(on) => {
            if let NativeWidget::ProgressBar(bar) = &entry.widget {
                bar.setIndeterminate(on);
                // The marquee animation does not run by itself; drive it in
                // lockstep with the flag. Redundant start/stop calls are
                // no-ops in AppKit.
                // SAFETY: both take a nullable sender.
                unsafe {
                    if on {
                        bar.startAnimation(None);
                    } else {
                        bar.stopAnimation(None);
                    }
                }
            }
        }
        Prop::Items(items) => {
            let (font_size, bold) = (entry.font_size, entry.bold);
            match &mut entry.widget {
                NativeWidget::Select(popup) => {
                    // Keep the selection when its index survives the new
                    // list, else clamp to the last item (none while the
                    // list is empty) — silently: neither the menu edits nor
                    // `selectItemAtIndex:` fire the popup's action.
                    let previous = popup.indexOfSelectedItem();
                    popup.removeAllItems();
                    if let Some(menu) = popup.menu() {
                        for title in &items {
                            // Appended as plain menu items rather than via
                            // `addItemWithTitle:`, which silently removes an
                            // existing item with an equal title and would
                            // corrupt the indices of duplicate entries.
                            // SAFETY: a nil action is valid; picks are
                            // reported through the control's target/action
                            // instead.
                            let item = unsafe {
                                NSMenuItem::initWithTitle_action_keyEquivalent(
                                    NSMenuItem::alloc(popup.mtm()),
                                    &NSString::from_str(title),
                                    None,
                                    ns_string!(""),
                                )
                            };
                            menu.addItem(&item);
                        }
                    }
                    let count = popup.numberOfItems();
                    // `selectItemAtIndex:` treats -1 as "no selection".
                    let index = if count == 0 {
                        -1
                    } else {
                        previous.clamp(0, count - 1)
                    };
                    popup.selectItemAtIndex(index);
                }
                NativeWidget::RadioGroup {
                    container,
                    buttons,
                    selected,
                    enabled,
                    target,
                } => {
                    // Rebuild the rows under the same keep-or-clamp rule as
                    // `Select`, applied to the owner-managed selection. The
                    // whole rebuild is silent: programmatic `setState` never
                    // fires an action.
                    for button in buttons.drain(..) {
                        button.removeFromSuperview();
                    }
                    let mtm = container.mtm();
                    let target: &AnyObject = target;
                    let font = system_font(font_size, bold, entry.family);
                    for title in &items {
                        // SAFETY: `aluRadio:` is defined on `AluDelegate`
                        // (the target), taking a single object argument.
                        let button = unsafe {
                            NSButton::radioButtonWithTitle_target_action(
                                &NSString::from_str(title),
                                Some(target),
                                Some(sel!(aluRadio:)),
                                mtm,
                            )
                        };
                        button.setFont(Some(&font));
                        button.setEnabled(*enabled);
                        container.addSubview(&button);
                        buttons.push(button);
                    }
                    *selected = (*selected).min(items.len().saturating_sub(1));
                    for (i, button) in buttons.iter().enumerate() {
                        button.setState(if i == *selected {
                            NSControlStateValueOn
                        } else {
                            NSControlStateValueOff
                        });
                    }
                    layout_radio_rows(buttons);
                }
                _ => {}
            }
        }
        Prop::Selected(index) => match &mut entry.widget {
            NativeWidget::Select(popup) => {
                let count = popup.numberOfItems();
                if count > 0 {
                    // Clamped silently, per the contract; the core orders
                    // `Items` before `Selected` within a `Create`. Clamp in
                    // usize space: an `index` above `isize::MAX` would wrap
                    // negative under a plain cast and deselect instead.
                    popup.selectItemAtIndex(index.min((count - 1) as usize) as isize);
                }
            }
            NativeWidget::RadioGroup {
                buttons, selected, ..
            } => {
                // Same silent clamp against the owner-managed selection;
                // an empty group records index 0, as the reference does.
                *selected = index.min(buttons.len().saturating_sub(1));
                for (i, button) in buttons.iter().enumerate() {
                    button.setState(if i == *selected {
                        NSControlStateValueOn
                    } else {
                        NSControlStateValueOff
                    });
                }
            }
            _ => {}
        },
        Prop::Step(step) => {
            if let NativeWidget::NumberInput { stepper, .. } = &entry.widget {
                // The stepper owns the increment; changing it never emits.
                stepper.setIncrement(step);
            }
        }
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
        Prop::FontFamily(family) => {
            // An unknown family keeps the current font rather than
            // falling back to the system font.
            use aluminium_core::FontFamily as F;
            if !matches!(family, F::System | F::Mono | F::MonoDigits) {
                aluminium_core::unhandled!("appkit", "FontFamily", &family);
                return;
            }
            entry.family = family;
            update_font(entry);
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
        other => aluminium_core::unhandled!("appkit", "Prop", &other),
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

/// Resolve a protocol colour to sRGB.
///
/// PLACEHOLDER (WS-4): `ColorValue::System` goes through the core's static
/// light-appearance table. Replace it with the dynamic `NSColor`s
/// (`labelColor`, `controlAccentColor`, ...) so system colours follow
/// appearance, accent and contrast changes.
fn resolve_color(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => system.placeholder_rgba(),
        other => {
            aluminium_core::unhandled!("appkit", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}

fn ns_color(Rgba { r, g, b, a }: Rgba) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
        f64::from(a) / 255.0,
    )
}

fn apply_window_appearance(window: &NSWindow, appearance: aluminium_core::WindowAppearance) {
    use aluminium_core::WindowAppearance;
    let name = match appearance {
        WindowAppearance::System => None,
        WindowAppearance::Light => Some(ns_string!("NSAppearanceNameAqua")),
        WindowAppearance::Dark => Some(ns_string!("NSAppearanceNameDarkAqua")),
        other => {
            // Keep whatever override the window already has.
            aluminium_core::unhandled!("appkit", "WindowAppearance", &other);
            return;
        }
    };
    let value = name.and_then(NSAppearance::appearanceNamed);
    window.setAppearance(value.as_deref());
}

fn appearance_from(appearance: &NSAppearance) -> aluminium_core::Appearance {
    if appearance.name().to_string().contains("Dark") {
        aluminium_core::Appearance::Dark
    } else {
        aluminium_core::Appearance::Light
    }
}

/// Push the entry's current font parameters to the native control. Kept in
/// lockstep with [`MacTextMeasurer`] via [`system_font`].
fn update_font(entry: &WidgetEntry) {
    if matches!(
        entry.kind,
        WidgetKind::Slider
            | WidgetKind::Scroll
            | WidgetKind::Image
            | WidgetKind::ProgressBar
            | WidgetKind::Switch
            | WidgetKind::Divider
    ) {
        return;
    }
    // The text view is not a control (and defaults to a non-system font).
    if let NativeWidget::TextArea { text, .. } = &entry.widget {
        text.setFont(Some(&system_font(
            entry.font_size,
            entry.bold,
            entry.family,
        )));
        return;
    }
    // Composites push the font to their text-bearing halves; a radio
    // group's rows change size with it, so they are re-placed too.
    match &entry.widget {
        NativeWidget::RadioGroup { buttons, .. } => {
            let font = system_font(entry.font_size, entry.bold, entry.family);
            for button in buttons {
                button.setFont(Some(&font));
            }
            layout_radio_rows(buttons);
            return;
        }
        NativeWidget::NumberInput {
            container,
            field,
            stepper,
            ..
        } => {
            field.setFont(Some(&system_font(
                entry.font_size,
                entry.bold,
                entry.family,
            )));
            // The field's natural bezel height tracks the font; re-center
            // the halves so the new height takes effect without a frame
            // change.
            layout_number_halves(container, field, stepper);
            return;
        }
        _ => {}
    }
    if let Some(control) = entry.control() {
        control.setFont(Some(&system_font(
            entry.font_size,
            entry.bold,
            entry.family,
        )));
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
#[allow(deprecated)]
fn configure_file_panel(panel: &NSSavePanel, options: &FileDialogOptions) {
    if !options.title.is_empty() {
        panel.setTitle(Some(&NSString::from_str(&options.title)));
    }
    if !options.allowed_extensions.is_empty() {
        let extensions: Vec<Retained<NSString>> = options
            .allowed_extensions
            .iter()
            .map(|extension| NSString::from_str(extension.trim_start_matches('.')))
            .collect();
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&extensions)));
    }
}

fn modal_panel_path(panel: &NSSavePanel) -> Option<PathBuf> {
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel
        .URL()
        .and_then(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
}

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
    #[unsafe(super = NSTextFieldCell)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCenteredTextFieldCell"]
    struct CenteredTextFieldCell;

    unsafe impl NSObjectProtocol for CenteredTextFieldCell {}

    impl CenteredTextFieldCell {
        #[unsafe(method(drawingRectForBounds:))]
        fn drawing_rect_for_bounds(&self, bounds: NSRect) -> NSRect {
            let mut drawing: NSRect = unsafe { msg_send![super(self), drawingRectForBounds: bounds] };
            let natural: NSSize = unsafe { msg_send![super(self), cellSizeForBounds: bounds] };
            let slack = drawing.size.height - natural.height;
            if slack > 0.0 {
                drawing.origin.y += (slack / 2.0).round();
                drawing.size.height -= slack;
            }
            drawing
        }
    }
);

impl CenteredTextFieldCell {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), initTextCell: ns_string!("")] }
    }
}

define_class!(
    #[unsafe(super = NSSecureTextFieldCell)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCenteredSecureTextFieldCell"]
    struct CenteredSecureTextFieldCell;

    unsafe impl NSObjectProtocol for CenteredSecureTextFieldCell {}

    impl CenteredSecureTextFieldCell {
        #[unsafe(method(drawingRectForBounds:))]
        fn drawing_rect_for_bounds(&self, bounds: NSRect) -> NSRect {
            let mut drawing: NSRect = unsafe { msg_send![super(self), drawingRectForBounds: bounds] };
            let natural: NSSize = unsafe { msg_send![super(self), cellSizeForBounds: bounds] };
            let slack = drawing.size.height - natural.height;
            if slack > 0.0 {
                drawing.origin.y += (slack / 2.0).round();
                drawing.size.height -= slack;
            }
            drawing
        }
    }
);

impl CenteredSecureTextFieldCell {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), initTextCell: ns_string!("")] }
    }
}

fn configure_single_line_field(field: &NSTextField) {
    field.setBezeled(true);
    field.setDrawsBackground(true);
    field.setEditable(true);
    field.setSelectable(true);
    field.setUsesSingleLineMode(true);
    field.setLineBreakMode(NSLineBreakMode::ByClipping);
}

fn install_centered_text_cell(field: &NSTextField, mtm: MainThreadMarker) {
    let cell = CenteredTextFieldCell::new(mtm);
    field.setCell(Some(&cell));
    configure_single_line_field(field);
}

fn install_centered_secure_text_cell(field: &NSSecureTextField, mtm: MainThreadMarker) {
    let cell = CenteredSecureTextFieldCell::new(mtm);
    field.setCell(Some(&cell));
    configure_single_line_field(field);
}

struct FlippedViewIvars {
    root: RefCell<Option<(Weak<Shared>, WindowId)>>,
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
    struct FlippedView;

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
    }
);

impl FlippedView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FlippedViewIvars {
            root: RefCell::new(None),
        });
        // SAFETY: `NSView`'s designated initializer, called on an allocated
        // instance with initialized ivars.
        unsafe {
            msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))]
        }
    }

    fn new_root(mtm: MainThreadMarker, shared: Weak<Shared>, window: WindowId) -> Retained<Self> {
        let view = Self::new(mtm);
        *view.ivars().root.borrow_mut() = Some((shared, window));
        view
    }
}

struct SurfaceViewIvars {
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
    struct SurfaceView;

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

    fn clear_tracking_area(&self) {
        self.ivars().hoverable.set(false);
        if let Some(area) = self.ivars().tracking.borrow_mut().take() {
            self.removeTrackingArea(&area);
        }
    }

    fn dispatch_hover(&self, hovered: bool) {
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
                    NativeWidget::Switch(switch) => Event::Toggled {
                        id,
                        value: switch.state() == NSControlStateValueOn,
                    },
                    NativeWidget::Slider(slider) => Event::ValueChanged {
                        id,
                        value: slider.doubleValue(),
                    },
                    // A text field's action fires on Enter.
                    NativeWidget::TextInput(_) | NativeWidget::SecureInput(_) => Event::Submitted { id },
                    NativeWidget::Select(popup) => {
                        let index = popup.indexOfSelectedItem();
                        if index < 0 {
                            return; // empty popup; nothing was picked
                        }
                        Event::SelectionChanged {
                            id,
                            index: index as usize,
                        }
                    }
                    _ => return,
                }
            };
            shared.dispatch(event);
        }

        // A row click in a radio group. Row buttons come and go with
        // `Items`, so they are never in `widget_by_ptr`; the sender is
        // resolved through its superview — the group's dedicated
        // container, which is registered.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluRadio:))]
        fn alu_radio(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            // SAFETY: every `aluRadio:` sender is a radio `NSButton`, hence
            // an `NSView`; `superview` returns `NSView *` or nil.
            let superview: Option<Retained<NSView>> = unsafe { msg_send![sender, superview] };
            let Some(superview) = superview else {
                return;
            };
            let picked = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&superview) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(WidgetEntry {
                    widget: NativeWidget::RadioGroup { buttons, .. },
                    ..
                }) = st.widgets.get(&id)
                else {
                    return;
                };
                let sender_ptr = sender as *const AnyObject as usize;
                let Some(index) = buttons
                    .iter()
                    .position(|button| Retained::as_ptr(button) as usize == sender_ptr)
                else {
                    return;
                };
                (id, index, buttons.clone())
            };
            let (id, index, buttons) = picked;
            // Owner-managed selection: record and reflect the pick
            // explicitly rather than relying on AppKit's same-superview
            // auto-grouping. Programmatic `setState` fires no actions.
            {
                let mut st = shared.state.borrow_mut();
                if let Some(WidgetEntry {
                    widget: NativeWidget::RadioGroup { selected, .. },
                    ..
                }) = st.widgets.get_mut(&id)
                {
                    *selected = index;
                }
            }
            for (i, button) in buttons.iter().enumerate() {
                button.setState(if i == index {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
            shared.dispatch(Event::SelectionChanged { id, index });
        }

        // An arrow click on a number input's stepper. AppKit has already
        // stepped `doubleValue` by the increment and clamped it to the
        // range; commit and emit it — unless the value was already at the
        // bound, in which case nothing changed and nothing is emitted.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluStep:))]
        fn alu_step(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let stepped = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = sender as *const AnyObject as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(WidgetEntry {
                    widget: NativeWidget::NumberInput { stepper, value, .. },
                    ..
                }) = st.widgets.get(&id)
                else {
                    return;
                };
                let new = stepper.doubleValue();
                if new == *value {
                    return;
                }
                (id, new)
            };
            let (id, value) = stepped;
            shared.set_committed_number(id, value);
            shared.dispatch(Event::ValueChanged { id, value });
        }

        #[unsafe(method(aluTimer:))]
        fn alu_timer(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else { return };
            let id = {
                let st = shared.state.borrow();
                if st.applying { return; }
                st.timer_by_ptr
                    .get(&(sender as *const AnyObject as usize))
                    .copied()
            };
            if let Some(id) = id {
                shared.dispatch(Event::Tick { id });
            }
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
                let text = match st.widgets.get(&id).map(|entry| &entry.widget) {
                    Some(NativeWidget::TextInput(field)) => field.stringValue().to_string(),
                    Some(NativeWidget::SecureInput(field)) => field.stringValue().to_string(),
                    _ => return,
                };
                Event::TextChanged {
                    id,
                    text,
                }
            };
            shared.dispatch(event);
        }

        // A number input's typed-edit commit: Enter and focus loss both
        // end the field's editing session and land here. Parseable text is
        // clamped to the range and emitted; unparsable text reverts the
        // display to the last committed value and emits nothing. A commit
        // that lands on the current value (out-of-range typing clamping
        // back to it, or a blur with no real edit) only normalizes the
        // display — an unchanged value is not a change. `TextInput` fields
        // also end editing through here; they fall through the widget
        // match, keeping `Submitted` (their action) the only Enter signal.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(controlTextDidEndEditing:))]
        fn control_text_did_end_editing(&self, notification: &NSNotification) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let Some(object) = notification.object() else {
                return;
            };
            let committed = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&object) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(WidgetEntry {
                    widget:
                        NativeWidget::NumberInput {
                            field,
                            stepper,
                            value,
                            ..
                        },
                    ..
                }) = st.widgets.get(&id)
                else {
                    return;
                };
                match field.stringValue().to_string().trim().parse::<f64>() {
                    // Finite only: "inf" and "NaN" parse as `f64` but are
                    // not numbers a spin box can hold.
                    Ok(typed) if typed.is_finite() => {
                        let new = typed.clamp(stepper.minValue(), stepper.maxValue());
                        (id, new, new != *value)
                    }
                    _ => (id, *value, false), // revert, silently
                }
            };
            let (id, value, emit) = committed;
            shared.set_committed_number(id, value);
            if emit {
                shared.dispatch(Event::ValueChanged { id, value });
            }
        }
    }

    // SAFETY: `NSTextFieldDelegate` has no safety requirements.
    unsafe impl NSTextFieldDelegate for AluDelegate {}

    // SAFETY: `NSTextDelegate` has no safety requirements.
    unsafe impl NSTextDelegate for AluDelegate {
        // The text-area counterpart of `controlTextDidChange:` — a text
        // view is not a control, so edits arrive through the plain text
        // delegate instead. The notification object is the inner
        // `NSTextView`, which is what `widget_by_ptr` registers.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, notification: &NSNotification) {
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
                    widget: NativeWidget::TextArea { text, .. },
                    ..
                }) = st.widgets.get(&id)
                else {
                    return;
                };
                Event::TextChanged {
                    id,
                    text: text.string().to_string(),
                }
            };
            shared.dispatch(event);
        }
    }

    // SAFETY: `NSTextViewDelegate` has no safety requirements.
    unsafe impl NSTextViewDelegate for AluDelegate {}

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

//! The real GTK 4 implementation. Linux-only: the `gtk4` dependency is
//! target-gated, so this module is compiled out everywhere else.
//!
//! Design notes (see `docs/BACKEND_CONTRACT.md` for the normative contract):
//!
//! * **Exact allocation** ([`canvas`]). Every native parent (the window
//!   root, scroll content, surfaces, radio groups) is an `AluminiumCanvas`
//!   that allocates each child exactly its frame and clips what it draws
//!   outside it. The window root's own allocation is the content size, so
//!   it doubles as the `WindowResized` probe, and its size request is the
//!   window's minimum content size.
//!
//! * **Fonts** ([`font`], [`measure`]). Absolute Pango sizes in logical
//!   pixels, the core's geometry unit, applied to every text-bearing widget
//!   even at the default size; the measurer lays text out with the same
//!   attributes.
//!
//! * **Event echo suppression.** GTK emits `changed`/`toggled`/
//!   `value-changed`/`notify::selected` for programmatic changes too, which
//!   the contract forbids forwarding. A `suppress` flag is set for the
//!   whole of batch application and [`dispatch`] drops everything while it
//!   is set. This also guarantees `UiCore::handle_event` is never
//!   re-entered from inside batch application.
//!
//! * **One CSS provider** ([`css`]) for the whole application, reloaded at
//!   most once per batch.
//!
//! * **Order, focus and keys** ([`canvas`], [`focus`], [`keys`]). Native
//!   sibling order is document order; Tab follows it; `Focus` requests run
//!   after the batch and every focus change is reported; a capture-phase key
//!   controller on each window implements the contract's keyboard dispatch
//!   (key equivalents, default and cancel buttons, focusable surfaces).
//!
//! * **Metrics** ([`metrics`]). Control sizes come from prototype GTK
//!   widgets measured at startup, so the core never sizes a control below
//!   the theme's minimum.

mod a11y;
mod appearance;
mod canvas;
mod check;
mod css;
mod dialogs;
mod driver;
mod focus;
mod font;
mod ime;
mod keys;
mod measure;
mod metrics;
mod native;
mod number;
mod props;
mod test_im;
mod xtest;

pub use check::{AllocationMismatch, CHECK_FRAMES_ENV};
pub use driver::GtkTestDriver;

use aluminium_core::protocol::{
    AccessibilityRole, Appearance, ButtonRole, ButtonStyle, Capabilities, ControlSize, Event,
    FontFamily, Mutation, Rect, Shortcut, Size, TextMeasurer, TextStyle, Truncation, WidgetId,
    WidgetKind, WindowAppearance, WindowId,
};
use aluminium_core::{AluError, UiCore};
use canvas::Canvas;
use font::FontState;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use native::Native;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// Everything the signal handlers need, shared behind one `Rc`. Handlers
/// hold `Weak` references so widgets never keep the state alive on their own.
pub(crate) struct Shared {
    core: UiCore,
    /// `None` under the test driver, which runs the main context itself.
    app: Option<gtk4::Application>,
    /// Keeps the GLib main loop alive independent of the window count.
    /// `GtkApplication` exits on its own when the last window is destroyed,
    /// but the contract reserves loop exit for `Mutation::Quit`.
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    /// True while a mutation batch is being applied: signal handlers must
    /// ignore everything (programmatic-set echoes, close requests).
    suppress: Cell<bool>,
    state: RefCell<State>,
    css: css::AppCss,
    /// The Pango measurer, refreshed when the font settings change.
    measurer: measure::GtkMeasurer,
    /// What the core measures with: normally `measurer`; the test driver
    /// may substitute the headless heuristic.
    layout_measurer: Rc<dyn TextMeasurer>,
    system_appearance: appearance::SystemAppearance,
    /// Orders appearance overrides: the most recent one wins.
    override_seq: Cell<u64>,
    /// True while [`sync_appearance`] is delivering reports; a nested call
    /// (from a report's own batch) leaves the work to the running loop.
    syncing_appearance: Cell<bool>,
    quit: Cell<bool>,
    /// Every event delivered to the core, when the test driver asks.
    event_log: RefCell<Option<Vec<Event>>>,
    frame_check: Rc<check::FrameCheck>,
    /// Handlers on the process-wide `GtkSettings`, disconnected on drop so
    /// a finished backend instance leaves nothing behind.
    settings_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    /// The widget last reported focused (`FocusChanged { focused: true }`
    /// without a matching `false` yet).
    focus_reported: Cell<Option<WidgetId>>,
    /// True while [`focus::sync`] is delivering reports.
    syncing_focus: Cell<bool>,
    /// A button's role, visibility or enablement changed: GTK's default
    /// widget is recomputed at the end of the batch.
    defaults_dirty: Cell<bool>,
    /// What the core sizes controls with: measured from GTK, or the core's
    /// defaults when the test driver substitutes a measurer.
    metrics: metrics::Metrics,
    /// Scripted file-panel responses from the test driver, used in order;
    /// `None` until it scripts one (panels are then real GTK panels).
    dialog_script: RefCell<Option<std::collections::VecDeque<Option<Vec<std::path::PathBuf>>>>>,
    /// Open input-method compositions, by input.
    compositions: RefCell<HashMap<WidgetId, ime::Composition>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let handlers = self.settings_handlers.take();
        if let Some(settings) = gtk4::Settings::default() {
            for handler in handlers {
                settings.disconnect(handler);
            }
        }
    }
}

/// The flat native-handle maps. No hierarchy, no layout: the core owns both.
#[derive(Default)]
pub(crate) struct State {
    windows: HashMap<WindowId, WindowEntry>,
    widgets: HashMap<WidgetId, WidgetEntry>,
    timers: HashMap<u64, glib::SourceId>,
    /// File panels on screen, by request id.
    dialogs: HashMap<u64, dialogs::PendingDialog>,
    /// Each widget's native root, back to its id: how a GTK widget (the
    /// focus widget, a canvas child) is mapped to the core's widget.
    roots: HashMap<gtk4::Widget, WidgetId>,
}

pub(crate) struct WindowEntry {
    window: gtk4::ApplicationWindow,
    /// The canvas widgets with a `Window` parent are placed in.
    root: Canvas,
    /// The window's requested appearance.
    appearance: WindowAppearance,
    /// When `appearance` was last set to an override.
    override_seq: u64,
    /// The effective appearance last reported to the core.
    reported: Option<Appearance>,
    /// The backing scale last reported to the core (1 until reported).
    scale: f32,
    /// A scale the test driver simulates in place of the surface's (X11
    /// cannot change a surface's scale while it runs).
    simulated_scale: Option<f32>,
}

pub(crate) struct WidgetEntry {
    kind: WidgetKind,
    native: Native,
    /// The canvas the root is placed in.
    container: Canvas,
    font: FontState,
    /// The font last applied to the native widget.
    font_applied: Option<FontState>,
    /// The last `SetFrame`.
    frame: Option<Rect>,
    /// Interaction state the backend needs beyond the native widget.
    state: WidgetState,
}

/// Props a widget's behaviour depends on after they are applied: keyboard
/// dispatch, focus validity, accessibility and label layout read them.
#[derive(Clone, Debug, Default)]
pub(crate) struct WidgetState {
    hidden: bool,
    a11y_hidden: bool,
    /// Whether the root re-applies `a11y_hidden` when it is mapped.
    pub(crate) a11y_hidden_watched: bool,
    a11y_label: Option<String>,
    a11y_help: Option<String>,
    a11y_role: Option<AccessibilityRole>,
    a11y_identifier: Option<String>,
    /// Surfaces: takes keyboard focus and reports keys.
    focusable: bool,
    /// Surfaces: has a click handler.
    clickable: bool,
    key_equivalent: Option<Shortcut>,
    button_role: ButtonRole,
    button_style: ButtonStyle,
    control_size: ControlSize,
    /// Labels.
    wrap: bool,
    line_limit: u32,
    truncation: Option<Truncation>,
}

/// What this backend supports beyond the base protocol.
fn capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.window_appearance_reports = true;
    // GTK has one appearance per process; see `appearance`.
    caps.window_appearance_override = false;
    caps.surface_corner_radius = true;
    caps.surface_alpha = true;
    caps.surface_pointer = true;
    caps.file_dialogs = true;
    caps.timers = true;
    caps.sibling_order = true;
    caps.hidden = true;
    caps.accessibility = true;
    caps.focus = true;
    caps.key_events = true;
    caps.key_equivalents = true;
    caps.button_roles = true;
    caps.button_styles = true;
    caps.control_sizes = true;
    caps.tooltips = true;
    caps.text_truncation = true;
    caps.selectable_text = true;
    caps.window_scale = true;
    // Preedit is followed through `preedit-changed`; see `ime`.
    caps.ime_composition = true;
    caps
}

/// Lets the core own a handle to a shared measurer.
struct MeasurerHandle(Rc<dyn TextMeasurer>);

impl TextMeasurer for MeasurerHandle {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.0.measure(text, style, max_width)
    }
    fn scrollbar_inset(&self) -> f32 {
        self.0.scrollbar_inset()
    }
    fn supports_family(&self, family: FontFamily) -> bool {
        self.0.supports_family(family)
    }
}

impl Shared {
    /// GTK must be initialized.
    fn new(
        core: UiCore,
        app: Option<gtk4::Application>,
        layout_measurer: Option<Rc<dyn TextMeasurer>>,
        frame_check: Rc<check::FrameCheck>,
    ) -> Rc<Self> {
        let measurer = measure::GtkMeasurer::new();
        // A substituted measurer (the test driver's heuristic) comes with
        // the core's default metrics, so frames equal the headless
        // backend's.
        let css = css::AppCss::new();
        let metrics = if layout_measurer.is_some() {
            metrics::Metrics::core_default()
        } else {
            metrics::Metrics::measured(&measurer, &css)
        };
        let layout_measurer = layout_measurer.unwrap_or_else(|| Rc::new(measurer.clone()));
        let hold = app.as_ref().map(|app| app.hold());
        Rc::new(Shared {
            core,
            app,
            hold: RefCell::new(hold),
            suppress: Cell::new(false),
            state: RefCell::new(State::default()),
            css,
            measurer,
            layout_measurer,
            system_appearance: appearance::SystemAppearance::new(),
            override_seq: Cell::new(0),
            syncing_appearance: Cell::new(false),
            quit: Cell::new(false),
            event_log: RefCell::new(None),
            dialog_script: RefCell::new(None),
            compositions: RefCell::new(HashMap::new()),
            frame_check,
            settings_handlers: RefCell::new(Vec::new()),
            focus_reported: Cell::new(None),
            syncing_focus: Cell::new(false),
            defaults_dirty: Cell::new(false),
            metrics,
        })
    }

    /// Contract order: capabilities and measurer, then `init`, then apply
    /// (which presents the windows only after the whole batch is in place).
    fn boot(self: &Rc<Self>) {
        self.core.set_capabilities(capabilities());
        self.core
            .set_measurer(MeasurerHandle(self.layout_measurer.clone()));
        self.core.set_metrics(self.metrics.clone());
        let mut handlers = Vec::new();
        if let Some(settings) = gtk4::Settings::default() {
            // The measurer's base font comes from these settings.
            let measurer = self.measurer.clone();
            let refresh = move |_: &gtk4::Settings| measurer.refresh();
            handlers.extend([
                settings.connect_gtk_font_name_notify(refresh.clone()),
                settings.connect_gtk_xft_antialias_notify(refresh.clone()),
                settings.connect_gtk_xft_hinting_notify(refresh.clone()),
                settings.connect_gtk_xft_hintstyle_notify(refresh.clone()),
                settings.connect_gtk_xft_rgba_notify(refresh),
            ]);
            // Button padding is fitted to the theme's borders.
            let weak = Rc::downgrade(self);
            handlers.push(settings.connect_gtk_theme_name_notify(move |_| {
                if let Some(shared) = weak.upgrade() {
                    shared.css.refresh_theme_rules();
                    shared.css.flush();
                }
            }));
        }
        let weak = Rc::downgrade(self);
        handlers.extend(self.system_appearance.connect_changed(move || {
            if let Some(shared) = weak.upgrade() {
                sync_appearance(&shared);
            }
        }));
        self.settings_handlers.replace(handlers);
        let batch = self.core.init();
        apply(self, batch);
    }
}

/// Entry point called by `GtkBackend::run`.
pub(crate) fn run(core: UiCore, application_id: Option<&str>) -> Result<(), AluError> {
    if let Some(id) = application_id {
        if !gio::Application::id_is_valid(id) {
            return Err(AluError::Setup(format!(
                "{id:?} is not a valid GApplication id (reverse-DNS, such as \"org.example.App\")"
            )));
        }
    }
    // Fail with an error, not a GTK abort, when there is no display.
    gtk4::init().map_err(|e| AluError::Backend(format!("GTK could not start: {e}")))?;

    // Explicitly non-unique, even with an id: a unique GApplication
    // forwards a second launch to the first process and exits without a
    // window, and the core has no way to handle a remote activation. The id
    // still gives the desktop file match, the window icon and grouping, and
    // the portal app identity.
    let mut builder = gtk4::Application::builder().flags(gio::ApplicationFlags::NON_UNIQUE);
    if let Some(id) = application_id {
        builder = builder.application_id(id);
    }
    let app = builder.build();

    // `activate` is a `Fn` closure and GLib may emit it more than once; the
    // core is consumed on the first shot.
    let boot: Rc<RefCell<Option<UiCore>>> = Rc::new(RefCell::new(Some(core)));
    // Keeps `Shared` alive while the application runs (handlers only hold
    // weak references).
    let holder: Rc<RefCell<Option<Rc<Shared>>>> = Rc::new(RefCell::new(None));
    let frame_check = Rc::new(check::FrameCheck::from_env());
    let booted = Rc::new(Cell::new(false));

    // `Shared` holds the `Application` while the Application's signal
    // closures hold `holder`: that loop must be broken explicitly on
    // shutdown or `Shared` and the whole `UiCore` would outlive `run`.
    // The message of a panic the core contained (it then sent `Quit`),
    // taken before `Shared` and its core are dropped.
    let panic: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let holder_shutdown = holder.clone();
    let panic_shutdown = panic.clone();
    app.connect_shutdown(move |_| {
        if let Some(shared) = holder_shutdown.borrow_mut().take() {
            panic_shutdown.replace(shared.core.take_panic());
        }
    });

    let check = frame_check.clone();
    let booted_flag = booted.clone();
    app.connect_activate(move |app| {
        let Some(core) = boot.borrow_mut().take() else {
            return;
        };
        let shared = Shared::new(core, Some(app.clone()), None, check.clone());
        shared.boot();
        booted_flag.set(true);
        holder.borrow_mut().replace(shared);
    });

    // Empty argv: GTK must not interpret the host process's CLI arguments.
    let status = app.run_with_args::<&str>(&[]);
    if !booted.get() {
        return Err(AluError::Backend(format!(
            "the GTK application exited ({status:?}) before activating"
        )));
    }
    if let Some(message) = panic.take() {
        return Err(AluError::Backend(format!("panic in app code: {message}")));
    }
    frame_check.finish()
}

/// Translate one backend event into a core round-trip. Every GTK signal
/// handler funnels through here; the `suppress` check drops programmatic
/// echoes emitted while a batch is being applied.
pub(crate) fn dispatch(shared: &Rc<Shared>, event: Event) {
    if shared.suppress.get() {
        return;
    }
    if let Some(log) = shared.event_log.borrow_mut().as_mut() {
        log.push(event.clone());
    }
    let batch = shared.core.handle_event(event);
    if !batch.is_empty() {
        apply(shared, batch);
    }
}

/// Work that waits for the end of a batch.
#[derive(Default)]
struct AfterBatch {
    to_show: Vec<gtk4::ApplicationWindow>,
    /// `Focus` requests, applied in order once everything else is.
    focus: Vec<WidgetId>,
    dialogs: Vec<dialogs::DialogRequest>,
    /// Panels taken down with their window, still owed a completion.
    cancelled_dialogs: Vec<u64>,
    quit: bool,
}

/// Apply one mutation batch, in order; then present the windows it created,
/// report appearances, present file panels, and honour `Quit`.
pub(crate) fn apply(shared: &Rc<Shared>, batch: Vec<Mutation>) {
    let mut after = AfterBatch::default();
    shared.suppress.set(true);
    for mutation in batch {
        apply_mutation(shared, mutation, &mut after);
    }
    // Font classes added by this batch, in one stylesheet reload.
    shared.css.flush();
    keys::refresh_defaults(shared);
    shared.suppress.set(false);

    // Exactly one completion per request, even when its window closed.
    for id in after.cancelled_dialogs {
        dispatch(shared, Event::FileDialogCompleted { id, path: None });
    }
    if after.quit {
        quit(shared);
        return;
    }
    // Show windows only after the whole batch, so the first paint is laid
    // out.
    // GTK's initial focus, given and taken back here, is never reported.
    let quiet = shared.syncing_focus.replace(true);
    let presented = !after.to_show.is_empty();
    for window in after.to_show {
        window.present();
        // GTK focuses the first focusable widget of a window it shows.
        // The contract has no such initial focus (the core asks for one
        // with `Focus`, for `.autofocus()`), so take it back before
        // anything is reported.
        gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
    }
    shared.syncing_focus.set(quiet);
    if presented {
        // Showing a window and moving its focus can reset its default
        // widget.
        shared.defaults_dirty.set(true);
        keys::refresh_defaults(shared);
    }
    for id in after.focus {
        focus::request(shared, id);
    }
    focus::sync(shared);
    sync_appearance(shared);
    sync_scales(shared);
    for request in after.dialogs {
        dialogs::present(shared, request);
    }
}

fn apply_mutation(shared: &Rc<Shared>, mutation: Mutation, after: &mut AfterBatch) {
    match mutation {
        Mutation::CreateWindow {
            window,
            title,
            width,
            height,
            min_width,
            min_height,
            appearance,
            ..
        } => {
            let gtk_window = create_window(
                shared,
                window,
                &title,
                (width, height),
                (min_width, min_height),
                appearance,
            );
            after.to_show.push(gtk_window);
        }
        Mutation::SetWindowTitle { window, title } => {
            match shared.state.borrow().windows.get(&window) {
                Some(entry) => entry.window.set_title(Some(&title)),
                None => debug_assert!(false, "SetWindowTitle for unknown {window:?}"),
            }
        }
        Mutation::Create {
            id,
            kind,
            parent,
            props,
            before,
            ..
        } => native::create(shared, id, kind, parent, props, before),
        Mutation::Reorder { id, before } => native::reorder(shared, id, before),
        Mutation::Focus { id } => after.focus.push(id),
        Mutation::SetProp { id, prop } => {
            // Taken out of the map while it is changed: a prop may need
            // `shared.state` (a radio rebuild wires fresh rows).
            let taken = shared.state.borrow_mut().widgets.remove(&id);
            match taken {
                Some(mut entry) => {
                    props::apply(shared, id, &mut entry, prop);
                    shared.state.borrow_mut().widgets.insert(id, entry);
                }
                None => debug_assert!(false, "SetProp for unknown widget {id}"),
            }
        }
        Mutation::SetFrame { id, frame } => {
            let mut state = shared.state.borrow_mut();
            match state.widgets.get_mut(&id) {
                Some(entry) => {
                    entry.frame = Some(frame);
                    entry.container.set_frame(&entry.native.root(), frame);
                    native::frame_changed(shared, entry, frame);
                }
                None => debug_assert!(false, "SetFrame for unknown widget {id}"),
            }
        }
        Mutation::SetScrollContentSize { id, width, height } => {
            match shared.state.borrow().widgets.get(&id).map(|e| &e.native) {
                Some(Native::Scroll { content, .. }) => content.set_content_size(width, height),
                _ => debug_assert!(false, "SetScrollContentSize for unknown scroll {id}"),
            }
        }
        Mutation::Destroy { id } => {
            // A destroyed widget's focus loss is not reported, nor the
            // end of a composition in it.
            focus::forget(shared, id);
            ime::forget(shared, id);
            let removed = {
                let mut state = shared.state.borrow_mut();
                let removed = state.widgets.remove(&id);
                if let Some(entry) = &removed {
                    state.roots.remove(&entry.native.root());
                }
                removed
            };
            match removed {
                Some(mut entry) => {
                    if entry.kind == WidgetKind::Button {
                        shared.defaults_dirty.set(true);
                        // GTK keeps no reference to its default widget: let
                        // the window drop it before the button goes.
                        let root = entry.native.root();
                        if let Some(window) =
                            root.root().and_then(|r| r.downcast::<gtk4::Window>().ok())
                        {
                            if window.default_widget().as_ref() == Some(&root) {
                                window.set_default_widget(None::<&gtk4::Widget>);
                            }
                        }
                    }
                    native::destroy(&mut entry)
                }
                None => debug_assert!(false, "Destroy for unknown widget {id}"),
            }
        }
        Mutation::CloseWindow { window } => {
            let removed = shared.state.borrow_mut().windows.remove(&window);
            match removed {
                // `destroy()` (not `close()`): `close()` would re-emit
                // `close-request`, which the contract reserves for the
                // user. Child widgets were already destroyed by the
                // preceding leaf-first `Destroy` mutations.
                Some(entry) => entry.window.destroy(),
                None => debug_assert!(false, "CloseWindow for unknown {window:?}"),
            }
            // Its modal panels go with it (GTK would leave them on screen).
            after
                .cancelled_dialogs
                .extend(dialogs::cancel_for_window(shared, window));
            if shared.state.borrow().windows.is_empty() {
                stop_timers(shared);
            }
        }
        Mutation::Quit => after.quit = true,
        Mutation::SetWindowAppearance { window, appearance } => {
            let seq = next_override_seq(shared);
            match shared.state.borrow_mut().windows.get_mut(&window) {
                Some(entry) => {
                    entry.appearance = appearance;
                    entry.override_seq = seq;
                }
                None => debug_assert!(false, "SetWindowAppearance for unknown {window:?}"),
            }
        }
        Mutation::StartTimer { id, ms } => {
            if let Some(old) = shared.state.borrow_mut().timers.remove(&id) {
                old.remove();
            }
            let weak = Rc::downgrade(shared);
            let source = glib::timeout_add_local(Duration::from_millis(ms), move || {
                let Some(shared) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                dispatch(&shared, Event::Tick { id });
                glib::ControlFlow::Continue
            });
            shared.state.borrow_mut().timers.insert(id, source);
        }
        Mutation::StopTimer { id } => {
            if let Some(source) = shared.state.borrow_mut().timers.remove(&id) {
                source.remove();
            }
        }
        Mutation::ShowFileDialog {
            id,
            window,
            kind,
            options,
        } => after.dialogs.push(dialogs::DialogRequest {
            id,
            window,
            kind,
            options,
        }),
        other => aluminium_core::unhandled!("gtk", "Mutation", &other),
    }
}

fn next_override_seq(shared: &Shared) -> u64 {
    let seq = shared.override_seq.get() + 1;
    shared.override_seq.set(seq);
    seq
}

fn stop_timers(shared: &Shared) {
    let timers: Vec<glib::SourceId> = shared
        .state
        .borrow_mut()
        .timers
        .drain()
        .map(|(_, source)| source)
        .collect();
    for source in timers {
        source.remove();
    }
}

/// Exit the loop: stop timers, take down file panels, release the hold.
fn quit(shared: &Rc<Shared>) {
    stop_timers(shared);
    // Normally empty: closing each window already took its panels down.
    let mut leftover: Vec<(u64, gio::Cancellable)> = shared
        .state
        .borrow_mut()
        .dialogs
        .drain()
        .map(|(id, dialog)| (id, dialog.cancellable))
        .collect();
    leftover.sort_by_key(|(id, _)| *id);
    for (id, cancellable) in leftover {
        cancellable.cancel();
        dispatch(shared, Event::FileDialogCompleted { id, path: None });
    }
    shared.quit.set(true);
    // Only `Quit` may end the loop; dropping the guard keeps the use count
    // balanced, and `quit()` is authoritative either way.
    shared.hold.borrow_mut().take();
    if let Some(app) = &shared.app {
        app.quit();
    }
}

/// Build a window: `ApplicationWindow` → root [`Canvas`].
fn create_window(
    shared: &Rc<Shared>,
    id: WindowId,
    title: &str,
    (width, height): (f32, f32),
    (min_width, min_height): (f32, f32),
    appearance: WindowAppearance,
) -> gtk4::ApplicationWindow {
    debug_assert!(
        !shared.state.borrow().windows.contains_key(&id),
        "window {id:?} created twice"
    );
    let window = match &shared.app {
        Some(app) => gtk4::ApplicationWindow::new(app),
        None => gtk4::ApplicationWindow::builder().build(),
    };
    window.set_title(Some(title));
    keys::attach(shared, id, &window);
    focus::watch(shared, &window);
    connect_scale(shared, &window);
    // GTK's default size is for the whole window (a client-side headerbar
    // included), so the content area may come out smaller than requested.
    // The root canvas's first allocation reports the actual content size
    // and the core relayouts to it, as the contract asks.
    window.set_default_size(width.round() as i32, height.round() as i32);

    let root = Canvas::new();
    root.set_size_request(min_width.round() as i32, min_height.round() as i32);
    window.set_child(Some(&root));
    let weak = Rc::downgrade(shared);
    root.connect_resized(move |w, h| {
        if let Some(shared) = weak.upgrade() {
            dispatch(
                &shared,
                Event::WindowResized {
                    window: id,
                    width: w as f32,
                    height: h as f32,
                },
            );
        }
    });

    let weak = Rc::downgrade(shared);
    window.connect_close_request(move |_| {
        let Some(shared) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if shared.suppress.get() {
            // Programmatic close during batch application: let it happen.
            return glib::Propagation::Proceed;
        }
        // The user asked to close: the core decides (it answers with
        // `CloseWindow`, and `Quit` when this was the last window).
        dispatch(&shared, Event::WindowCloseRequested { window: id });
        glib::Propagation::Stop
    });

    shared.frame_check.watch(shared, &window);
    let override_seq = if appearance == WindowAppearance::System {
        0
    } else {
        next_override_seq(shared)
    };
    shared.state.borrow_mut().windows.insert(
        id,
        WindowEntry {
            window: window.clone(),
            root,
            appearance,
            override_seq,
            reported: None,
            scale: 1.0,
            simulated_scale: None,
        },
    );
    window
}

/// The backing scale of `window`'s surface: GDK's fractional `scale` where
/// the surface has one (GTK 4.12+, used on Wayland), else the integer scale
/// factor (`GDK_SCALE` on X11). 1 before the window is realized.
pub(crate) fn window_scale(window: &gtk4::ApplicationWindow) -> f32 {
    if let Some(surface) = window.surface() {
        if surface.find_property("scale").is_some() {
            let scale = surface.property::<f64>("scale") as f32;
            if scale.is_finite() && scale > 0.0 {
                return scale;
            }
        }
    }
    window.scale_factor().max(1) as f32
}

/// Report scale changes: the integer factor on every backend, and the
/// surface's fractional scale where GDK has one.
fn connect_scale(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
    let weak = Rc::downgrade(shared);
    window.connect_scale_factor_notify(move |_| {
        if let Some(shared) = weak.upgrade() {
            if !shared.suppress.get() {
                sync_scales(&shared);
            }
        }
    });
    let weak = Rc::downgrade(shared);
    window.connect_realize(move |window| {
        let Some(surface) = window.surface() else {
            return;
        };
        if surface.find_property("scale").is_none() {
            return;
        }
        let weak = weak.clone();
        surface.connect_notify_local(Some("scale"), move |_, _| {
            if let Some(shared) = weak.upgrade() {
                if !shared.suppress.get() {
                    sync_scales(&shared);
                }
            }
        });
    });
}

/// Send `WindowScaleChanged` for every window whose scale differs from the
/// last one reported (1 for a new window, so a window created at scale 1
/// reports nothing).
pub(crate) fn sync_scales(shared: &Rc<Shared>) {
    loop {
        let next = {
            let mut state = shared.state.borrow_mut();
            let mut windows: Vec<(&WindowId, &mut WindowEntry)> =
                state.windows.iter_mut().collect();
            windows.sort_by_key(|(id, _)| **id);
            windows.into_iter().find_map(|(id, entry)| {
                let scale = entry
                    .simulated_scale
                    .unwrap_or_else(|| window_scale(&entry.window));
                (scale != entry.scale).then(|| {
                    entry.scale = scale;
                    (*id, scale)
                })
            })
        };
        let Some((window, scale)) = next else {
            break;
        };
        dispatch(shared, Event::WindowScaleChanged { window, scale });
    }
}

/// Most reports one [`sync_appearance`] delivers per window: a bound for
/// apps whose report handlers keep flipping the override.
const APPEARANCE_ROUNDS_PER_WINDOW: usize = 8;

/// Render the effective appearance and report it to every window whose
/// last report differs: on creation, on system changes, on overrides.
///
/// A report's handler may itself change the effective appearance (an
/// override set in response), so reports go out one window at a time and
/// the effective appearance is recomputed before each: no window is left
/// with a report that a later override made stale.
fn sync_appearance(shared: &Rc<Shared>) {
    if shared.syncing_appearance.replace(true) {
        return;
    }
    let windows = shared.state.borrow().windows.len();
    let mut settled = false;
    for _ in 0..windows.max(1) * APPEARANCE_ROUNDS_PER_WINDOW {
        let Some((window, effective)) = next_appearance_report(shared) else {
            settled = true;
            break;
        };
        dispatch(
            shared,
            Event::WindowAppearanceChanged {
                window,
                appearance: effective,
            },
        );
    }
    if !settled {
        // The bound was hit: the last report's handler may have requested
        // another appearance. Render it anyway, so GTK never shows a
        // stale one; only the report is dropped.
        if let Some(effective) = effective_appearance(shared) {
            shared.system_appearance.render(effective);
            #[cfg(debug_assertions)]
            eprintln!(
                "aluminium-gtk: appearance reports did not settle after \
                 {APPEARANCE_ROUNDS_PER_WINDOW} rounds per window; \
                 rendering the last requested appearance, {effective:?}"
            );
        }
    }
    shared.syncing_appearance.set(false);
}

/// Render the current effective appearance and pick the first window whose
/// last report differs from it, marking it reported.
fn next_appearance_report(shared: &Shared) -> Option<(WindowId, Appearance)> {
    let effective = effective_appearance(shared)?;
    shared.system_appearance.render(effective);
    let mut state = shared.state.borrow_mut();
    let (window, entry) = state
        .windows
        .iter_mut()
        .filter(|(_, w)| w.reported != Some(effective))
        .min_by_key(|(id, _)| **id)?;
    entry.reported = Some(effective);
    Some((*window, effective))
}

/// The appearance every window renders: the most recent override among open
/// windows, else the system's; `None` with no windows.
fn effective_appearance(shared: &Shared) -> Option<Appearance> {
    let state = shared.state.borrow();
    if state.windows.is_empty() {
        return None;
    }
    let requested = state
        .windows
        .values()
        .filter(|w| w.appearance != WindowAppearance::System)
        .max_by_key(|w| w.override_seq)
        .map(|w| w.appearance);
    let wanted = match requested {
        Some(WindowAppearance::Dark) => Appearance::Dark,
        Some(WindowAppearance::Light) => Appearance::Light,
        _ => shared.system_appearance.system(),
    };
    // A dark-only theme renders dark whatever was asked for; report what
    // is on screen.
    Some(if shared.system_appearance.theme_is_dark_only() {
        Appearance::Dark
    } else {
        wanted
    })
}

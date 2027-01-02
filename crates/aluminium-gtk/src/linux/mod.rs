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
//!
//! * **Window layout.** A window's child is a vertical box: the menu bar,
//!   when the app has one ([`menu`]), then the root canvas.
//!
//! * **After the batch.** Work that must not run while a batch is applied
//!   (presenting alerts and context menus, pointer cancels for widgets the
//!   batch hid) is queued in `Shared::after_batch` and run once it is.
//!
//! * **Threads** ([`waker`]). The waker is `Send`: it schedules a zero
//!   timeout on the GLib main context, which finds the backend through a
//!   thread-local registry and dispatches `Event::Wake`.
//!
//! * **Presentation** ([`shape`], [`animate`], [`pointer`], [`alerts`],
//!   [`palette`]). Shapes, transactions on tick callbacks, pointer events,
//!   alerts and system colours.

mod a11y;
mod accent;
mod adw;
mod alerts;
mod animate;
mod appearance;
mod behind;
mod canvas;
mod cell_grid;
mod check;
mod chrome;
mod css;
mod cues;
mod dialogs;
mod driver;
mod driver_c;
mod driver_d;
mod driver_e;
mod edges;
mod focus;
mod font;
mod font_copies;
mod fonts;
mod hover;
mod icons;
mod ime;
mod keys;
mod layout;
mod locale;
mod log_view;
mod measure;
mod menu;
mod metrics;
mod native;
mod number;
mod palette;
mod pickers;
mod pointer;
mod props;
mod refuse;
mod ring;
mod scroll;
mod services;
mod shape;
mod sheets;
mod split;
mod status_item;
mod status_popover;
mod table;
mod test_im;
mod touch;
mod waker;
mod web_view;
mod xtest;
mod xtouch;

pub use a11y::atspi::NodeInfo as AtspiNode;
pub use cell_grid::{CellsAtspiClient, ScriptedIm};
pub use check::{AllocationMismatch, CHECK_FRAMES_ENV};
pub use driver::GtkTestDriver;
pub use driver_c::{Capture, ShapeColors, SurfacePaint};
pub use driver_d::SplitFrames;
pub use driver_e::LogCounters;
#[cfg(feature = "libadwaita")]
pub use layout::adw::Sources as LayoutSources;
pub use status_popover::StatusPopoverPlacement;
pub use table::driver::TextColumn as TableTextColumn;
pub use xtest::WmRequest;
pub use xtouch::TouchStep;

use aluminium_core::protocol::{
    AccessibilityRole, AnnouncementPriority, Appearance, ButtonRole, ButtonStyle, Capabilities,
    ControlSize, Event, FileDialogResult, FontFamily, Mutation, Prop, Rect, Shortcut, Size,
    TextMeasurer, TextStyle, Truncation, WidgetId, WidgetKind, WindowActivation, WindowAppearance,
    WindowControls, WindowId, WindowStyle,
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
    /// The hoverable surfaces.
    hovers: hover::Hovers,
    state: RefCell<State>,
    css: css::AppCss,
    /// The Pango measurer, refreshed when the font settings change.
    measurer: measure::GtkMeasurer,
    /// What the core measures with: normally `measurer`; the test driver
    /// may substitute the headless heuristic.
    layout_measurer: Rc<dyn TextMeasurer>,
    system_appearance: appearance::SystemAppearance,
    /// The desktop's accent over the theme's named colours.
    accent: accent::AccentCss,
    /// Orders appearance overrides: the most recent one wins.
    override_seq: Cell<u64>,
    /// True while [`sync_appearance`] is delivering reports; a nested call
    /// (from a report's own batch) leaves the work to the running loop.
    syncing_appearance: Cell<bool>,
    quit: Cell<bool>,
    /// The test driver holds the core's timers (`hold_timers`): what they
    /// tick meanwhile is dropped.
    timers_held: Cell<bool>,
    /// Every event delivered to the core, when the test driver asks.
    event_log: RefCell<Option<Vec<Event>>>,
    frame_check: Rc<check::FrameCheck>,
    /// Handlers on the process-wide `GtkSettings`, disconnected on drop so
    /// a finished backend instance leaves nothing behind.
    settings_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    /// Handlers on libadwaita's process-wide style manager, disconnected
    /// on drop likewise.
    style_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    /// The widget last reported focused (`FocusChanged { focused: true }`
    /// without a matching `false` yet).
    focus_reported: Cell<Option<WidgetId>>,
    /// The last widget with text in it that had the focus: its caret and selection
    /// are where the user left them, whatever button was clicked since.
    last_text: Cell<Option<WidgetId>>,
    /// The focused surface's focus ring.
    /// Number inputs to measure at the end of the batch.
    changed_numbers: RefCell<Vec<WidgetId>>,
    ring: RefCell<Option<ring::Ring>>,
    /// How often a list was searched for the row that has the ring.
    ring_searches: Cell<usize>,
    /// True while [`focus::sync`] is delivering reports.
    syncing_focus: Cell<bool>,
    /// What lost GTK's focus to a modal surface over it, by window.
    set_aside: RefCell<Vec<behind::SetAside>>,
    /// What had the focus until something in a dialog or a popover took it
    /// (`behind.rs`).
    lent: RefCell<Vec<behind::Lent>>,
    /// The pointer button, or finger, that is down.
    held: pointer::Held,
    modal_changes: aluminium_core::modals::ModalChanges,
    /// The first finger on each window.
    fingers: RefCell<Vec<Rc<touch::Finger>>>,
    /// The fingers that are down and GTK hears nothing of.
    unheard: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, pointer::By)>>,
    /// The tray host's xdg-activation token for the tray click or menu
    /// choice being handled, while its handler runs, until a window uses it
    /// (see `status_item::with_token`, `focus::bring_to_front`).
    activation_token: RefCell<Option<String>>,
    /// Requests for the focus for a window the app brings to the front,
    /// for the test driver.
    activations: Cell<u32>,
    /// A button's role, visibility or enablement changed: GTK's default
    /// widget is recomputed at the end of the batch.
    defaults_dirty: Cell<bool>,
    /// What the core sizes controls with: measured from GTK, or the core's
    /// defaults when the test driver substitutes a measurer.
    metrics: metrics::Metrics,
    /// Whether [`table_insets_changed`] is about to tell the core.
    insets_queued: Cell<bool>,
    /// Scripted file-panel responses from the test driver, used in order;
    /// `None` until it scripts one (panels are then real GTK panels).
    dialog_script: RefCell<Option<std::collections::VecDeque<Option<Vec<std::path::PathBuf>>>>>,
    /// Open input-method compositions, by input.
    compositions: RefCell<HashMap<WidgetId, ime::Composition>>,
    /// Notices a composition starting, before GTK deletes the selection.
    preedit_start: ime::PreeditStart,
    /// The menu bar and the context menu on screen.
    menus: RefCell<menu::Menus>,
    /// Alerts on screen and queued.
    alerts: RefCell<alerts::Alerts>,
    /// Sheet groups, and what app-modal dialogs block.
    sheets: RefCell<sheets::Sheets>,
    /// What the controls of blocked windows, and disabled controls, held
    /// before the block (or being disabled), or were given by the app since
    /// (see `refuse`).
    kept_values: RefCell<HashMap<WidgetId, Prop>>,
    /// Whether a control may be disabled: set when one is, cleared when
    /// `refuse::sync` finds none.
    any_disabled: Cell<bool>,
    /// The environment last reported to the core.
    environment: Cell<aluminium_core::protocol::Environment>,
    /// The transaction in force while a batch is applied.
    transaction: Cell<Option<animate::Transaction>>,
    /// Running animations, by widget and channel.
    animations: RefCell<HashMap<(WidgetId, animate::Channel), animate::Running>>,
    /// Work a batch left for after it is applied (a pointer capture its
    /// hiding cancelled): run, in order, once `suppress` is off.
    after_batch: RefCell<Vec<AfterBatchFn>>,
    /// Every `Table` (see `table`).
    tables: RefCell<table::Tables>,
    /// This instance's entry in the waker registry ([`waker`]); 0 before
    /// `boot`.
    waker_id: Cell<u64>,
    /// WS-6E: where clipboard writes and opened URLs go (`services`).
    services: RefCell<services::Services>,
    /// WS-6E: whether a StatusNotifierItem host was found at startup, and
    /// the items shown (`status_item`).
    status_supported: Cell<bool>,
    status_items: RefCell<status_item::StatusItems>,
    /// Where each status item was last clicked, as the tray host said
    /// (root-window pixels; 0, 0 when it did not say).
    status_clicks: RefCell<HashMap<aluminium_core::protocol::StatusItemId, (i32, i32)>>,
    /// Where each status item's popover window went (`status_popover`).
    status_popovers: RefCell<HashMap<WindowId, status_popover::StatusPopoverPlacement>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        waker::unregister(self.waker_id.get());
        let handlers = self.settings_handlers.take();
        if let Some(settings) = gtk4::Settings::default() {
            for handler in handlers {
                settings.disconnect(handler);
            }
        }
        adw::disconnect_style_changed(self.style_handlers.take());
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
    /// The window's child: the menu bar (when the app has one) above the
    /// root canvas.
    layout: gtk4::Box,
    /// The canvas widgets with a `Window` parent are placed in.
    root: Canvas,
    /// The window's menu bar and its actions.
    menu: menu::WindowMenu,
    /// The header bar, title, toolbar and insets.
    chrome: chrome::Chrome,
    /// Whether the focus ring shows.
    cues: Rc<cues::Cues>,
    /// The controls the user has (effective: zoom never without resize).
    controls: WindowControls,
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
    /// Pointer events, when the widget reports them.
    pointer: Option<pointer::Pointer>,
    /// The gestures that ask for a context menu (secondary click, touch
    /// long press), when the widget has one.
    context_gesture: Option<(gtk4::GestureClick, gtk4::GestureLongPress)>,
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
    a11y_selected: bool,
    a11y_identifier: Option<String>,
    /// Surfaces: takes keyboard focus and reports keys.
    focusable: bool,
    /// Surfaces: has a click handler.
    clickable: bool,
    key_equivalent: Option<Shortcut>,
    /// Buttons and clickable surfaces.
    button_role: ButtonRole,
    /// `Prop::Enabled(false)`: kept for kinds whose native widget stays
    /// sensitive (a surface's children keep their own enabled state), so
    /// a disabled role surface never takes Return or Escape.
    disabled: bool,
    /// Text areas: what Tab does (`Prop::TextTabKey`).
    tab_key: aluminium_core::protocol::TextTabKey,
    /// Web views: the page has its keys before the app (`Prop::WebKeys`).
    page_first: bool,
    /// Surfaces: an in-window modal (`Prop::Modal`).
    modal: bool,
    /// Surfaces: whether they have a focus ring (`Prop::FocusRing`).
    focus_ring: aluminium_core::protocol::FocusRingVisibility,
    /// What the toolbar does behind it (`Prop::ModalToolbar`).
    modal_toolbar: aluminium_core::protocol::ModalToolbar,
    /// `Hoverable`.
    hoverable: bool,
    /// Images: the semantic icon shown (`Prop::Icon`) and its tint.
    icon: Option<aluminium_core::protocol::Icon>,
    icon_tint: Option<aluminium_core::protocol::Rgba>,
    button_style: ButtonStyle,
    control_size: ControlSize,
    /// Asks for a context menu (`Prop::ContextMenu`).
    context_menu: bool,
    /// Surfaces and shapes: the pointer events reported.
    pointer_mask: aluminium_core::protocol::PointerMask,
    /// The cursor the app set, if any.
    cursor: Option<aluminium_core::protocol::CursorKind>,
    /// Props that paint a system colour, one per kind, re-applied when the
    /// appearance flips.
    pub(crate) system_props: Vec<Prop>,
    /// Surfaces: the themed control's state, for accessibility.
    pub(crate) control: ControlState,
    /// Labels.
    wrap: bool,
    line_limit: u32,
    truncation: Option<Truncation>,
}

/// A themed control's state, as its surface reports it to assistive
/// technology (see `a11y::apply_control_state`).
#[derive(Clone, Debug, Default)]
pub(crate) struct ControlState {
    pub(crate) checked: bool,
    pub(crate) indeterminate: bool,
    pub(crate) items: Vec<String>,
    pub(crate) selected: usize,
    /// A group's value in words (`Prop::Text` on a surface: a date
    /// picker's date), said as a choice is.
    pub(crate) text: String,
    /// `Value` and `Range`, for when `AccessibilityRange` goes.
    pub(crate) value: f64,
    pub(crate) range: Option<(f64, f64)>,
    /// `AccessibilityRange`: in the place of `Value` and `Range` while set,
    /// and what lets assistive technology set the value.
    pub(crate) adjustable: Option<Box<aluminium_core::protocol::AccessibilityRange>>,
    /// Whether the choice is in the accessible description (see
    /// `a11y::sync_selected`), so nothing else's is reset.
    described: bool,
}

/// What this backend supports beyond the base protocol.
pub(crate) fn capabilities() -> Capabilities {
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
    caps.accessibility_range = true;
    caps.accessibility_actions = true;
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
    // Phase C: see `menu`, `alerts`, `dialogs`, `pointer`, `shape`,
    // `animate` and `appearance`.
    caps.menu_bar = true;
    caps.context_menus = true;
    caps.alerts = true;
    // An alert with no window: a `GtkAlertDialog` with no parent.
    caps.windowless_alerts = true;
    // `gtk_window_present`, as far as the desktop lets an app take focus.
    caps.window_focus = true;
    // On X11 the window manager is told whether a new window wants the
    // focus. On Wayland the compositor decides alone.
    // Before GTK starts there is no display to ask.
    caps.window_activation = gtk4::is_initialized()
        && gtk4::gdk::Display::default()
            .is_some_and(|display| display.type_().name() == "GdkX11Display");
    // Off: no frame is saved, and GTK 4 cannot place a window.
    caps.window_frame_autosave = false;
    // A sheet is a modal dialog transient for its window, the contract's
    // GTK mapping (and what `Modal` is too: GTK 4 has no app-modal).
    caps.sheets = true;
    // W6-H: `WidgetKind::CellGrid` is drawn natively (see `cell_grid`).
    caps.cell_grid = true;
    // W6-I: `WidgetKind::Table` is a GtkListView or GtkColumnView (see
    // `table`).
    caps.tables = true;
    // W6-K3: a `GtkCalendar` in the page and a `GtkColorDialogButton` (see
    // `pickers`). GTK has no date field, and its calendar no limits; its
    // colour dialog reports once, on Select.
    caps.calendar = true;
    caps.color_well = true;
    caps.file_dialog_multiple = true;
    caps.file_dialog_directories = true;
    caps.pointer_events = true;
    caps.cursors = true;
    caps.surface_shadow = true;
    caps.surface_opacity = true;
    caps.surface_corner_radii = true;
    caps.shapes = true;
    caps.shape_gradients = true;
    caps.transactions = true;
    caps.system_colors = true;
    caps.environment = true;
    // Phase D: see `chrome`, `split`, `icons`, `font`, `adw`.
    caps.window_styles = true;
    caps.window_insets = true;
    // In the header bar, an `AdwHeaderBar` or a `GtkHeaderBar` (see
    // `chrome`): a native search field either way.
    caps.toolbars = true;
    // libadwaita's style classes paint the roles; without it the core
    // sends the theme's colours as ordinary props.
    caps.surface_roles = adw::enabled();
    caps.icons = true;
    caps.split_views = true;
    // Pango takes numeric weights and a line-height factor; the measurer
    // uses the same attributes (see `font`).
    caps.font_weights = true;
    caps.line_height = true;
    // WS-1D2: see `keys` (modal surfaces, surface button roles and key
    // equivalents) and `announce`.
    caps.modal_surfaces = true;
    caps.surface_button_roles = true;
    caps.surface_key_equivalents = true;
    caps.announcements = true;
    // `Prop::Borderless`: flat entries, frameless text areas (`props`).
    caps.borderless_text = true;
    // WS-6E: see `web_view`, `log_view`, `status_item` and `services`.
    // `status_items` is decided at startup (`Shared::boot`). There is no
    // GTK 4 way to keep a window off the taskbar, nor a second launch of a
    // non-unique app to report as `Reopen`, so `activation_policy` and
    // `reopen` stay off.
    caps.web_view = web_view::AVAILABLE;
    caps.log_view = true;
    caps.clipboard_write = true;
    caps.open_url = true;
    caps.quit_requests = true;
    // Phase 5b-5. "Don't ask again" is a check button in an
    // `AdwAlertDialog` (`alerts.rs`); a `GtkAlertDialog` has no room for
    // one. Placement stays off: GTK 4 cannot place a window (Wayland
    // leaves it to the compositor, and GTK 4 dropped `gtk_window_move`).
    caps.alert_suppression = adw::enabled();
    // `WebViewLoadFailed` from `load-failed`, restarts after
    // `web-process-terminated`, `ReloadWebView` (`web_view.rs`).
    caps.web_view_failures = web_view::AVAILABLE;
    caps.web_view_keys = web_view::AVAILABLE;
    // `SetStandardMenuBar` (`menu::set_standard`): Ctrl-Q and Ctrl-W.
    caps.standard_menu_bar = true;
    // `Prop::Step` on a `GtkScale` (`native::ScaleSteps`).
    caps.slider_step = true;
    // `CreateWindow`'s controls (`create_window`, `chrome::set_controls`).
    caps.window_controls = true;
    caps
}

/// `Mutation::Announce`: GTK's `gtk_accessible_announce` (4.14) on the
/// window it concerns, else the active window, else any: AT-SPI's
/// `Announcement` event, polite or assertive. Nothing happens without a
/// window or a screen reader.
///
/// Not on GTK's test AT context: GTK falls back to it when AT-SPI cannot
/// reach the accessibility bus (`GTK_A11Y=test` also selects it), and it
/// has no `announce` method, which `gtk_accessible_announce` calls without
/// checking (a crash on GTK 4.14 to 4.22). There is no screen reader to
/// hear it there anyway.
fn announce(
    shared: &Shared,
    window: Option<WindowId>,
    message: &str,
    priority: AnnouncementPriority,
) {
    let state = shared.state.borrow();
    let target = window
        .and_then(|id| state.windows.get(&id))
        .or_else(|| state.windows.values().find(|w| w.window.is_active()))
        .or_else(|| state.windows.values().next())
        .map(|w| w.window.clone());
    drop(state);
    if let Some(target) = target {
        if !can_announce(&target) {
            return;
        }
        let priority = match priority {
            AnnouncementPriority::Assertive => gtk4::AccessibleAnnouncementPriority::High,
            _ => gtk4::AccessibleAnnouncementPriority::Medium,
        };
        target.announce(message, priority);
    }
}

/// Whether `accessible`'s AT context can make an announcement (not GTK's
/// test context; see [`announce`]).
fn can_announce(accessible: &impl IsA<gtk4::Accessible>) -> bool {
    accessible.at_context().type_().name() != "GtkTestATContext"
}

/// Deferred work, see [`Shared::after_batch`].
pub(crate) type AfterBatchFn = Box<dyn FnOnce(&Rc<Shared>)>;

/// Run the work batches left behind (see [`Shared::after_batch`]).
pub(crate) fn run_after_batch(shared: &Rc<Shared>) {
    loop {
        let next = {
            let mut queue = shared.after_batch.borrow_mut();
            (!queue.is_empty()).then(|| queue.remove(0))
        };
        match next {
            Some(work) => work(shared),
            None => break,
        }
    }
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
        platform_metrics: bool,
        frame_check: Rc<check::FrameCheck>,
    ) -> Rc<Self> {
        font_copies::sweep_once();
        let measurer = measure::GtkMeasurer::new();
        let css = css::AppCss::new();
        let system_appearance = appearance::SystemAppearance::new();
        let accent = accent::AccentCss::new();
        let accent_color = system_appearance.accent_to_define();
        palette::set_accent(accent_color);
        accent.apply(accent_color, system_appearance.system() == Appearance::Dark);
        // Before any window: the read flips the theme's variant.
        let palette = palette::Palette::read();
        palette::install(palette);
        // Without the platform's, a test driver's frames are those of the
        // headless backend.
        let metrics = if platform_metrics {
            metrics::Metrics::measured(&measurer, &css, palette)
        } else {
            metrics::Metrics::core_default()
        };
        let layout_measurer = layout_measurer.unwrap_or_else(|| Rc::new(measurer.clone()));
        let hold = app.as_ref().map(|app| app.hold());
        Rc::new(Shared {
            core,
            app,
            hold: RefCell::new(hold),
            suppress: Cell::new(false),
            hovers: hover::Hovers::default(),
            state: RefCell::new(State::default()),
            css,
            measurer,
            layout_measurer,
            system_appearance,
            accent,
            override_seq: Cell::new(0),
            syncing_appearance: Cell::new(false),
            quit: Cell::new(false),
            timers_held: Cell::new(false),
            event_log: RefCell::new(None),
            dialog_script: RefCell::new(None),
            compositions: RefCell::new(HashMap::new()),
            preedit_start: ime::PreeditStart::default(),
            frame_check,
            settings_handlers: RefCell::new(Vec::new()),
            insets_queued: Cell::new(false),
            style_handlers: RefCell::new(Vec::new()),
            focus_reported: Cell::new(None),
            last_text: Cell::new(None),
            changed_numbers: RefCell::default(),
            ring: RefCell::new(None),
            ring_searches: Cell::new(0),
            syncing_focus: Cell::new(false),
            set_aside: RefCell::default(),
            lent: RefCell::default(),
            held: pointer::Held::default(),
            modal_changes: Default::default(),
            fingers: RefCell::default(),
            unheard: RefCell::default(),
            activation_token: RefCell::new(None),
            activations: Cell::new(0),
            defaults_dirty: Cell::new(false),
            metrics,
            waker_id: Cell::new(0),
            services: RefCell::new(services::Services::default()),
            status_supported: Cell::new(status_item::supported()),
            status_items: RefCell::new(status_item::StatusItems::default()),
            status_clicks: RefCell::default(),
            status_popovers: RefCell::default(),
            menus: RefCell::new(menu::Menus::default()),
            alerts: RefCell::new(alerts::Alerts::default()),
            sheets: RefCell::new(sheets::Sheets::default()),
            kept_values: RefCell::default(),
            any_disabled: Cell::default(),
            environment: Cell::new(aluminium_core::protocol::Environment::default()),
            after_batch: RefCell::new(Vec::new()),
            tables: RefCell::new(table::Tables::default()),
            transaction: Cell::new(None),
            animations: RefCell::new(HashMap::new()),
        })
    }

    /// Contract order: capabilities and measurer, then `init`, then apply
    /// (which presents the windows only after the whole batch is in place).
    fn boot(self: &Rc<Self>) {
        let mut caps = capabilities();
        caps.status_items = self.status_supported.get();
        self.core.set_capabilities(caps);
        self.core
            .set_measurer(MeasurerHandle(self.layout_measurer.clone()));
        self.core.set_metrics(self.metrics.clone());
        self.core
            .set_native_geometry(scroll::GtkGeometry(Rc::downgrade(self)));
        // Work posted through a `UiHandle` from any thread wakes the loop.
        self.waker_id.set(waker::install(self));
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
                    // System colours come from the theme: re-read them.
                    sync_appearance(&shared);
                    table_insets_changed(&shared);
                }
            }));
            let weak = Rc::downgrade(self);
            handlers.push(settings.connect_gtk_overlay_scrolling_notify(move |_| {
                if let Some(shared) = weak.upgrade() {
                    table_insets_changed(&shared);
                }
            }));
        }
        let weak = Rc::downgrade(self);
        handlers.extend(self.system_appearance.connect_changed(move || {
            if let Some(shared) = weak.upgrade() {
                sync_appearance(&shared);
            }
        }));
        let weak = Rc::downgrade(self);
        handlers.extend(self.system_appearance.connect_environment_changed(move || {
            if let Some(shared) = weak.upgrade() {
                sync_environment(&shared);
            }
        }));
        let weak = Rc::downgrade(self);
        self.style_handlers
            .replace(adw::connect_style_changed(move || {
                if let Some(shared) = weak.upgrade() {
                    palette::invalidate();
                    sync_appearance(&shared);
                    sync_environment(&shared);
                    table_insets_changed(&shared);
                }
            }));
        self.settings_handlers.replace(handlers);
        let batch = self.core.init();
        apply(self, batch);
        // After `init`'s batch: the environment, when it is not the
        // default.
        sync_environment(self);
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
    adw::init().map_err(AluError::Backend)?;
    let app = adw::application(gio::ApplicationFlags::NON_UNIQUE, application_id);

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
        let shared = Shared::new(core, Some(app.clone()), None, true, check.clone());
        // The application's `quit` action (the desktop's Quit for the app)
        // goes through termination, never around the core.
        let quit_action = gio::SimpleAction::new("quit", None);
        let weak = Rc::downgrade(&shared);
        quit_action.connect_activate(move |_, _| {
            if let Some(shared) = weak.upgrade() {
                terminate(&shared);
            }
        });
        app.add_action(&quit_action);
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
/// echoes emitted while a batch is being applied, and `refuse` the input of
/// a window under an alert.
pub(crate) fn dispatch(shared: &Rc<Shared>, event: Event) {
    if !shared.suppress.get() && !refuse::refuses(shared, &event) {
        deliver(shared, event);
    }
}

/// [`dispatch`] for the number typed in field `id` that it now takes.
pub(crate) fn dispatch_typed(shared: &Rc<Shared>, id: WidgetId, event: Event) {
    if !shared.suppress.get() && !refuse::refuses_typed(shared, id) {
        deliver(shared, event);
    }
}

fn deliver(shared: &Rc<Shared>, event: Event) {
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
    to_show: Vec<(gtk4::ApplicationWindow, WindowActivation)>,
    /// `Focus` requests, applied in order once everything else is.
    focus: Vec<WidgetId>,
    /// `FocusWindow` requests, applied once the batch's windows show.
    focus_windows: Vec<WindowId>,
    dialogs: Vec<dialogs::DialogRequest>,
    alerts: Vec<alerts::AlertRequest>,
    /// `ScrollToVisible` requests, run once the batch is laid out.
    scroll: Vec<WidgetId>,
    /// Panels taken down with their window, still owed a completion.
    cancelled_dialogs: Vec<u64>,
    /// Rows held for sliders the batch destroyed, let go.
    let_go: Vec<Event>,
    quit: bool,
}

/// Apply one mutation batch, in order; then present the windows it created,
/// report appearances, present file panels, and honour `Quit`.
pub(crate) fn apply(shared: &Rc<Shared>, batch: Vec<Mutation>) {
    let mut after = AfterBatch::default();
    shared.suppress.set(true);
    // Every batch starts without a transaction.
    shared.transaction.set(None);
    for mutation in batch {
        apply_mutation(shared, mutation, &mut after);
    }
    shared.transaction.set(None);
    // Font classes added by this batch, in one stylesheet reload.
    shared.css.flush();
    keys::refresh_defaults(shared);
    shared.suppress.set(false);
    let modals = behind::has_modals(shared);
    let refusing = shared.any_disabled.get() || !shared.held.over().is_empty();
    if shared.sheets.borrow().any() || refusing || modals {
        refuse::sync(shared);
    }

    if modals || !shared.modal_changes.none_shown() {
        keys::note_modals(shared);
    }
    if modals {
        pointer::mark_covered(shared);
    }

    run_after_batch(shared);
    pointer::end_covered(shared);
    hover::sync(shared);
    table::after_batch(shared);
    number::measure_changed(shared);
    // Exactly one completion per request, even when its window closed.
    for id in after.cancelled_dialogs {
        dispatch(
            shared,
            Event::FileDialogFinished(FileDialogResult::cancelled(id)),
        );
    }
    for event in after.let_go {
        dispatch(shared, event);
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
    for (window, activation) in after.to_show {
        menu::fit_default_size(shared, &window);
        focus::show_new(shared, &window, activation);
        // GTK focuses the first focusable widget of a window it shows.
        // The contract has no such initial focus (the core asks for one
        // with `Focus`, for `.autofocus()`), so take it back before
        // anything is reported.
        gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
    }
    shared.syncing_focus.set(quiet);
    if presented {
        sheets::windows_presented(shared);
        // Showing a window and moving its focus can reset its default
        // widget.
        shared.defaults_dirty.set(true);
        keys::refresh_defaults(shared);
    }
    for id in after.focus_windows {
        let window = {
            let state = shared.state.borrow();
            state.windows.get(&id).map(|w| w.window.clone())
        };
        if let Some(window) = window {
            focus::bring_to_front(shared, &window);
        }
    }
    for id in after.focus {
        focus::request(shared, id);
        cues::focus_asked(shared, id);
    }
    // The toolbar can take the focus again before it is given back, and is
    // insensitive once it is set aside.
    chrome::sync_covered(shared, false);
    focus::sync(shared);
    chrome::sync_covered(shared, true);
    for id in after.scroll {
        scroll::scroll_to_visible(shared, id);
    }
    sync_appearance(shared);
    cues::after_batch(shared);
    ring::sync(shared);
    sync_scales(shared);
    for request in after.dialogs {
        dialogs::present(shared, request);
    }
    for request in after.alerts {
        alerts::request(shared, request);
    }
    // A window that closed may have taken a block with it.
    alerts::pump_all(shared);
    menu::after_batch(shared);
    table::after_menus(shared);
    status_item::after_batch(shared);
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
            style,
            subtitle,
            activation,
            controls,
            placement,
            ..
        } => {
            let gtk_window = create_window(
                shared,
                window,
                (&title, &subtitle, style),
                (width, height),
                (min_width, min_height),
                (appearance, controls),
            );
            // GTK places no other window (`window_placement` is off).
            if let aluminium_core::protocol::WindowPlacement::StatusItem { id } = placement {
                status_popover::attach(shared, window, &gtk_window, id, (width, height));
            }
            after.to_show.push((gtk_window, activation));
        }
        Mutation::SetWindowTitle { window, title } => {
            match shared.state.borrow().windows.get(&window) {
                Some(entry) => {
                    entry.window.set_title(Some(&title));
                    entry.chrome.set_title(&title);
                }
                None => debug_assert!(false, "SetWindowTitle for unknown {window:?}"),
            }
        }
        Mutation::SetWindowSubtitle { window, subtitle } => {
            if let Some(entry) = shared.state.borrow().windows.get(&window) {
                entry.chrome.set_subtitle(&subtitle);
            }
        }
        Mutation::SetToolbar { window, toolbar } => chrome::set_toolbar(shared, window, toolbar),
        Mutation::SetToolbarItemState {
            window,
            item,
            enabled,
            checked,
        } => chrome::set_item_state(shared, window, item, enabled, checked),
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
        Mutation::ScrollToVisible { id } => after.scroll.push(id),
        Mutation::Announce {
            window,
            message,
            priority,
        } => announce(shared, window, &message, priority),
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
                    // A widget's first frame never animates.
                    let had_frame = entry.frame.replace(frame).is_some();
                    let root = entry.native.root();
                    let container = entry.container.clone();
                    let from = container.frame_of(&root).unwrap_or(frame);
                    let target = root.clone();
                    animate::change(
                        shared,
                        id,
                        animate::Channel::Frame,
                        &root,
                        had_frame,
                        move |t| {
                            container.set_frame(&target, animate::lerp_rect(from, frame, t));
                        },
                    );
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
            hover::forget(shared, id);
            // Its context menu closes with no report, its animations stop
            // and its pointer capture ends silently.
            menu::forget_widget(shared, id);
            animate::forget(shared, id);
            after.let_go.extend(table::slider_goes(shared, id));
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
            // Its alerts go first, with no report, while their parent is
            // alive: GtkAlertDialog tears its window down on cancel, and
            // would destroy one already gone with its parent.
            alerts::close_window(shared, window);
            after.alerts.retain(|a| a.window != Some(window));
            // Its modal panels too, while their parent is alive (GTK would
            // leave them on screen): a portal panel's hide unexports its
            // parent, and crashes on one already destroyed.
            after
                .cancelled_dialogs
                .extend(dialogs::cancel_for_window(shared, window));
            shared.status_popovers.borrow_mut().remove(&window);
            let removed = shared.state.borrow_mut().windows.remove(&window);
            // Opened and closed in one batch: never shown.
            if let Some(entry) = &removed {
                after.to_show.retain(|(w, _)| w != &entry.window);
            }
            match removed {
                // `destroy()` (not `close()`): `close()` would re-emit
                // `close-request`, which the contract reserves for the
                // user. Child widgets were already destroyed by the
                // preceding leaf-first `Destroy` mutations.
                Some(entry) => {
                    touch::forget_window(shared, entry.window.upcast_ref());
                    pointer::forget_window(shared, entry.window.upcast_ref());
                    entry.window.destroy();
                }
                None => debug_assert!(false, "CloseWindow for unknown {window:?}"),
            }
            // Its bar's menu may have been open.
            menu::bar_settled_soon(shared);
            // Zero windows is a running state: timers keep firing until
            // the core stops them (it already sent `StopTimer` for the
            // window's own) or quits.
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
                if !shared.timers_held.get() {
                    dispatch(&shared, Event::Tick { id });
                }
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
        Mutation::ShowAlert {
            id,
            window,
            style,
            title,
            message,
            buttons,
            behavior,
            suppression,
            ..
        } => after.alerts.push(alerts::AlertRequest {
            id,
            window: Some(window),
            style,
            title,
            message,
            buttons,
            behavior,
            suppression,
        }),
        Mutation::ShowAppAlert {
            id,
            style,
            title,
            message,
            buttons,
            behavior,
            suppression,
        } => after.alerts.push(alerts::AlertRequest {
            id,
            window: None,
            style,
            title,
            message,
            buttons,
            behavior,
            suppression,
        }),
        Mutation::FocusWindow { window } => after.focus_windows.push(window),
        update @ Mutation::SetMenuBar { .. } => menu::update_bar(shared, update),
        Mutation::SetMenuItemState {
            item,
            enabled,
            checked,
        } => {
            status_item::set_item_state(shared, item, enabled, checked);
            menu::set_pending_item_state(shared, item, enabled, checked);
            menu::update_bar(shared, mutation);
        }
        Mutation::ShowContextMenu {
            id,
            menu,
            x,
            y,
            opening,
        } => menu::show_context(shared, id, menu, x, y, opening),
        Mutation::CloseContextMenu { id, opening } => menu::close_context(shared, id, opening),
        Mutation::Transaction { duration_ms, curve } => animate::begin(shared, duration_ms, curve),
        // WS-6E's kinds and services.
        Mutation::DecideNavigation {
            id,
            navigation,
            allow,
        } => native::decide_navigation(shared, id, navigation, allow),
        Mutation::PostWebMessage { id, message } => native::post_web_message(shared, id, message),
        Mutation::ReloadWebView { id } => native::reload_web_view(shared, id),
        Mutation::SetStandardMenuBar { bar } => menu::set_standard(shared, bar),
        Mutation::AppendText { id, text } => native::append_text(shared, id, &text),
        Mutation::SetStatusItem { id, item } => status_item::set(shared, id, item),
        Mutation::SetClipboardText { text } => services::set_clipboard_text(shared, text),
        Mutation::OpenUrl { url } => services::open_url(shared, url),
        Mutation::UpdateCells { .. } | Mutation::PasteCells { .. } => {
            cell_grid::apply_mutation(shared, &mutation);
        }
        Mutation::EditRows { .. }
        | Mutation::PutRows { .. }
        | Mutation::ReleaseRows { .. }
        | Mutation::ForgetRowHeights { .. }
        | Mutation::SelectRows { .. }
        | Mutation::ScrollToRow { .. }
        | Mutation::RowLocated { .. } => table::apply_mutation(shared, &mutation),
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
    alerts::close_all(shared);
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
        dispatch(
            shared,
            Event::FileDialogFinished(FileDialogResult::cancelled(id)),
        );
    }
    shared.quit.set(true);
    // The tray icons go with the app, not with the process's exit.
    drop(std::mem::take(&mut *shared.status_items.borrow_mut()));
    // Only `Quit` may end the loop; dropping the guard keeps the use count
    // balanced, and `quit()` is authoritative either way.
    shared.hold.borrow_mut().take();
    if let Some(app) = &shared.app {
        app.quit();
    }
}

/// The platform asked to quit the whole app (the `Quit` role without a
/// handler, Ctrl-Q with the standard bar, the application's `quit`
/// action): `QuitRequested`, the batched
/// form of the contract's termination sequence. The core asks every open
/// window to close, in ascending id order, and the batch ends with `Quit`
/// unless one refuses, whether or not the app keeps running without
/// windows ("Quit requests" in the contract).
pub(crate) fn terminate(shared: &Rc<Shared>) {
    if shared.quit.get() {
        return;
    }
    dispatch(shared, Event::QuitRequested);
}

/// Whether widget `id` is hidden, itself or through a native ancestor
/// below its window (or is not in a window at all).
pub(crate) fn widget_hidden(shared: &Shared, id: WidgetId) -> bool {
    let Some(root) = shared
        .state
        .borrow()
        .widgets
        .get(&id)
        .map(|entry| entry.native.root())
    else {
        return true;
    };
    let mut current = Some(root);
    while let Some(widget) = current {
        if widget.is::<gtk4::Window>() {
            return false;
        }
        if !widget.is_visible() {
            return true;
        }
        current = widget.parent();
    }
    true
}

/// The largest difference between the asked and the first allocated
/// content size taken for the decorations' frame (a larger one is a
/// minimum size, such as the header bar's, which nothing can undo).
const MAX_DECORATION: i32 = 32;

/// Build a window: `ApplicationWindow` → root [`Canvas`].
fn create_window(
    shared: &Rc<Shared>,
    id: WindowId,
    (title, subtitle, style): (&str, &str, WindowStyle),
    (width, height): (f32, f32),
    (min_width, min_height): (f32, f32),
    (appearance, controls): (WindowAppearance, WindowControls),
) -> gtk4::ApplicationWindow {
    debug_assert!(
        !shared.state.borrow().windows.contains_key(&id),
        "window {id:?} created twice"
    );
    let window = adw::window(shared.app.as_ref());
    window.set_title(Some(title));
    keys::attach(shared, id, &window);
    let cues = cues::Cues::attach(shared, &window);
    pointer::watch_grab(shared, &window);
    // (GTK asks the controller added last first: `pointer` begins the record of
    // each input, which `touch` holds.)
    touch::watch(shared, &window);
    pointer::watch_window(shared, &window);
    focus::watch(shared, &window);
    connect_scale(shared, &window);
    connect_row_step(shared, &window);
    // GTK's default size is for the whole window (a client-side headerbar
    // included), so the content area may come out smaller than requested.
    // The root canvas's first allocation reports the actual content size
    // and the core relayouts to it, as the contract asks.
    window.set_default_size(width.round() as i32, height.round() as i32);

    let root = Canvas::new();
    root.set_size_request(min_width.round() as i32, min_height.round() as i32);
    root.set_hexpand(true);
    root.set_vexpand(true);
    let layout = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    layout.append(&root);
    let window_chrome = chrome::build(&window, &layout, title, subtitle, style);
    // Phase 5b-5's controls: what is off, GTK does not offer (the title
    // bar's buttons, the edges, the window manager's menu); a close the
    // user still asks for (Alt+F4) the core refuses.
    let controls = controls.effective();
    window.set_resizable(controls.resizable);
    window.set_deletable(controls.closable);
    window_chrome.set_controls(controls);
    chrome::enforce_controls(&window, &window_chrome.header(), controls);
    let window_menu = menu::WindowMenu::new(shared, id, &window);
    let weak = Rc::downgrade(shared);
    // The content size asked for, until the first allocation: client-side
    // decorations (always, with libadwaita) take their frame out of the
    // default size, so the first allocation is short by it. That is
    // corrected once by growing the default size by the difference.
    // The minimum comes first on each axis.
    let requested = Cell::new(Some((
        width.max(min_width).round() as i32,
        height.max(min_height).round() as i32,
    )));
    let gtk_window = window.downgrade();
    root.connect_resized(move |w, h| {
        if let (Some((want_w, want_h)), Some(window)) = (requested.take(), gtk_window.upgrade()) {
            // Each axis by itself: a minimum may stretch only one.
            let short = |d: i32| {
                if (1..=MAX_DECORATION).contains(&d) {
                    d
                } else {
                    0
                }
            };
            let (dw, dh) = (short(want_w - w), short(want_h - h));
            if (dw, dh) != (0, 0) {
                let (default_w, default_h) = window.default_size();
                window.set_default_size(default_w + dw, default_h + dh);
            }
        }
        if let Some(shared) = weak.upgrade() {
            dispatch(
                &shared,
                Event::WindowResized {
                    window: id,
                    width: w as f32,
                    height: h as f32,
                },
            );
            // A resize can move the title band (full screen, a scale).
            chrome::sync_window_insets(&shared, id);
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
            cues,
            window: window.clone(),
            layout,
            root,
            menu: window_menu,
            chrome: window_chrome,
            controls,
            appearance,
            override_seq,
            reported: None,
            scale: 1.0,
            simulated_scale: None,
        },
    );
    // The app's menu bar is in every window, dynamic ones included.
    menu::install_bar(shared, id);
    // A full-size window reports its insets once it is laid out.
    chrome::after_layout(shared, id);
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

/// The row step (`WAVE6.md` §2.1): in a handler connected after GTK's own
/// to the frame clock's `layout` signal. A window has no frame clock
/// before it is realized, so this is after it is presented and before it
/// is painted; GTK repeats layout before painting when content changes.
fn connect_row_step(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
    let weak = Rc::downgrade(shared);
    window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else {
            return;
        };
        let weak = weak.clone();
        let after_paint = weak.clone();
        let frames = clock.downgrade();
        let pointer = hover::LookAgain::new(window);
        clock.connect_local("layout", true, move |_| {
            if let Some(shared) = weak.upgrade() {
                shared.core.run_row_step();
                // W6-I: the tables' row step, once GTK has bound the rows
                // in view.
                let frame = frames.upgrade().map_or(0, |c| c.frame_counter());
                table::step(&shared, frame);
                pointer.laid_out(&shared);
            }
            None
        });
        clock.connect_local("after-paint", true, move |_| {
            if let Some(shared) = after_paint.upgrade() {
                table::painted(&shared);
            }
            None
        });
    });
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

/// Report the environment when it differs from the last report (the
/// default before the first).
pub(crate) fn sync_environment(shared: &Rc<Shared>) {
    if shared.quit.get() || shared.suppress.get() {
        return;
    }
    let environment = shared.system_appearance.environment();
    let was = shared.environment.replace(environment);
    if was.accent != environment.accent {
        // The accent is a system colour: repaint before the report.
        refresh_palette(shared);
    }
    if was != environment {
        dispatch(shared, Event::EnvironmentChanged(environment));
    }
}

/// Most reports one [`sync_appearance`] delivers per window: a bound for
/// apps whose report handlers keep flipping the override.
const APPEARANCE_ROUNDS_PER_WINDOW: usize = 8;

/// What a table keeps of its width beside the columns may be another now
/// (`Metrics::table_inset`): the core works the open tables' columns out
/// again. Once GTK is done with the change, and no batch is being applied.
fn table_insets_changed(shared: &Rc<Shared>) {
    shared.metrics.forget_scroll_bar();
    if shared.insets_queued.replace(true) {
        return;
    }
    let weak = Rc::downgrade(shared);
    glib::idle_add_local_once(move || {
        if let Some(shared) = weak.upgrade() {
            refresh_insets(&shared);
        }
    });
}

fn refresh_insets(shared: &Rc<Shared>) {
    if shared.suppress.get() {
        // Not from the loop again: a driver being torn down stays suppressed,
        // and runs the loop until nothing is left in it.
        let later: AfterBatchFn = Box::new(refresh_insets);
        shared.after_batch.borrow_mut().push(later);
        return;
    }
    shared.insets_queued.set(false);
    shared.metrics.forget_scroll_bar();
    shared.core.set_metrics(shared.metrics.clone());
    let batch = shared.core.flush();
    apply(shared, batch);
}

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
    refresh_palette(shared);
    shared.syncing_appearance.set(false);
}

/// Make system colours paint the variant the windows render, with the
/// desktop's accent; re-apply every prop that holds one if they changed.
fn refresh_palette(shared: &Rc<Shared>) {
    let Some(effective) = effective_appearance(shared) else {
        return;
    };
    let dark = effective == Appearance::Dark;
    let accent = shared.system_appearance.accent_to_define();
    palette::set_accent(accent);
    shared.accent.apply(accent, dark);
    if palette::refresh(dark) {
        refresh_system_colors(shared);
        ring::sync(shared);
    }
}

/// Re-apply every prop that paints a system colour (the appearance
/// flipped). Not a change the app made, so nothing is reported.
fn refresh_system_colors(shared: &Rc<Shared>) {
    let ids: Vec<WidgetId> = shared
        .state
        .borrow()
        .widgets
        .iter()
        .filter(|(_, e)| !e.state.system_props.is_empty())
        .map(|(id, _)| *id)
        .collect();
    let was = shared.suppress.replace(true);
    for id in ids {
        let taken = shared.state.borrow_mut().widgets.remove(&id);
        if let Some(mut entry) = taken {
            for prop in entry.state.system_props.clone() {
                props::apply(shared, id, &mut entry, prop);
            }
            shared.state.borrow_mut().widgets.insert(id, entry);
        }
    }
    shared.suppress.set(was);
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

//! The backend entry point and the controller that applies mutation batches.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use aluminium_core::protocol::{
    Capabilities, Event, MenuItemId, Mutation, NativeMenu, StandardMenuBar, TextMeasurer, WidgetId,
    WindowActivation, WindowId,
};
use aluminium_core::{AluError, Backend, UiCore};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{sel, MainThreadMarker, Message};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSEventType,
    NSFontSetChangedNotification, NSWorkspace,
    NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
};
use objc2_foundation::{
    NSNotificationCenter, NSPoint, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};

use super::delegate::AluDelegate;
use super::dialog::DialogRequest;
use super::menu::install_main_menu;
use super::widget::{apply_prop, NativeWidget, WidgetEntry};
use super::window::{apply_window_appearance, WindowEntry};
use super::{ns_rect, violation};
use crate::measure::MacTextMeasurer;

/// The macOS (AppKit) backend.
///
/// Owns nothing until [`Backend::run`] is called; `run` takes over the main
/// thread, builds the UI through the core's mutation protocol, and drives
/// `NSApplication`'s event loop until the core emits [`Mutation::Quit`].
///
/// Quitting from the app (Cmd+Q, or closing the last window) returns from
/// `run`. When the system terminates the app instead (logout, restart, the
/// Dock's Quit), the core still closes every window and quits first, but
/// then AppKit ends the process, as it does for every Mac app, and `run`
/// does not return. Do shutdown work in close handlers, not after `run`.
pub struct MacosBackend {
    _private: (),
}

impl MacosBackend {
    /// Create the backend. Must later be `run` from the process main thread.
    pub fn new() -> Self {
        Self { _private: () }
    }

    /// The capabilities the backend declares when it starts, for a host
    /// that needs them before.
    pub fn capabilities() -> Capabilities {
        capabilities()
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

        let measurer = MacTextMeasurer::new();
        let options = LaunchOptions {
            frame_autosave: true,
            platform_metrics: true,
            test_driver: false,
            layout_measurer: Some(measurer.clone()),
        };
        let shared = Shared::launch(mtm, core, measurer, options);

        if !shared.state.borrow().quit {
            NSApplication::sharedApplication(mtm).run();
        }
        // The core contains a panic in app code (its default policy) by
        // tearing down and quitting; its message is the run's error.
        match shared.core.take_panic() {
            Some(panic) => Err(AluError::Backend(format!("panic in app code: {panic}"))),
            None => Ok(()),
        }
    }
}

/// Bring the app to the front, as its first window is shown.
///
/// Not the cooperative `activate` (macOS 14): the system declines it while
/// another app is active and has not yielded, which is exactly the case of
/// an app started from a terminal, so the app would open behind it with
/// inactive (grey) traffic lights. `activateIgnoringOtherApps:` is
/// deprecated from macOS 14 but still activates, on every supported system.
pub(super) fn activate(app: &NSApplication) {
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
}

/// Call the delegate's `aluSystemFontsChanged:` when the installed fonts
/// or the accessibility display options change.
fn observe_system_fonts(delegate: &AluDelegate) {
    // SAFETY: the selector is defined on `AluDelegate` and takes the
    // notification; the notification centres drop the observer when it
    // deallocates (macOS 10.11 and later), and the names are AppKit's
    // immutable constants.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            delegate,
            sel!(aluSystemFontsChanged:),
            Some(NSFontSetChangedNotification),
            None,
        );
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserver_selector_name_object(
                delegate,
                sel!(aluSystemFontsChanged:),
                Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                None,
            );
    }
}

/// How [`Shared::launch`] sets the app up.
pub(super) struct LaunchOptions {
    /// Save and restore the frame of each window `CreateWindow` names an
    /// `autosave` key for, in the user defaults, under that name. The test
    /// driver turns it off (names are ignored) so one test run's window
    /// positions cannot leak into the next.
    pub(super) frame_autosave: bool,
    /// Install [`MacMetrics`](super::metrics::MacMetrics), measured from
    /// real controls. Off only for conformance tests, which compare frames
    /// with the headless backend's control metrics.
    pub(super) platform_metrics: bool,
    /// Built for the test driver, which answers file panels, alerts and
    /// context menus itself (see `State::file_dialog_responses` and the
    /// others), from the first batch on: a panel the app opens while its
    /// windows are built must not block the driver's construction.
    pub(super) test_driver: bool,
    /// A clone of the layout measurer, when it is the AppKit one, so its
    /// caches can be cleared when the system fonts change.
    pub(super) layout_measurer: Option<MacTextMeasurer>,
}

/// What this backend supports beyond the base protocol.
pub(super) fn capabilities() -> Capabilities {
    let mut capabilities = Capabilities::default();
    capabilities.window_appearance_reports = true;
    capabilities.window_appearance_override = true;
    capabilities.window_chrome = true;
    capabilities.materials = true;
    capabilities.surface_corner_radius = true;
    capabilities.surface_alpha = true;
    capabilities.surface_pointer = true;
    capabilities.file_dialogs = true;
    capabilities.file_dialog_multiple = true;
    capabilities.file_dialog_directories = true;
    capabilities.alerts = true;
    capabilities.sheets = true;
    capabilities.menu_bar = true;
    capabilities.context_menus = true;
    capabilities.pointer_events = true;
    capabilities.cursors = true;
    capabilities.surface_shadow = true;
    capabilities.surface_opacity = true;
    capabilities.surface_corner_radii = true;
    capabilities.shapes = true;
    capabilities.shape_gradients = true;
    capabilities.transactions = true;
    capabilities.environment = true;
    capabilities.symbol_images = true;
    capabilities.image_tint = true;
    capabilities.system_colors = true;
    capabilities.timers = true;
    capabilities.sibling_order = true;
    capabilities.hidden = true;
    capabilities.accessibility = true;
    capabilities.accessibility_range = true;
    capabilities.accessibility_actions = true;
    capabilities.focus = true;
    capabilities.key_events = true;
    capabilities.key_equivalents = true;
    capabilities.button_roles = true;
    capabilities.surface_button_roles = true;
    // A clickable surface's `KeyEquivalent` takes its turn in document
    // order with the native buttons (see `keyboard.rs`).
    capabilities.surface_key_equivalents = true;
    capabilities.button_styles = true;
    capabilities.control_sizes = true;
    capabilities.tooltips = true;
    capabilities.text_truncation = true;
    capabilities.selectable_text = true;
    capabilities.window_scale = true;
    // `AluTextView` observes the input method's calls, so marked text is
    // reported with `composing`, and the end of a composition with
    // `discarded_text` and `cancelled` (see `text.rs`).
    capabilities.ime_composition = true;
    // WS-4 Phase E: the app-level kinds (`web_view.rs`, `log_view.rs`,
    // `status_item.rs`, `services.rs`) and quitting through the core.
    capabilities.web_view = true;
    capabilities.log_view = true;
    // W6-E: the terminal cell grid (`cell_grid.rs`).
    capabilities.cell_grid = true;
    // W6-G: `NSTableView` (`table/`).
    capabilities.tables = true;
    // W6-K3: `NSDatePicker` and `NSColorWell` (`pickers.rs`).
    capabilities.date_picker = true;
    capabilities.calendar = true;
    capabilities.calendar_limits = true;
    capabilities.color_well = true;
    capabilities.color_live = true;
    capabilities.status_items = true;
    capabilities.status_item_popover = true;
    capabilities.activation_policy = true;
    capabilities.reopen = true;
    capabilities.clipboard_write = true;
    capabilities.open_url = true;
    // W6-AN: `announce` (`services.rs`).
    capabilities.announcements = true;
    capabilities.quit_requests = true;
    // Phase D: native chrome (see `window.rs`, `toolbar.rs`, `split.rs`).
    capabilities.window_styles = true;
    capabilities.window_insets = true;
    capabilities.toolbars = true;
    capabilities.toolbar_search_control = true;
    // Wave 5 B2: `FocusWindow` (`window.rs`), named frame autosave and
    // windowless alerts (`dialog.rs`).
    capabilities.window_focus = true;
    capabilities.window_frame_autosave = true;
    capabilities.windowless_alerts = true;
    capabilities.window_activation = true;
    // Wave 5 phase 5b-5 (`window_controls.rs`).
    capabilities.window_controls = true;
    capabilities.window_placement = true;
    capabilities.alert_suppression = true;
    capabilities.web_view_failures = true;
    capabilities.web_view_keys = true;
    capabilities.web_downloads = objc2::available!(macos = 11.3);
    capabilities.web_navigation_downloads = capabilities.web_downloads;
    capabilities.standard_menu_bar = true;
    capabilities.slider_step = true;
    capabilities.split_views = true;
    capabilities.icons = true;
    capabilities.font_weights = true;
    capabilities.line_height = true;
    capabilities.surface_roles = true;
    // `Prop::Modal`: keys stay inside the topmost modal surface (see
    // `keyboard.rs`).
    capabilities.modal_surfaces = true;
    // A themed control's state reaches VoiceOver from its surface's props
    // (see `surface.rs`).
    capabilities.surface_accessibility_state = true;
    // `Prop::Borderless`: plain text fields and text areas (`text.rs`).
    capabilities.borderless_text = true;
    capabilities
}

/// Mutable backend state behind the [`Shared`] controller.
pub(super) struct State {
    pub(super) mtm: MainThreadMarker,
    /// The one delegate object receiving all AppKit callbacks. Set once
    /// before `init` and never changed. This is the delegate's only strong
    /// reference — AppKit's delegate/target properties are weak, and the
    /// delegate refers back to [`Shared`] weakly — so it drops with the
    /// controller when `run` returns.
    pub(super) delegate: Option<Retained<AluDelegate>>,
    pub(super) windows: HashMap<WindowId, WindowEntry>,
    /// NSWindow pointer -> id, for window delegate callbacks.
    pub(super) window_by_ptr: HashMap<usize, WindowId>,
    pub(super) widgets: HashMap<WidgetId, WidgetEntry>,
    /// NSControl pointer -> id, for target/action + text delegate dispatch.
    pub(super) widget_by_ptr: HashMap<usize, WidgetId>,
    /// Windows created in the current batch, shown after it is applied.
    pub(super) pending_show: Vec<WindowId>,
    /// True while a mutation batch is being applied; suppresses any event
    /// AppKit might echo for programmatic property sets.
    pub(super) applying: bool,
    pub(super) quit: bool,
    pub(super) stopped: bool,
    pub(super) timers: HashMap<u64, Retained<NSTimer>>,
    pub(super) timer_by_ptr: HashMap<usize, u64>,
    /// The test driver holds the core's timers (`hold_timers`): what they
    /// tick meanwhile is dropped.
    pub(super) timers_held: bool,
    pub(super) appearances: HashMap<WindowId, aluminium_core::Appearance>,
    pub(super) pending_appearances: HashMap<WindowId, aluminium_core::Appearance>,
    /// `ShowAlert`s and `ShowFileDialog`s not yet presented, in order
    /// (see `dialog.rs`).
    pub(super) pending_dialogs: VecDeque<super::dialog::DialogRequest>,
    /// The sheet on screen on each window.
    pub(super) sheets_up: HashMap<WindowId, super::dialog::SheetUp>,
    /// The app-modal dialog running.
    pub(super) modal_up: Option<super::dialog::ModalUp>,
    /// The alert on screen that blocks the whole app (`app_alert.rs`).
    pub(super) app_alert: Option<super::app_alert::AppAlertUp>,
    /// The blocked windows' controls, to put back what a refused action
    /// changed (`app_alert.rs`).
    pub(super) blocked_values: super::app_alert::BlockedValues,
    /// The `NonBlocking` alerts on screen (`app_alert.rs`).
    pub(super) notices: Vec<super::app_alert::Notice>,
    /// The test driver's armed answers to the next alerts (`None` outside
    /// the driver). See `MacosTestDriver::respond_to_next_alert`.
    pub(super) alert_responses: Option<VecDeque<super::dialog::AlertAnswer>>,
    /// App alerts taken down whose answer is still to be reported.
    pub(super) alert_reports: usize,
    /// The last alert and file panel presented, for the test driver.
    pub(super) last_alert: Option<Retained<objc2_app_kit::NSAlert>>,
    /// Test driver readback for verifying staging directory cleanup.
    pub(super) last_download_stage: Option<std::path::PathBuf>,
    pub(super) last_file_panel: Option<Retained<objc2_app_kit::NSSavePanel>>,
    /// Every dialog presented, in order, for the test driver: its title
    /// and whether another dialog was still up on its window (or, for an
    /// app-modal one, anywhere) as it was presented.
    pub(super) presented_dialogs: Vec<(String, bool)>,
    /// The test driver's armed answers to the next file panels, in order
    /// (`None` outside the driver).
    /// See `MacosTestDriver::respond_to_next_file_dialog`.
    pub(super) file_dialog_responses: Option<VecDeque<super::dialog::FileAnswer>>,
    /// How many app-modal dialogs' loops are running (see
    /// `stop_event_loop`).
    pub(super) modal_depth: u32,
    /// How many times the app activated itself: for a window being shown
    /// (a regular app for its launch windows, an accessory app for every batch
    /// that shows one) and for `FocusWindow`. Never with the
    /// `Prohibited` policy.
    pub(super) activations: u32,
    /// The app is launching, until its first batch (the initial windows
    /// and those `on_start` opened) is applied: only a window shown then
    /// activates a regular app.
    pub(super) launching: bool,
    /// `FocusWindow` requests of the batch being applied, in order:
    /// applied after its windows are shown.
    pub(super) window_focus_requests: Vec<WindowId>,
    /// Windows a batch created and has not shown yet. A batch applied
    /// meanwhile (a reply to a report) leaves their focus requests to it.
    pub(super) unshown: Vec<WindowId>,
    /// Built for the test driver (`LaunchOptions::test_driver`).
    pub(super) test_driver: bool,
    /// Every menu item built from a model (the app's bar and the context
    /// menu), by id and by native pointer (see `menu.rs`).
    pub(super) menu_items: HashMap<MenuItemId, super::menu::MenuItemEntry>,
    pub(super) menu_item_by_ptr: HashMap<usize, MenuItemId>,
    /// The app's menu bar model, for keyboard dispatch; `None` while the
    /// standard bar is installed.
    pub(super) menu_bar: Option<Vec<NativeMenu>>,
    /// Whether menus and items of AppKit's own are added (`menu.rs`).
    pub(super) standard_menu_bar: StandardMenuBar,
    /// The context menu waiting for its batch to finish, the one on
    /// screen, and whether its tracking loop is running (see
    /// `context_menu.rs`).
    pub(super) context_pending: Option<super::context_menu::PendingMenu>,
    pub(super) context_shown: Option<super::context_menu::ShownMenu>,
    pub(super) context_tracking: bool,
    pub(super) menu_tracking: super::menu_tracking::MenuTracking,
    /// The test driver's armed answers to the next context menus, and the
    /// last menu shown (`None` outside the driver).
    pub(super) context_menu_responses: Option<super::context_menu::MenuResponses>,
    pub(super) last_context_menu: Option<Retained<objc2_app_kit::NSMenu>>,
    /// The context menu the test driver held, as it was on screen.
    pub(super) held_context_menu: Option<super::context_menu::HeldMenu>,
    /// Each widget's outermost view pointer -> id, for hit testing.
    pub(super) widget_by_view: HashMap<usize, WidgetId>,
    /// See [`LaunchOptions::frame_autosave`].
    pub(super) frame_autosave: bool,
    /// Where the next new window's top-left corner goes, so additional
    /// windows cascade instead of stacking exactly on top of each other.
    /// `None` until the first window is placed, and again once every
    /// window has closed.
    pub(super) cascade_from: Option<NSPoint>,
    /// Events delivered to the core so far. The test driver watches it to
    /// tell an idle loop from a busy one.
    pub(super) dispatches: u64,
    /// A widget was created, destroyed or reordered in the current batch,
    /// so the key-view loops are rebuilt after it (`rebuild_key_loops`).
    pub(super) key_loop_dirty: bool,
    /// Surfaces whose field-chrome props changed while a prop was set:
    /// their editors' native frames are decided again right after
    /// (`refresh_field_chrome`).
    pub(super) field_chrome_dirty: Vec<WidgetId>,
    /// The focused widget as last reported to the core (see `focus.rs`).
    pub(super) focused: Option<WidgetId>,
    /// The key window, or the last of ours that was key.
    pub(super) focus_window: Option<WindowId>,
    /// The current batch's `Focus` requests in order, applied after it.
    pub(super) focus_requests: Vec<WidgetId>,
    /// `sync_focus` is running; a nested call only marks `focus_dirty`.
    pub(super) focus_syncing: bool,
    /// The native focus may have moved since the last sync.
    pub(super) focus_dirty: bool,
    /// `Focus` requests applied so far (see `sync_focus`).
    pub(super) focus_requests_applied: u64,
    /// How many windows are handling an event (`AluWindow::sendEvent:`).
    /// Focus changes are reported once the event is done: AppKit moves
    /// focus in several steps (Tab gives up first responder, then picks
    /// the next key view), and only where it ends counts.
    pub(super) in_event: u32,
    /// Each window's backing scale as last reported (`WindowScaleChanged`);
    /// a window starts at 1.0, which needs no report.
    pub(super) scales: HashMap<WindowId, f32>,
    /// A window's backing scale may have changed while a batch was being
    /// applied; checked after it.
    pub(super) scale_dirty: bool,
    /// A wake (see `wake.rs`) arrived while a batch was being applied; it
    /// is dispatched after the batch.
    /// The pointer capture, and the clickable surface holding a press
    /// (see `pointer.rs`).
    pub(super) pointer_capture: Option<super::pointer::Capture>,
    pub(super) pressed_surface: Option<WidgetId>,
    /// The `Transaction` in force while a batch is applied, and the
    /// batch's number (see `animation.rs`).
    pub(super) transaction: Option<super::animation::Transaction>,
    pub(super) batch: u64,
    /// The last environment reported, whether the test driver simulates
    /// it, and the observers of its changes (see `environment.rs`).
    pub(super) environment: aluminium_core::protocol::Environment,
    pub(super) environment_simulated: bool,
    pub(super) environment_observers: Option<super::environment::EnvironmentObservers>,
    pub(super) wake_pending: bool,
    /// The current batch's `ScrollToVisible` targets, scrolled to after it
    /// (`container.rs`).
    pub(super) scroll_requests: Vec<WidgetId>,
}

/// The controller: the core plus all native handles, everything on the main
/// thread. `run`'s `Rc` is the only strong handle — the delegate object
/// holds a `Weak` — so the core and all native views are released when
/// `run` returns.
pub(super) struct Shared {
    pub(super) core: UiCore,
    pub(super) state: RefCell<State>,
    /// Each window's field editor for text and number inputs, by window
    /// pointer (see `AluDelegate::field_editor_for`). Apart from `state`
    /// because AppKit asks for an editor while `state` may be borrowed.
    pub(super) field_editors: RefCell<HashMap<usize, Retained<super::text::AluTextView>>>,
    /// Whether a surface holds a `Material` until a child's composition
    /// ends (see `Shared::apply_pending_materials`).
    pub(super) materials_held: Cell<bool>,
    /// Compositions that ended in the batch being applied (`text.rs`).
    pub(super) ended_compositions: RefCell<Vec<super::text::EndedComposition>>,
    /// Set while a context click hit-tests: surfaces and shapes that do
    /// not take the pointer are not transparent then, so a press on one
    /// still finds the nearest widget with a menu (`context_menu.rs`).
    pub(super) hit_all: Cell<bool>,
    /// What the pointer hovers (`hover.rs`).
    pub(super) hovers: super::hover::Hovers,
    /// The transaction whose group is open, while a change inside one is
    /// applied (`animation.rs`).
    pub(super) animating: Cell<Option<super::animation::Transaction>>,
    /// Template for native metrics. Each scroller style gets its own
    /// snapshot sharing the same control and text measurement caches.
    pub(super) metrics: Option<super::metrics::MacMetrics>,
    /// A change delivered by a nested run loop while applying a batch.
    pub(super) scroller_style_pending: Cell<bool>,
    /// Clones of the AppKit text measurers in use (the core's layout
    /// measurer, when it is one, and the metrics' chrome probe), sharing
    /// their caches: cleared when the system fonts change.
    pub(super) text_measurers: Vec<MacTextMeasurer>,
    /// This controller's number in the waker's registry (`wake.rs`).
    pub(super) wake_key: Cell<u64>,
    /// Runs the row step before the main loop waits (`row_step.rs`).
    pub(super) row_step_observer: super::row_step::RowStepObserver,
    /// Status items, the clipboard and URL boundaries (`services.rs`).
    pub(super) services: RefCell<super::services::Services>,
    /// The native tables' row step and frame times (`table/`, W6-G).
    pub(super) tables: RefCell<super::table::Tables>,
    /// The widgets that are or were modal surfaces, and what lost the focus to one
    /// (`behind.rs`).
    pub(super) modals: RefCell<Vec<WidgetId>>,
    pub(super) modal_changes: aluminium_core::modals::ModalChanges,
    pub(super) held_key: RefCell<Option<super::keyboard::HeldKey>>,
    pub(super) set_aside: RefCell<Vec<super::behind::SetAside>>,
    /// The fields whose focus is in something shown over them (`behind.rs`).
    pub(super) lent: RefCell<Vec<super::behind::Lent>>,
    /// What had the focus is losing it to a modal surface now: what was typed
    /// or composed in it before is taken still.
    pub(super) setting_aside: Cell<bool>,
    /// The presses of the pointer's buttons, until AppKit is done with their
    /// releases.
    pub(super) presses: RefCell<Vec<super::behind::Press>>,
    /// The number of the button whose event is being handled.
    pub(super) handling: Cell<Option<super::behind::Handling>>,
    /// The widgets of the presses that were over as their window lost the
    /// keyboard, until the next press: a drag still going on shows what the
    /// app last heard.
    pub(super) forgotten: RefCell<Vec<WidgetId>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        super::wake::unregister(self.wake_key.get());
    }
}

impl Shared {
    /// Set up `NSApplication`, the controller, its delegate and the main
    /// menu, then build the UI: apply the core's initial batch, show the
    /// windows and report their appearance. Shared by [`Backend::run`] and
    /// the test driver; the caller runs the event loop.
    pub(super) fn launch(
        mtm: MainThreadMarker,
        core: UiCore,
        measurer: impl TextMeasurer + 'static,
        options: LaunchOptions,
    ) -> Rc<Self> {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

        core.set_measurer(measurer);
        core.set_capabilities(capabilities());
        let mut text_measurers: Vec<MacTextMeasurer> =
            options.layout_measurer.into_iter().collect();
        let metrics = if options.platform_metrics {
            let cache = super::metrics::MetricsCache::default();
            let probe = MacTextMeasurer::new();
            text_measurers.push(probe.clone());
            let metrics = super::metrics::MacMetrics::new(mtm, cache, probe);
            core.set_metrics(metrics.clone());
            Some(metrics)
        } else {
            let style = objc2_app_kit::NSScroller::preferredScrollerStyle(mtm);
            core.set_metrics(super::metrics::ConformanceMetrics::new(
                mtm,
                super::metrics::scroll_metrics(mtm, style),
            ));
            None
        };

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
                timers_held: false,
                appearances: HashMap::new(),
                pending_appearances: HashMap::new(),
                pending_dialogs: VecDeque::new(),
                sheets_up: HashMap::new(),
                modal_up: None,
                app_alert: None,
                blocked_values: Default::default(),
                notices: Vec::new(),
                alert_responses: options.test_driver.then(VecDeque::new),
                alert_reports: 0,
                last_alert: None,
                last_download_stage: None,
                last_file_panel: None,
                presented_dialogs: Vec::new(),
                file_dialog_responses: options.test_driver.then(VecDeque::new),
                modal_depth: 0,
                test_driver: options.test_driver,
                activations: 0,
                launching: true,
                window_focus_requests: Vec::new(),
                unshown: Vec::new(),
                menu_items: HashMap::new(),
                menu_item_by_ptr: HashMap::new(),
                menu_bar: None,
                standard_menu_bar: StandardMenuBar::Auto,
                context_pending: None,
                context_shown: None,
                context_tracking: false,
                menu_tracking: Default::default(),
                context_menu_responses: options.test_driver.then(VecDeque::new),
                last_context_menu: None,
                held_context_menu: None,
                widget_by_view: HashMap::new(),
                frame_autosave: options.frame_autosave,
                cascade_from: None,
                dispatches: 0,
                key_loop_dirty: false,
                field_chrome_dirty: Vec::new(),
                focused: None,
                focus_window: None,
                focus_requests: Vec::new(),
                focus_syncing: false,
                focus_dirty: false,
                focus_requests_applied: 0,
                in_event: 0,
                scales: HashMap::new(),
                scale_dirty: false,
                wake_pending: false,
                pointer_capture: None,
                pressed_surface: None,
                transaction: None,
                batch: 0,
                environment: aluminium_core::protocol::Environment::default(),
                environment_simulated: false,
                environment_observers: None,
                scroll_requests: Vec::new(),
            }),
            field_editors: RefCell::new(HashMap::new()),
            materials_held: Cell::new(false),
            ended_compositions: RefCell::default(),
            hit_all: Cell::new(false),
            hovers: Default::default(),
            animating: Cell::new(None),
            metrics,
            text_measurers,
            scroller_style_pending: Cell::new(false),
            wake_key: Cell::new(0),
            row_step_observer: Default::default(),
            services: RefCell::new(super::services::Services::new(options.test_driver)),
            tables: RefCell::default(),
            modals: RefCell::default(),
            modal_changes: Default::default(),
            held_key: RefCell::default(),
            set_aside: RefCell::default(),
            lent: RefCell::default(),
            setting_aside: Cell::new(false),
            presses: RefCell::default(),
            handling: Cell::new(None),
            forgotten: RefCell::default(),
        });
        shared
            .core
            .set_native_geometry(super::container::MacGeometry(Rc::downgrade(&shared)));
        let delegate = AluDelegate::new(mtm, Rc::downgrade(&shared));
        shared.state.borrow_mut().delegate = Some(delegate.clone());
        // Route `terminate:` (Dock Quit, logout, quit Apple events) through
        // `applicationShouldTerminate:` so the core stays in charge. The
        // application delegate property is weak; `State.delegate` owns it.
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

        install_main_menu(mtm, &app, &delegate);
        // Before `init`, so work posted while the windows are built is
        // drained once the loop runs.
        super::wake::install_waker(&shared);
        super::row_step::observe_run_loop(&shared);
        if shared.metrics.is_some() || !shared.text_measurers.is_empty() {
            observe_system_fonts(&delegate);
            super::menu_tracking::observe(&delegate);
            super::app_alert::observe_active(&delegate);
        }

        let batch = shared.core.init();
        shared.apply(batch);
        shared.start_environment();

        shared.report_all_appearances();
        shared.state.borrow_mut().launching = false;
        shared
    }

    /// Translate one user interaction into a core event and apply the
    /// resulting batch. Never re-entered: AppKit delivers callbacks one at a
    /// time on the main thread, and `applying` filters programmatic echoes.
    pub(super) fn dispatch(self: &Rc<Self>, event: Event) {
        if self.state.borrow().applying || self.refuses(&event) {
            return;
        }
        self.state.borrow_mut().dispatches += 1;
        if let Event::WindowResized {
            window,
            width,
            height,
        } = event
        {
            self.note_content_size(window, (width, height));
        }
        let batch = self.core.handle_event(event);
        self.apply(batch);
    }

    /// Apply a mutation batch in order, then perform deferred work: show
    /// newly created windows and stop the event loop on `Quit`.
    pub(super) fn apply(self: &Rc<Self>, batch: Vec<Mutation>) {
        {
            let mut st = self.state.borrow_mut();
            st.applying = true;
            st.batch += 1;
            st.transaction = None;
        }
        for mutation in batch {
            self.apply_mutation(mutation);
        }
        self.dismiss_obsolete_sheets();
        let (pending, mut focus_requests, appearances, quit, mtm) = {
            let mut st = self.state.borrow_mut();
            st.applying = false;
            st.transaction = None;
            let pending = std::mem::take(&mut st.pending_show);
            st.unshown.extend(&pending);
            (
                pending,
                std::mem::take(&mut st.window_focus_requests),
                std::mem::take(&mut st.pending_appearances),
                st.quit,
                st.mtm,
            )
        };
        // Before the app is told anything.
        self.note_modals();
        self.mark_covered_presses();
        // First of all: until the core hears it, it holds the app's writes.
        self.settle_ended_compositions();
        // The row step (WAVE6.md §2.1): after the batch's layout, before
        // new windows show.
        self.core.run_row_step();
        // The native tables' rounds (`table/`, W6-G): before new windows
        // show, so a first mount shows rows, not placeholders.
        if !quit {
            self.tables_step();
        }
        // A cell grid's snapshot request and pastes, from the outer
        // dispatcher (WAVE6.md §2.4).
        self.cell_grid_requests();
        self.check_pointer();
        self.check_hovers();
        self.present_context_menus();
        // A removed or blurred composing child releases its parent's
        // held material.
        self.apply_pending_materials();
        // Before the windows show, so a sidebar layout is in the first
        // paint.
        self.refresh_sidebar_hosts();
        if std::mem::take(&mut self.state.borrow_mut().key_loop_dirty) {
            self.rebuild_key_loops();
        }
        // The toolbar can take the focus again before it is given back, and
        // is disabled once it is set aside.
        self.sync_toolbars_behind(false);
        self.finish_focus();
        self.forget_lent();
        self.sync_toolbars_behind(true);
        for (window, appearance) in appearances {
            self.report_appearance(window, appearance);
        }
        let shown_any = !pending.is_empty();
        if shown_any {
            self.activate_for_shown_windows(&pending);
        }
        for id in pending {
            let shown = {
                let mut st = self.state.borrow_mut();
                st.unshown.retain(|w| *w != id);
                st.windows
                    .get(&id)
                    .map(|entry| (entry.window.clone(), entry.requested, entry.placement))
            };
            let Some((window, requested, placement)) = shown else {
                continue; // window closed within its creation batch
            };
            match placement {
                aluminium_core::protocol::WindowPlacement::StatusItem { id: item } => {
                    self.place_status_popover(mtm, &window, item);
                    self.status_popover_showing(id);
                }
                placement => super::window_controls::place(mtm, &window, placement),
            }
            // AppKit focuses the window's first key view as it first
            // becomes key. A window opens with nothing focused (unless a
            // `Focus` request already focused something), so put first
            // responder back on the window, unreported.
            let unfocused = window
                .firstResponder()
                .is_none_or(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), &*window));
            self.state.borrow_mut().focus_syncing = true;
            window.makeKeyAndOrderFront(None);
            if unfocused {
                window.makeFirstResponder(None);
            }
            self.keep_alert_key();
            {
                let mut st = self.state.borrow_mut();
                st.focus_syncing = false;
                st.focus_dirty = false;
            }
            self.sync_focus();
            // Contract: report the actual content size if the OS granted a
            // different one (e.g. clamped by the minimum content size).
            let actual = super::window::content_size(&window);
            let (w, h) = (actual.width as f32, actual.height as f32);
            if (w - requested.0).abs() > 0.5 || (h - requested.1).abs() > 0.5 {
                self.dispatch(Event::WindowResized {
                    window: id,
                    width: w,
                    height: h,
                });
            }
        }
        // With those a nested batch left to this one.
        focus_requests.append(&mut self.state.borrow_mut().window_focus_requests);
        self.apply_window_focus_requests(focus_requests);
        if shown_any || std::mem::take(&mut self.state.borrow_mut().scale_dirty) {
            self.report_scales();
        }
        self.scroll_queued_to_visible();
        self.report_restored_splits();
        self.refresh_toolbar_tracking();
        self.report_chrome();
        self.remember_control_values();
        self.block_title_buttons();
        if !self.run_dialogs() {
            if self.scroller_style_pending.replace(false) {
                self.follow_scroller_style();
            }
            self.finish_wake();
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
    /// Activate the app as it shows windows. Launched from a terminal (or
    /// `cargo run`), a regular app would otherwise open behind it,
    /// inactive: it activates for the windows of its launch. A window it
    /// opens later, maybe from background work, does not take the user
    /// from the app they are in: `FocusWindow` does that. An accessory
    /// (menu-bar) app opens windows on the user's request, from its status
    /// menu, which does not activate it: it activates for every batch that
    /// shows a window, or the window would land behind the active app. That
    /// is `WindowActivation::Auto`; a window can ask for either itself. A
    /// `Prohibited` (background) app never is activated.
    fn activate_for_shown_windows(&self, shown: &[WindowId]) {
        let app = NSApplication::sharedApplication(self.state.borrow().mtm);
        let policy = app.activationPolicy();
        let activate_now = {
            let st = self.state.borrow();
            let auto = policy == NSApplicationActivationPolicy::Accessory
                || (policy == NSApplicationActivationPolicy::Regular && st.launching);
            policy != NSApplicationActivationPolicy::Prohibited
                && shown
                    .iter()
                    .filter_map(|id| st.windows.get(id))
                    .any(|entry| match entry.activation {
                        WindowActivation::Always => true,
                        WindowActivation::Never => false,
                        _ => auto,
                    })
        };
        if activate_now {
            self.state.borrow_mut().activations += 1;
            activate(&app);
        }
    }

    /// `FocusWindow`, after the batch's windows are shown: restore the
    /// window if it is minimised, activate the app (not a `Prohibited`
    /// one, whose window is only ordered front) and make the window key.
    fn apply_window_focus_requests(&self, requests: Vec<WindowId>) {
        let mtm = self.state.borrow().mtm;
        for id in requests {
            {
                let mut st = self.state.borrow_mut();
                if st.unshown.contains(&id) {
                    st.window_focus_requests.push(id);
                    continue;
                }
            }
            let Some(window) = self.native_window(id) else {
                continue; // closed in the same batch
            };
            let app = NSApplication::sharedApplication(mtm);
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
            if app.activationPolicy() == NSApplicationActivationPolicy::Prohibited {
                window.orderFront(None);
                continue;
            }
            self.state.borrow_mut().activations += 1;
            activate(&app);
            window.makeKeyAndOrderFront(None);
        }
        self.keep_alert_key();
    }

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
                style,
                subtitle,
                autosave,
                activation,
                controls,
                placement,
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
                style,
                &subtitle,
                &autosave,
                activation,
                controls,
                placement,
            ),
            Mutation::FocusWindow { window } => {
                let known = self.state.borrow().windows.contains_key(&window);
                if known {
                    self.state.borrow_mut().window_focus_requests.push(window);
                } else {
                    violation(format_args!("FocusWindow for unknown {window:?}"));
                }
            }
            Mutation::SetWindowSubtitle { window, subtitle } => {
                self.set_window_subtitle(window, &subtitle)
            }
            Mutation::SetToolbar {
                window, toolbar, ..
            } => self.set_toolbar(window, toolbar),
            Mutation::SetToolbarItemState {
                window,
                item,
                enabled,
                checked,
                ..
            } => self.set_toolbar_item_state(window, item, enabled, checked),
            Mutation::SetToolbarSearchText { window, item, text } => {
                self.set_toolbar_search_text(window, item, &text)
            }
            Mutation::FocusToolbarItem { window, item } => self.focus_toolbar_item(window, item),
            Mutation::ScrollToVisible { id } => self.queue_scroll_to_visible(id),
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
                before,
                ..
            } => self.create_widget(id, kind, parent, props, before),
            Mutation::Reorder { id, before } => self.reorder_widget(id, before),
            Mutation::Transaction { duration_ms, curve } => {
                self.set_transaction(duration_ms, curve)
            }
            Mutation::SetProp { id, prop } => {
                // The entry is taken out of the map while the prop lands: a
                // re-entrant callback looking the widget up mid-set finds
                // nothing and returns.
                let entry = self.state.borrow_mut().widgets.remove(&id);
                match entry {
                    Some(mut entry) => {
                        match prop {
                            // Hold it while the user's edit is mid-call
                            // (see `text::in_input_call`), or ended in this
                            // batch and is not reported yet.
                            aluminium_core::protocol::Prop::Text(text)
                                if super::text::in_input_call(id)
                                    || self.composition_ended_in_batch(id) =>
                            {
                                entry.deferred_text = Some(text);
                            }
                            prop => {
                                // Whether a surface stops or starts being
                                // field chrome around its editors.
                                let chrome = matches!(entry.widget, NativeWidget::Surface(_))
                                    && matches!(
                                        prop,
                                        aluminium_core::protocol::Prop::Background(_)
                                            | aluminium_core::protocol::Prop::BorderColor(_)
                                            | aluminium_core::protocol::Prop::SurfaceRole(_)
                                            | aluminium_core::protocol::Prop::AccessibilityRole(_)
                                    );
                                if chrome {
                                    self.state.borrow_mut().field_chrome_dirty.push(id);
                                }
                                // A radio group's rows are rebuilt: new
                                // key views.
                                let rebuilds = matches!(
                                    (&prop, &entry.widget),
                                    (
                                        aluminium_core::protocol::Prop::Items(_),
                                        NativeWidget::RadioGroup { .. }
                                    )
                                );
                                if matches!(prop, aluminium_core::protocol::Prop::Modal(true)) {
                                    self.may_be_modal(id);
                                }
                                let animate = super::animation::animates(&prop);
                                self.animated(animate, || apply_prop(&mut entry, prop));
                                if rebuilds {
                                    self.state.borrow_mut().key_loop_dirty = true;
                                }
                            }
                        }
                        self.state.borrow_mut().widgets.insert(id, entry);
                        let dirty = std::mem::take(&mut self.state.borrow_mut().field_chrome_dirty);
                        for surface in dirty {
                            self.refresh_field_chrome(surface);
                        }
                    }
                    None => violation(format_args!("SetProp for unknown widget {id}")),
                }
            }
            Mutation::SetFrame { id, frame } => {
                let slot = ns_rect(frame);
                let view = {
                    let st = self.state.borrow();
                    st.widgets.get(&id).map(|entry| {
                        let rect = match &entry.widget {
                            NativeWidget::DatePicker(picker) => picker.frame_in(slot),
                            _ => slot,
                        };
                        let is_switch = if let NativeWidget::Switch(switch) = &entry.widget {
                            switch.slot.set(Some(slot));
                            true
                        } else {
                            false
                        };
                        (entry.view().retain(), is_switch, rect)
                    })
                };
                match view {
                    Some((view, is_switch, mut rect)) => {
                        // Surface tracking areas need no per-frame rebuild:
                        // they are created with `InVisibleRect`, which
                        // follows the view's geometry automatically.
                        if is_switch {
                            // NSSwitch draws distorted when stretched: keep
                            // the control at its natural fitting size and
                            // center it in the core's frame instead.
                            rect = super::button::centered_natural(&view, rect);
                        }
                        let animate = self.frame_animates(id);
                        self.animated(animate, || {
                            view.setFrame(rect);
                            // Composite widgets place their internal
                            // children per frame (mechanical placement, not
                            // layout).
                            self.place_children(id);
                        });
                        self.log_frame_changed(id);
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
            Mutation::Quit => {
                // A contained panic emits only Quit. Downloads awaiting
                // headers aren't yet known to the core either.
                let ids: Vec<_> = {
                    let mut st = self.state.borrow_mut();
                    st.quit = true;
                    st.widgets
                        .iter()
                        .filter_map(|(&id, entry)| {
                            matches!(entry.widget, NativeWidget::WebView(_)).then_some(id)
                        })
                        .collect()
                };
                for id in ids {
                    aluminium_apple_web::cancel_all_downloads(&**self, id);
                }
            }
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
            } => self.queue_dialog(DialogRequest::File {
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
            } => self.queue_dialog(DialogRequest::Alert {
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
                ..
            } => self.queue_dialog(DialogRequest::Alert {
                id,
                window: None,
                style,
                title,
                message,
                buttons,
                behavior,
                suppression,
            }),
            Mutation::Focus { id } => {
                let mut st = self.state.borrow_mut();
                if st.widgets.contains_key(&id) {
                    st.focus_requests.push(id);
                } else {
                    drop(st);
                    violation(format_args!("Focus for unknown widget {id}"));
                }
            }
            update @ (Mutation::SetMenuBar { .. }
            | Mutation::SetStatusItem { .. }
            | Mutation::SetMenuItemState { .. }) => self.update_menus(update),
            Mutation::ShowContextMenu {
                id,
                menu,
                x,
                y,
                opening,
                ..
            } => self.show_context_menu(id, &menu, x, y, opening),
            Mutation::CloseContextMenu { id, opening, .. } => self.close_context_menu(id, opening),
            mutation @ (Mutation::SetClipboardText { .. }
            | Mutation::OpenUrl { .. }
            | Mutation::Announce { .. }
            | Mutation::SetActivationPolicy { .. }
            | Mutation::AppendText { .. }
            | Mutation::DecideNavigation { .. }
            | Mutation::DownloadNavigation { .. }
            | Mutation::AnswerWebDownload { .. }
            | Mutation::CancelWebDownload { .. }
            | Mutation::PostWebMessage { .. }
            | Mutation::ReloadWebView { .. }) => self.apply_service_mutation(mutation),
            cells @ (Mutation::UpdateCells { .. } | Mutation::PasteCells { .. }) => {
                self.apply_cells_mutation(&cells);
            }
            rows @ (Mutation::EditRows { .. }
            | Mutation::PutRows { .. }
            | Mutation::ReleaseRows { .. }
            | Mutation::ForgetRowHeights { .. }
            | Mutation::SelectRows { .. }
            | Mutation::ScrollToRow { .. }
            | Mutation::RowLocated { .. }) => self.apply_table_mutation(&rows),
            Mutation::SetStandardMenuBar { bar } => {
                self.state.borrow_mut().standard_menu_bar = bar;
                self.set_menu_bar(None);
            }
            other => aluminium_core::unhandled!("appkit", "Mutation", &other),
        }
    }

    fn start_timer(self: &Rc<Self>, id: u64, ms: u64) {
        self.stop_timer(id);
        let delegate = self.state.borrow().delegate.clone();
        let Some(delegate) = delegate else { return };
        // SAFETY: `aluTimer:` is a standard one-argument action on the
        // retained delegate.
        let interval = ms as f64 / 1000.0;
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                interval,
                delegate.as_ref(),
                sel!(aluTimer:),
                None,
                true,
            )
        };
        // Schedule in the common modes, not just the default one: AppKit
        // runs the loop in the event-tracking mode during live resize and
        // menu tracking, and in the modal-panel mode under open and save
        // panels, and a default-mode timer stops ticking in both. The main
        // run loop is this backend's only thread.
        // SAFETY: `NSRunLoopCommonModes` is an immutable NSString constant
        // exported by Foundation, and the timer is unscheduled, so adding it
        // to the main run loop is the documented way to schedule it.
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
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

    pub(super) fn stop_all_timers(&self) {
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

    /// Exit `NSApplication::run` cleanly: `stop:` takes effect only after an
    /// event is processed, so post a no-op event to wake the loop.
    /// Stop the innermost running loop. Inside a file panel's modal loop
    /// that is the panel's: `stopped` stays unset, and `run_dialogs` stops the
    /// outer loop once the panel returns. Latching it here would swallow
    /// that second stop and leave `run` idling with no windows.
    pub(super) fn stop_event_loop(self: &Rc<Self>, mtm: MainThreadMarker) {
        {
            let mut st = self.state.borrow_mut();
            if st.stopped {
                return;
            }
            st.stopped = st.modal_depth == 0;
        }
        self.close_panels_silently();
        // A menu's tracking loop does not notice that the app stopped.
        self.cancel_menus(|_| true);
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

//! Headless backend: applies the mutation protocol to an in-memory widget
//! tree. Two uses:
//!
//! * [`HeadlessUi`] — a test driver. Build an [`App`], simulate clicks,
//!   typing, toggles, and resizes, and assert on the resulting widgets.
//!   It also *validates the protocol contract* (frames after creates,
//!   leaf-first destroys, no unknown ids), so core bugs fail loudly in
//!   tests before they ever reach a native backend.
//! * [`HeadlessBackend`] — a [`Backend`] impl that initializes the UI and
//!   exits. Used by `alu run --headless` as a cross-platform smoke test.

use crate::app::App;
use crate::backend::Backend;
use crate::error::AluError;
use crate::inspect::{NativeAction, WidgetSnapshot};
use crate::protocol::{
    AccessibilityRole, AlertBehavior, AlertButton, AlertPresentation, AlertStyle, AlertSuppression,
    AnimationCurve, Appearance, ButtonRole, ButtonStyle, Capabilities, ControlSize, CornerRadii,
    CursorKind, Environment, Event, FileDialogKind, FileDialogOptions, FileDialogResult,
    FontFamily, HeuristicMeasurer, ImageFit, Key, Material, MenuItemId, MenuRole, Modifiers,
    Mutation, NativeGeometry, NativeMenu, NativeMenuEntry, NativeMenuItem, NativeParent,
    PointerButton, PointerEvent, PointerMask, PointerPhase, Prop, Rect, Rgba, Shadow, ShapePath,
    Shortcut, Stroke, TextAlign, TextEdit, TextMeasurer, Truncation, WidgetId, WidgetKind,
    WindowActivation, WindowAppearance, WindowBackground, WindowControls, WindowId,
    WindowPlacement,
};
use crate::protocol::{NativeToolbar, WindowInsets, WindowStyle};
use crate::runtime::{PanicPolicy, UiCore};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

mod cells;
mod chrome;
mod downloads;
pub use downloads::DownloadStart;
pub(crate) mod detached;
mod table;
pub use cells::{HeadlessGrid, Wave6Props};
pub use chrome::{never_resolves, AppChrome, WebMessages, WidgetChrome, HEADLESS_TITLEBAR_INSETS};
#[doc(hidden)]
pub use detached::rust_views_ignore_an_ops_client;
pub use table::{HeadlessTable, RowStepReport, ROW_STEP_ROUNDS};

/// In-memory stand-in for a native widget.
#[derive(Debug)]
pub struct FakeWidget {
    pub kind: WidgetKind,
    pub parent: NativeParent,
    pub frame: Rect,
    pub has_frame: bool,
    pub text: String,
    pub placeholder: String,
    pub checked: bool,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub enabled: bool,
    pub font_size: Option<f32>,
    pub bold: bool,
    pub wrap: bool,
    pub align: TextAlign,
    /// Effective text colour; `None` is the platform default.
    pub text_color: Option<Rgba>,
    pub scroll_content: Option<(f32, f32)>,
    pub source: String,
    pub symbol: Option<String>,
    pub image_tint: Option<Rgba>,
    pub fit: ImageFit,
    pub indeterminate: bool,
    pub items: Vec<String>,
    pub selected: usize,
    pub step: f64,
    pub background: Option<Rgba>,
    pub border_color: Option<Rgba>,
    pub border_width: f32,
    pub corner_radius: f32,
    pub material: Option<Material>,
    pub font_family: FontFamily,
    /// `Prop::Figures`: proportional or tabular digits.
    pub figures: crate::protocol::Figures,
    /// `Prop::Clickable` (a surface with a click handler).
    pub clickable: bool,
    /// `Prop::Hidden` as applied to this widget. A widget is also hidden
    /// when a native ancestor is; see [`HeadlessUi::is_hidden`].
    pub hidden: bool,
    pub a11y_label: Option<String>,
    pub a11y_help: Option<String>,
    /// `Prop::AccessibilityRole`; `None` keeps the kind's implicit role.
    pub a11y_role: Option<AccessibilityRole>,
    pub a11y_hidden: bool,
    pub a11y_identifier: Option<String>,
    pub focusable: bool,
    pub key_equivalent: Option<Shortcut>,
    pub button_role: ButtonRole,
    pub button_style: ButtonStyle,
    pub control_size: ControlSize,
    pub tooltip: Option<String>,
    /// `0` means no limit.
    pub line_limit: u32,
    pub truncation: Truncation,
    pub selectable: bool,
    /// The user is composing with an input method (marked text exists).
    pub composing: bool,
    /// The characters selected in a text input, empty at the caret
    /// ([`HeadlessUi::select_text`]). Typing, composing and a programmatic
    /// `Text` put the caret at the end.
    pub text_selection: std::ops::Range<usize>,
    /// The latest programmatic `Text` that arrived while composing (the
    /// marked-text guard). It is discarded when the composition ends, and
    /// the ending edit reports `discarded_text`, so the core answers with
    /// the text it wants.
    pub deferred_text: Option<String>,
    /// `Prop::ContextMenu`: the user can ask for a context menu on it.
    pub context_menu: bool,
    /// `Prop::PointerEvents`.
    pub pointer_events: PointerMask,
    pub cursor: CursorKind,
    /// The effective shadow, its colour resolved to `ColorValue::Rgba`.
    pub shadow: Option<Shadow>,
    pub opacity: f32,
    /// The effective per-corner radii: the last `CornerRadii`, or a
    /// `CornerRadius` applied to all four corners.
    pub corner_radii: CornerRadii,
    /// A shape's path, validated on application.
    pub path: Option<ShapePath>,
    /// A shape's effective fill colour.
    pub fill: Option<Rgba>,
    /// A shape's stroke, its colour resolved to `ColorValue::Rgba`.
    pub stroke: Option<Stroke>,
    /// Creation order, for stable iteration in assertions.
    pub order: u64,
    /// Weight, line height, icon, surface role, split panes, web view and
    /// log view state (WS-1 Phase D).
    pub chrome: WidgetChrome,
    /// A date picker's, colour well's, gradient's or accessible range's
    /// props (wave 6).
    pub wave6: Wave6Props,
}

impl FakeWidget {
    /// The caret behind `text`, or where it is if that is the text already.
    fn end_of_text(&self, text: &str) -> std::ops::Range<usize> {
        if self.text == text {
            return self.text_selection.clone();
        }
        let end = text.chars().count();
        end..end
    }

    fn new(kind: WidgetKind, parent: NativeParent, order: u64) -> Self {
        FakeWidget {
            kind,
            parent,
            frame: Rect::default(),
            has_frame: false,
            text: String::new(),
            placeholder: String::new(),
            checked: false,
            value: 0.0,
            min: 0.0,
            max: 1.0,
            enabled: true,
            font_size: None,
            bold: false,
            wrap: false,
            align: TextAlign::Start,
            text_color: None,
            scroll_content: None,
            source: String::new(),
            symbol: None,
            image_tint: None,
            fit: ImageFit::Contain,
            indeterminate: false,
            items: Vec::new(),
            selected: 0,
            // A slider has steps only once told of them.
            step: match kind {
                WidgetKind::Slider => 0.0,
                _ => 1.0,
            },
            background: None,
            border_color: None,
            border_width: 0.0,
            corner_radius: 0.0,
            material: None,
            font_family: FontFamily::System,
            figures: crate::protocol::Figures::Proportional,
            clickable: false,
            hidden: false,
            a11y_label: None,
            a11y_help: None,
            a11y_role: None,
            a11y_hidden: false,
            a11y_identifier: None,
            focusable: false,
            key_equivalent: None,
            button_role: ButtonRole::Normal,
            button_style: ButtonStyle::Bordered,
            control_size: ControlSize::Regular,
            tooltip: None,
            line_limit: 0,
            truncation: Truncation::None,
            selectable: false,
            composing: false,
            text_selection: 0..0,
            deferred_text: None,
            context_menu: false,
            pointer_events: PointerMask::NONE,
            cursor: CursorKind::Default,
            shadow: None,
            opacity: 1.0,
            corner_radii: CornerRadii::default(),
            path: None,
            fill: None,
            stroke: None,
            order,
            chrome: WidgetChrome::default(),
            wave6: Wave6Props::default(),
        }
    }

    /// The accessibility role: the explicit `AccessibilityRole` of a surface
    /// or image, else the kind's implicit role. A clickable surface with no explicit role is a button.
    pub fn role(&self) -> AccessibilityRole {
        match self.a11y_role {
            Some(role) if matches!(self.kind, WidgetKind::Surface | WidgetKind::Image) => role,
            _ if self.kind == WidgetKind::Surface && self.clickable => AccessibilityRole::Button,
            _ => self.kind.accessibility_role(),
        }
    }

    /// The accessible name: the `AccessibilityLabel`, else the visible text
    /// of a label, button or checkbox.
    pub fn accessible_name(&self) -> Option<&str> {
        match &self.a11y_label {
            Some(label) => Some(label),
            None if matches!(
                self.kind,
                WidgetKind::Label | WidgetKind::Button | WidgetKind::Checkbox
            ) && !self.text.is_empty() =>
            {
                Some(&self.text)
            }
            None => None,
        }
    }

    /// The kind whose value attributes this widget reports: its own, or
    /// for a surface with a control's role, that control's kind (a themed
    /// control carries its value in the same props as its native twin:
    /// `Checked`, `Value` and `Range`, `Indeterminate`, `Items` and
    /// `Selected`).
    pub fn value_kind(&self) -> WidgetKind {
        if self.kind != WidgetKind::Surface {
            return self.kind;
        }
        match self.a11y_role {
            Some(AccessibilityRole::Checkbox) => WidgetKind::Checkbox,
            Some(AccessibilityRole::Switch) => WidgetKind::Switch,
            Some(AccessibilityRole::Slider) => WidgetKind::Slider,
            Some(AccessibilityRole::SpinButton) => WidgetKind::NumberInput,
            Some(AccessibilityRole::ProgressIndicator) => WidgetKind::ProgressBar,
            Some(AccessibilityRole::PopUpButton) => WidgetKind::Select,
            Some(AccessibilityRole::RadioGroup) => WidgetKind::RadioGroup,
            _ => WidgetKind::Surface,
        }
    }

    /// Whether this is a presentational surface: an explicit
    /// [`AccessibilityRole::Group`] with no accessibility metadata (name,
    /// value, help or test identifier) and nothing the user can do with it (not
    /// clickable, focusable, reporting pointer events or offering an
    /// accessible action). Assistive technology skips it and sees its content in its place.
    pub fn is_presentational(&self) -> bool {
        self.kind == WidgetKind::Surface
            && self.a11y_role == Some(AccessibilityRole::Group)
            && self.a11y_label.is_none()
            && self.a11y_help.is_none()
            && self.a11y_identifier.is_none()
            && self.text.is_empty()
            && !self.clickable
            && !self.focusable
            && self.pointer_events.is_empty()
            && self.wave6.actions.is_empty()
    }

    /// Whether the user operates this widget: an interactive role, or a
    /// clickable or focusable surface.
    pub fn is_interactive(&self) -> bool {
        self.role().is_interactive() || self.clickable || self.focusable
    }

    /// Whether this widget can take keyboard focus (ignoring visibility).
    fn can_focus(&self) -> bool {
        match self.kind {
            WidgetKind::Surface => self.focusable,
            WidgetKind::Button
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::Checkbox
            | WidgetKind::Slider
            | WidgetKind::Select
            | WidgetKind::Switch
            | WidgetKind::RadioGroup
            | WidgetKind::NumberInput
            // Wave 6: each takes keyboard focus natively.
            | WidgetKind::Table
            | WidgetKind::DatePicker
            | WidgetKind::ColorWell
            | WidgetKind::CellGrid => self.enabled,
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PendingFileDialog {
    pub window: WindowId,
    pub kind: FileDialogKind,
    pub options: FileDialogOptions,
}

/// An alert the core asked for and the test has not completed yet.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PendingAlert {
    /// `None` for an alert with no window (`ShowAppAlert`).
    pub window: Option<WindowId>,
    pub style: AlertStyle,
    pub title: String,
    pub message: String,
    pub buttons: Vec<AlertButton>,
    pub behavior: AlertBehavior,
    /// How it is drawn: `Native` or `InWindow`. It changes nothing else.
    pub presentation: AlertPresentation,
    /// Its "Don't ask again" checkbox as it is now
    /// ([`HeadlessUi::toggle_alert_suppression`]).
    pub suppression: Option<AlertSuppression>,
}

impl PendingAlert {
    /// Whether it keeps the user from anything once it is on screen.
    fn blocks(&self) -> bool {
        self.behavior != AlertBehavior::NonBlocking
    }

    /// Whether it blocks every window of the app once it is on screen.
    fn blocks_app(&self) -> bool {
        self.blocks() && (self.window.is_none() || self.behavior == AlertBehavior::BlockApp)
    }
}

/// The context menu on screen.
#[derive(Clone, PartialEq, Debug)]
pub struct ShownContextMenu {
    pub widget: WidgetId,
    pub menu: NativeMenu,
    pub x: f32,
    pub y: f32,
    /// The core's id for this opening.
    pub opening: u64,
}

/// What an animated change changed.
#[derive(Clone, PartialEq, Debug)]
pub enum AnimatedValue {
    /// A `SetFrame`, from the widget's previous frame.
    Frame { from: Rect, to: Rect },
    /// An animatable prop (`Opacity`, colours, radii, `Shadow`, `Fill`,
    /// `Stroke`, ...).
    Prop(Prop),
}

/// A change the headless backend applied inside a `Transaction`: a native
/// backend would animate it over `duration_ms` along `curve`.
#[derive(Clone, PartialEq, Debug)]
pub struct AnimatedChange {
    pub id: WidgetId,
    pub value: AnimatedValue,
    pub duration_ms: u32,
    pub curve: AnimationCurve,
}

/// The pointer capture: the widget that got a `Down` with
/// [`PointerMask::PRESS`] keeps every pointer event until the `Up` of the
/// same button.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Capture {
    widget: WidgetId,
    button: PointerButton,
    click_count: u32,
    /// The last position reported, relative to the widget.
    last: (f32, f32),
    /// It ended, and is still to be told.
    over: bool,
}

#[derive(Debug)]
pub struct FakeWindow {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub open: bool,
    pub titlebar_transparent: bool,
    /// As created, except that a `Solid` colour holds the effective
    /// `ColorValue::Rgba` (system colours resolved like widget colours).
    pub background: WindowBackground,
    pub movable_by_background: bool,
    pub appearance: WindowAppearance,
    pub effective_appearance: Appearance,
    /// Backing scale factor, as last reported with `WindowScaleChanged`.
    pub scale: f32,
    pub style: WindowStyle,
    pub subtitle: String,
    /// The frame autosave name `CreateWindow` gave it; empty for none.
    pub autosave: String,
    /// The activation override `CreateWindow` gave it.
    pub activation: WindowActivation,
    /// What the user may do to it, as `CreateWindow` said.
    pub controls: WindowControls,
    /// Where `CreateWindow` asked for it.
    pub placement: WindowPlacement,
    /// Minimised by the user ([`HeadlessUi::minimize`]).
    pub minimized: bool,
    /// Zoomed by the user ([`HeadlessUi::zoom`]).
    pub zoomed: bool,
    /// The insets last reported with `WindowInsetsChanged`.
    pub insets: WindowInsets,
    /// The toolbar as last set.
    pub toolbar: Option<NativeToolbar>,
    /// The text of each search field of the toolbar, as typed
    /// ([`HeadlessUi::search_toolbar`]) or written
    /// (`SetToolbarSearchText`); a new toolbar starts them empty.
    pub toolbar_search_text: HashMap<crate::protocol::ToolbarItemId, String>,
    /// The toolbar search field with keyboard focus (`FocusToolbarItem`),
    /// until a widget takes focus or the toolbar is replaced.
    pub focused_toolbar_item: Option<crate::protocol::ToolbarItemId>,
    /// How many `SetToolbarSearchText` the window has had, so tests can
    /// tell an echo of the user's own typing.
    pub toolbar_search_writes: usize,
    /// How many `SetWindowBackground`s the window received.
    pub background_updates: usize,
}

/// A call to make inside a batch ([`HeadlessUi::during_next_batch`]).
type BatchCall = Box<dyn FnOnce(&mut HeadlessUi)>;

/// Test driver: owns a [`UiCore`] plus the fake native tree.
pub struct HeadlessUi {
    downloads: downloads::Downloads,
    pub existing_paths: std::collections::HashSet<PathBuf>,
    core: UiCore,
    pub widgets: HashMap<WidgetId, FakeWidget>,
    pub windows: HashMap<WindowId, FakeWindow>,
    order: u64,
    quit: bool,
    timers: HashMap<u64, (u64, u64)>,
    pub file_dialogs: HashMap<u64, PendingFileDialog>,
    system_appearance: Appearance,
    /// Native children of each parent, in native sibling order.
    children: HashMap<NativeParent, Vec<WidgetId>>,
    /// The widget with keyboard focus.
    focused: Option<WidgetId>,
    /// Each composing input's text before its composition began, restored
    /// by [`HeadlessUi::cancel_composition`].
    composition_base: HashMap<WidgetId, String>,
    /// The app's menu bar as last set; `None` is the platform's standard
    /// bar (which headless does not model).
    pub menu_bar: Option<Vec<NativeMenu>>,
    /// How the bar's strip of titles is drawn, as the last `SetMenuBar`
    /// said (protocol version 19).
    pub menu_bar_presentation: crate::protocol::MenuPresentation,
    /// The bar as it was when the user opened one of its menus
    /// ([`HeadlessUi::open_menu_bar`]), until it closes: a snapshot.
    open_bar: Option<Vec<NativeMenu>>,
    /// The context menu on screen.
    pub context_menu: Option<ShownContextMenu>,
    /// Alerts not answered yet, on screen or waiting, by id.
    pub alerts: HashMap<u64, PendingAlert>,
    /// Those of them on screen ([`HeadlessUi::alert_is_on_screen`]).
    alerts_shown: HashSet<u64>,
    /// Every menu item id ever sent, to check that none is reused.
    menu_ids_seen: HashSet<MenuItemId>,
    /// Changes applied inside a `Transaction`, in order.
    animations: Vec<AnimatedChange>,
    environment: Environment,
    capture: Option<Capture>,
    /// The widget under a pressed button, for the `Clicked` a native
    /// control reports when the press ends over it.
    press_target: Option<WidgetId>,
    /// The row under a pressed button, when `press_target` is a table.
    press_row: Option<table::RowPress>,
    /// The table whose row is being clicked, from before the first thing the
    /// app is told of it to the last, or until something comes over it.
    clicking: Option<WidgetId>,
    /// The modal surfaces that came and went.
    modal_changes: crate::modals::ModalChanges,
    /// The pointer buttons held down, in press order.
    buttons_down: Vec<PointerButton>,
    /// Status items, the clipboard, opened URLs and navigation decisions
    /// (WS-1 Phase D).
    pub chrome: AppChrome,
    /// How far each scroll view is scrolled ([`HeadlessUi::scroll_to`]),
    /// shared with the core as its [`NativeGeometry`].
    scroll_offsets: ScrollOffsets,
    /// Tables and cell grids (wave 6, `headless/table.rs` and
    /// `headless/cells.rs`).
    tables: std::collections::BTreeMap<WidgetId, HeadlessTable>,
    grids: std::collections::BTreeMap<WidgetId, HeadlessGrid>,
    /// Batches being applied, nested: the row step runs when the
    /// outermost one ends.
    apply_depth: u32,
    /// Calls to make inside the next batch
    /// ([`HeadlessUi::during_next_batch`]).
    batch_calls: Vec<BatchCall>,
    /// The row step's dispatcher is running.
    dispatching: bool,
    row_step: RowStepReport,
    /// The last `LocateRow` request id.
    next_request: u64,
    /// Frames drawn, and their times.
    frame_clock: u64,
    frame_times: Vec<crate::inspect::FrameTime>,
    /// Tables that took the focus from a destroyed host.
    table_focus: Vec<WidgetId>,
    /// What a test says the pointer is over ([`HeadlessUi::hover`]), and
    /// whether the app was told so.
    pointed: Vec<(WidgetId, bool)>,
    /// The app is being told what a batch changed of that.
    telling_hovers: bool,
}

type ScrollOffsets = std::rc::Rc<std::cell::RefCell<HashMap<WidgetId, (f32, f32)>>>;

/// The headless answers to the core's [`NativeGeometry`] questions.
struct HeadlessGeometry(ScrollOffsets);

impl NativeGeometry for HeadlessGeometry {
    fn scroll_offset(&self, scroll: WidgetId) -> Option<(f32, f32)> {
        self.0.borrow().get(&scroll).copied()
    }
}

/// What the headless reference implements: the behaviour it models and
/// validates (document order, visibility, focus and keyboard, accessibility,
/// IME composition, scale, appearance reports and overrides, timers, file
/// dialogs, surface pointer events). Purely visual features (rendering
/// materials, corner clipping, alpha blending, symbol images, tints,
/// dynamic system colours, window chrome, button styles, control sizes,
/// tooltips, label truncation, selectable text) are recorded on each
/// [`FakeWidget`] for assertions but not claimed, since nothing is drawn.
pub fn headless_capabilities() -> Capabilities {
    Capabilities {
        window_appearance_reports: true,
        window_appearance_override: true,
        surface_pointer: true,
        file_dialogs: true,
        timers: true,
        sibling_order: true,
        hidden: true,
        accessibility: true,
        focus: true,
        key_events: true,
        key_equivalents: true,
        button_roles: true,
        ime_composition: true,
        window_scale: true,
        menu_bar: true,
        context_menus: true,
        alerts: true,
        file_dialog_multiple: true,
        file_dialog_directories: true,
        pointer_events: true,
        transactions: true,
        environment: true,
        // WS-1 Phase D. Not claimed, since nothing is drawn: surface roles
        // and icons (so headless exercises the composed fallbacks).
        window_styles: true,
        window_insets: true,
        toolbars: true,
        split_views: true,
        font_weights: true,
        line_height: true,
        web_view: true,
        log_view: true,
        status_items: true,
        activation_policy: true,
        reopen: true,
        clipboard_write: true,
        open_url: true,
        quit_requests: true,
        surface_button_roles: true,
        surface_key_equivalents: true,
        surface_accessibility_state: true,
        borderless_text: true,
        announcements: true,
        modal_surfaces: true,
        toolbar_search_control: true,
        // Wave 5 B2: focus requests and autosave names are recorded
        // (`AppChrome::focus_requests`, `FakeWindow::autosave`).
        window_focus: true,
        window_frame_autosave: true,
        windowless_alerts: true,
        // Wave 5 B3: recorded (`FakeWindow::activation`).
        window_activation: true,
        // Wave 5 phase 5b-5: modelled (`HeadlessUi::resize`, `minimize`,
        // `zoom`, `request_close`) and recorded (`FakeWindow::placement`).
        window_controls: true,
        window_placement: true,
        // Recorded (`PendingAlert::presentation`) and modelled
        // (`HeadlessUi::toggle_alert_suppression`).
        in_window_alerts: true,
        alert_suppression: true,
        // Modelled: `HeadlessUi::{fail_load, end_page_process, step_slider}`
        // and the standard shortcuts in `press_key`.
        web_view_failures: true,
        web_downloads: true,
        web_navigation_downloads: true,
        web_download_export: false,
        native_controls_preferred: false,
        standard_menu_bar: true,
        slider_step: true,
        // Wave 5 phase 5b-7: recorded (`FakeWindow::placement`) and
        // modelled (`HeadlessUi::resign_key`).
        status_item_popover: true,
        // Phase 5d-1: recorded (`chrome.scroll_bars`) and laid out (the
        // measurer's gutter per presentation).
        overlay_scroll_bars: true,
        classic_scroll_bars: true,
        text_area_scroll_bars_after_creation: true,
        // WS-9 Phase D: recorded on the `FakeWindow`.
        window_background_updates: true,
        // W6-D: the reference applier of `cells/patch.rs` (W6-A2) shows
        // the grid the core drives (`HeadlessUi::grid`).
        cell_grid: true,
        // Wave 6 (W6-C): modelled (`headless/table.rs`), driven by the
        // rows core.
        tables: true,
        // Wave 6 (W6-K2): recorded (`Wave6Props`), read out by
        // `a11y_tree` and adjusted by `HeadlessUi::adjust_accessibility`.
        shape_gradients: true,
        accessibility_range: true,
        accessibility_actions: true,
        ..Capabilities::default()
    }
}

impl HeadlessUi {
    /// Build and initialise `app` with the [`HeuristicMeasurer`], the
    /// deterministic measurer every headless test uses by default.
    pub fn new(app: App) -> Self {
        Self::with_measurer(app, HeuristicMeasurer)
    }

    /// Build and initialise `app`, laying it out with `measurer` instead of
    /// the [`HeuristicMeasurer`]. A native test driver passes its
    /// platform's real measurer here, so the headless reference computes
    /// the frames the native backend should show and the two can be
    /// compared exactly.
    pub fn with_measurer(app: App, measurer: impl TextMeasurer + 'static) -> Self {
        let core = UiCore::new(app);
        core.set_measurer(measurer);
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core.init();
        ui.apply(batch);
        ui
    }

    /// Build and initialise `app` with the core laid out and styled by
    /// `metrics` (another platform's control sizes or idiom, say) and the
    /// headless capabilities. The platform it reports also decides the
    /// headless keyboard conventions ([`UiCore::return_key`]) and the
    /// measurer ([`HeuristicMeasurer::for_platform`]: on Windows, app fonts
    /// are measured as GDI draws them).
    pub fn with_metrics(app: App, metrics: impl crate::metrics::PlatformMetrics + 'static) -> Self {
        let core = UiCore::new(app);
        core.set_measurer(HeuristicMeasurer::for_platform(metrics.platform()));
        core.set_metrics(metrics);
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core.init();
        ui.apply(batch);
        ui
    }

    /// Build and initialise `app` with the core told that the backend
    /// supports only `capabilities`, to test what the core does for a
    /// backend that lacks a feature (alerts it cannot show, say). Headless
    /// still validates every batch as usual.
    pub fn with_capabilities(app: App, capabilities: Capabilities) -> Self {
        let mut ui = HeadlessUi::from_core(UiCore::new(app), capabilities);
        let batch = ui.core.init();
        ui.apply(batch);
        ui
    }

    /// The core this driver runs.
    pub fn core(&self) -> &UiCore {
        &self.core
    }

    /// Wrap a core that has not been initialised yet, declaring
    /// `capabilities` on it ([`headless_capabilities`] for the full
    /// headless set). For embedders that prepare the core themselves, such
    /// as an ops client that installs its app-event sink
    /// ([`UiCore::set_app_event_sink`]) before the first batch.
    ///
    /// The caller initialises the core, as the other constructors do:
    ///
    /// ```
    /// # use aluminium_core::{App, UiCore};
    /// # use aluminium_core::headless::{headless_capabilities, HeadlessUi};
    /// let core = UiCore::new(App::new());
    /// core.set_app_event_sink(|_events| {});
    /// let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    /// let batch = ui.core().init();
    /// ui.apply_mutations(batch);
    /// ```
    ///
    /// Panics in app code unwind out of the driver
    /// ([`PanicPolicy::Unwind`]): headless is the reference backend and the
    /// test harness, not a native event loop, so a test (or the headless
    /// smoke run) sees the panic itself rather than a `Quit` batch.
    pub fn from_core(core: UiCore, capabilities: Capabilities) -> Self {
        // The reference backend's keyboard is macOS' on every host, unless
        // the caller stands in another (a backend's dispatch comparison).
        if !core.keyboard_platform_set() {
            core.set_keyboard_platform(crate::theme::Platform::MacOS);
        }
        core.set_download_clock(0);
        core.set_capabilities(capabilities);
        core.set_panic_policy(PanicPolicy::Unwind);
        let scroll_offsets = ScrollOffsets::default();
        core.set_native_geometry(HeadlessGeometry(scroll_offsets.clone()));
        HeadlessUi {
            core,
            widgets: HashMap::new(),
            windows: HashMap::new(),
            order: 0,
            quit: false,
            timers: HashMap::new(),
            downloads: Default::default(),
            existing_paths: Default::default(),
            file_dialogs: HashMap::new(),
            system_appearance: Appearance::Light,
            children: HashMap::new(),
            focused: None,
            composition_base: HashMap::new(),
            menu_bar: None,
            menu_bar_presentation: crate::protocol::MenuPresentation::Native,
            open_bar: None,
            context_menu: None,
            alerts: HashMap::new(),
            alerts_shown: HashSet::new(),
            menu_ids_seen: HashSet::new(),
            animations: Vec::new(),
            environment: Environment::default(),
            capture: None,
            press_target: None,
            press_row: None,
            clicking: None,
            buttons_down: Vec::new(),
            modal_changes: Default::default(),
            chrome: AppChrome::default(),
            scroll_offsets,
            tables: Default::default(),
            grids: Default::default(),
            apply_depth: 0,
            batch_calls: Vec::new(),
            dispatching: false,
            row_step: RowStepReport::default(),
            next_request: 0,
            frame_clock: 0,
            frame_times: Vec::new(),
            table_focus: Vec::new(),
            pointed: Vec::new(),
            telling_hovers: false,
        }
    }

    /// Insert `id` into `parent`'s native children before `before`.
    fn insert_child(&mut self, parent: NativeParent, id: WidgetId, before: Option<WidgetId>) {
        let siblings = self.children.entry(parent).or_default();
        let index = match before {
            None => siblings.len(),
            Some(b) => siblings.iter().position(|s| *s == b).unwrap_or_else(|| {
                panic!("{id} placed before {b}, which is not a sibling in {parent:?}")
            }),
        };
        siblings.insert(index, id);
    }

    fn remove_child(&mut self, parent: NativeParent, id: WidgetId) {
        if let Some(siblings) = self.children.get_mut(&parent) {
            siblings.retain(|s| *s != id);
            if siblings.is_empty() {
                self.children.remove(&parent);
            }
        }
    }

    /// Contract: native sibling order equals document order, for every
    /// native parent, after every batch.
    fn assert_document_order(&self) {
        let expected: HashMap<NativeParent, Vec<WidgetId>> =
            self.core.document_order().into_iter().collect();
        // A widget with an owner outside the tree (a table's rows core,
        // W6-A2) and what lives in it are not in the document.
        let foreign = |id: &WidgetId| self.core.owned_outside_tree(*id);
        // At any depth: what an owned widget holds may hold more.
        let in_document = |parent: &NativeParent| {
            let mut parent = *parent;
            loop {
                if matches!(parent, NativeParent::TableCell(_)) {
                    return false;
                }
                let Some(container) = parent.container() else {
                    return true;
                };
                if foreign(&container) {
                    return false;
                }
                match self.widgets.get(&container) {
                    Some(w) => parent = w.parent,
                    None => return true,
                }
            }
        };
        for (parent, order) in &expected {
            let actual: Vec<WidgetId> = self
                .children
                .get(parent)
                .map(|c| c.iter().copied().filter(|id| !foreign(id)).collect())
                .unwrap_or_default();
            assert_eq!(
                actual,
                order.as_slice(),
                "native sibling order in {parent:?} differs from document order"
            );
        }
        for (parent, actual) in &self.children {
            if !in_document(parent) || actual.iter().all(foreign) {
                continue;
            }
            assert!(
                expected.contains_key(parent),
                "native children {actual:?} in {parent:?} are not in the document"
            );
        }
    }

    /// Apply a mutation batch, validating protocol invariants; when the
    /// outermost batch ends, run the row step (`headless/table.rs`).
    fn apply(&mut self, batch: Vec<Mutation>) {
        self.apply_depth += 1;
        self.apply_batch(batch);
        for w in self.widgets.values_mut() {
            if w.kind == WidgetKind::WebView {
                let messages = w.chrome.messages.loaded();
                w.chrome.posted_messages.extend(messages);
            }
        }
        for call in std::mem::take(&mut self.batch_calls) {
            call(self);
        }
        self.apply_depth -= 1;
        if self.apply_depth == 0 {
            self.run_row_step();
            self.settle_downloads();
            self.settle_hovers();
        }
    }

    /// One prop of a live widget: a table's, a grid's, another wave 6
    /// prop, or any other.
    fn apply_widget_prop(&mut self, id: WidgetId, prop: Prop) {
        if self.table_prop(id, &prop) || self.grid_prop(id, &prop) {
            return;
        }
        let w = self.widgets.get_mut(&id).expect("live widget");
        if !cells::wave6_prop(w, &prop) {
            apply_prop(w, prop);
        }
    }

    fn apply_batch(&mut self, batch: Vec<Mutation>) {
        let mut created: Vec<WidgetId> = Vec::new();
        // The `Transaction` in force (a duration of 0 ends animation).
        let mut transaction: Option<(u32, AnimationCurve)> = None;
        let mut context_requests: Vec<ShownContextMenu> = Vec::new();
        let mut appearance_reports = Vec::new();
        let mut focus_requests = Vec::new();
        for m in batch {
            match m {
                Mutation::CreateWindow {
                    window,
                    title,
                    width,
                    height,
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
                } => {
                    assert!(
                        !self.windows.contains_key(&window),
                        "window {window:?} created twice"
                    );
                    let effective_appearance = match appearance {
                        WindowAppearance::Dark => Appearance::Dark,
                        WindowAppearance::Light => Appearance::Light,
                        WindowAppearance::System => self.system_appearance,
                        #[allow(unreachable_patterns)]
                        other => unreferenced_variant("WindowAppearance", &other),
                    };
                    self.windows.insert(
                        window,
                        FakeWindow {
                            title,
                            width,
                            height,
                            open: true,
                            titlebar_transparent,
                            background: match background {
                                WindowBackground::Solid(color) => {
                                    WindowBackground::Solid(color.placeholder_rgba().into())
                                }
                                other => other,
                            },
                            movable_by_background,
                            appearance,
                            effective_appearance,
                            scale: 1.0,
                            style,
                            subtitle,
                            autosave,
                            activation,
                            controls,
                            placement,
                            minimized: false,
                            zoomed: false,
                            insets: WindowInsets::ZERO,
                            toolbar: None,
                            toolbar_search_text: HashMap::new(),
                            focused_toolbar_item: None,
                            toolbar_search_writes: 0,
                            background_updates: 0,
                        },
                    );
                    appearance_reports.push((window, effective_appearance));
                    // A backend that does not declare `window_insets`
                    // reports none (its content starts below the title bar).
                    let insets = Self::insets_for(style);
                    if insets != WindowInsets::ZERO && self.core.capabilities().window_insets {
                        self.windows.get_mut(&window).expect("created").insets = insets;
                        self.chrome.inset_reports.push((window, insets));
                    }
                }
                Mutation::SetWindowTitle { window, title } => {
                    self.windows
                        .get_mut(&window)
                        .unwrap_or_else(|| panic!("SetWindowTitle for unknown {window:?}"))
                        .title = title;
                }
                Mutation::Create {
                    id,
                    kind,
                    parent,
                    props,
                    before,
                } => {
                    assert!(!self.widgets.contains_key(&id), "widget {id} created twice");
                    match parent {
                        NativeParent::Window(w) => {
                            assert!(
                                self.windows.contains_key(&w),
                                "widget {id} created in unknown window {w:?}"
                            );
                        }
                        NativeParent::ScrollContent(s) => {
                            let sw = self.widgets.get(&s).unwrap_or_else(|| {
                                panic!("widget {id} created in unknown scroll {s}")
                            });
                            assert_eq!(sw.kind, WidgetKind::Scroll, "parent of {id} not a Scroll");
                        }
                        NativeParent::SurfaceContent(s) => {
                            let sw = self.widgets.get(&s).unwrap_or_else(|| {
                                panic!("widget {id} created in unknown surface {s}")
                            });
                            assert_eq!(sw.kind, WidgetKind::Surface);
                        }
                        NativeParent::SplitPane { split, pane } => {
                            let sw = self.widgets.get(&split).unwrap_or_else(|| {
                                panic!("widget {id} created in unknown split view {split}")
                            });
                            assert_eq!(sw.kind, WidgetKind::SplitView);
                            assert!(pane < 3, "split view pane {pane} out of range");
                        }
                        // Checked in `table_created`.
                        NativeParent::TableCell(_) => {}
                        #[allow(unreachable_patterns)]
                        other => unreferenced_variant("NativeParent", &other),
                    }
                    self.table_created(id, kind, parent);
                    self.order += 1;
                    self.widgets
                        .insert(id, FakeWidget::new(kind, parent, self.order));
                    self.grid_created(id, kind);
                    for p in props {
                        self.apply_widget_prop(id, p);
                    }
                    self.insert_child(parent, id, before);
                    created.push(id);
                }
                Mutation::Reorder { id, before } => {
                    let parent = self
                        .widgets
                        .get(&id)
                        .unwrap_or_else(|| panic!("Reorder for unknown widget {id}"))
                        .parent;
                    assert_ne!(Some(id), before, "{id} reordered before itself");
                    self.remove_child(parent, id);
                    self.insert_child(parent, id, before);
                }
                Mutation::Focus { id } => {
                    assert!(
                        self.widgets.contains_key(&id),
                        "Focus for unknown widget {id}"
                    );
                    focus_requests.push(id);
                }
                Mutation::SetProp { id, prop } => {
                    assert!(
                        self.widgets.contains_key(&id),
                        "SetProp for unknown widget {id}"
                    );
                    // A widget created in this batch has no earlier value
                    // to animate from.
                    let animated = transaction
                        .filter(|(ms, _)| *ms > 0 && is_animatable(&prop))
                        .filter(|_| !created.contains(&id));
                    if let Some((duration_ms, curve)) = animated {
                        self.animations.push(AnimatedChange {
                            id,
                            value: AnimatedValue::Prop(prop.clone()),
                            duration_ms,
                            curve,
                        });
                    }
                    self.apply_widget_prop(id, prop);
                }
                Mutation::SetFrame { id, frame } => {
                    let w = self
                        .widgets
                        .get_mut(&id)
                        .unwrap_or_else(|| panic!("SetFrame for unknown widget {id}"));
                    let animated = transaction
                        .filter(|(ms, _)| *ms > 0)
                        .filter(|_| !created.contains(&id) && w.has_frame && w.frame != frame);
                    if let Some((duration_ms, curve)) = animated {
                        self.animations.push(AnimatedChange {
                            id,
                            value: AnimatedValue::Frame {
                                from: w.frame,
                                to: frame,
                            },
                            duration_ms,
                            curve,
                        });
                    }
                    w.frame = frame;
                    w.has_frame = true;
                    self.table_frame(id, frame);
                }
                Mutation::Transaction { duration_ms, curve } => {
                    // A zero duration ends animation.
                    transaction = (duration_ms > 0).then_some((duration_ms, curve));
                }
                Mutation::SetMenuBar {
                    menus,
                    presentation,
                } => {
                    if let Some(menus) = &menus {
                        for menu in menus {
                            self.check_new_menu(menu);
                        }
                    }
                    self.menu_bar = menus;
                    self.menu_bar_presentation = presentation;
                }
                Mutation::SetMenuItemState {
                    item,
                    enabled,
                    checked,
                } => {
                    // An id in neither menu belongs to one replaced since:
                    // ignored, as the contract says.
                    // Batch order: a menu shown earlier in this batch is
                    // updated before it opens. One open already is a
                    // snapshot.
                    let shown = context_requests.last_mut().map(|c| &mut c.menu);
                    // Status item menus too (WS-1 Phase D).
                    let status = self
                        .chrome
                        .status_items
                        .values_mut()
                        .filter_map(|s| s.menu.as_mut());
                    let menus = self
                        .menu_bar
                        .iter_mut()
                        .flatten()
                        .chain(shown)
                        .chain(status);
                    for menu in menus {
                        if let Some(found) = find_item_mut(menu, item) {
                            found.enabled = enabled;
                            found.checked = checked;
                        }
                    }
                }
                Mutation::ShowContextMenu {
                    id,
                    menu,
                    x,
                    y,
                    opening,
                } => {
                    assert!(
                        self.widgets.contains_key(&id),
                        "ShowContextMenu for unknown widget {id}"
                    );
                    assert!(x.is_finite() && y.is_finite(), "context menu at ({x}, {y})");
                    let last = context_requests
                        .last()
                        .map(|r| r.opening)
                        .or(self.context_menu.as_ref().map(|c| c.opening));
                    assert!(
                        last.is_none_or(|last| opening > last),
                        "ShowContextMenu opening {opening} is not new"
                    );
                    self.check_new_menu(&menu);
                    context_requests.push(ShownContextMenu {
                        widget: id,
                        menu,
                        x,
                        y,
                        opening,
                    });
                }
                Mutation::CloseContextMenu { id, opening } => {
                    assert!(
                        self.widgets.contains_key(&id),
                        "CloseContextMenu for unknown widget {id}"
                    );
                    // Batch order: it may close a menu still pending.
                    context_requests.retain(|r| r.opening != opening);
                    if self
                        .context_menu
                        .as_ref()
                        .is_some_and(|c| c.opening == opening)
                    {
                        self.context_menu = None;
                    }
                }
                Mutation::ShowAlert {
                    id,
                    window,
                    style,
                    title,
                    message,
                    buttons,
                    behavior,
                    presentation,
                    suppression,
                } => {
                    assert!(
                        presentation != AlertPresentation::Auto,
                        "ShowAlert {id}: the core decides what `Auto` means"
                    );
                    assert!(
                        self.windows.get(&window).is_some_and(|w| w.open),
                        "ShowAlert {id} for a window that is not open: {window:?}"
                    );
                    assert!(!buttons.is_empty(), "ShowAlert {id} without buttons");
                    assert!(
                        !self.alerts.contains_key(&id),
                        "ShowAlert {id} while alert {id} is still shown"
                    );
                    self.alerts.insert(
                        id,
                        PendingAlert {
                            window: Some(window),
                            style,
                            title,
                            message,
                            buttons,
                            behavior,
                            presentation,
                            suppression,
                        },
                    );
                }
                Mutation::ShowAppAlert {
                    id,
                    style,
                    title,
                    message,
                    buttons,
                    behavior,
                    suppression,
                } => {
                    assert!(
                        self.core.capabilities().windowless_alerts,
                        "ShowAppAlert {id} sent to a backend without `windowless_alerts`"
                    );
                    assert!(!buttons.is_empty(), "ShowAppAlert {id} without buttons");
                    assert!(
                        !self.alerts.contains_key(&id),
                        "ShowAppAlert {id} while alert {id} is still shown"
                    );
                    self.alerts.insert(
                        id,
                        PendingAlert {
                            window: None,
                            style,
                            title,
                            message,
                            buttons,
                            behavior,
                            presentation: AlertPresentation::Native,
                            suppression,
                        },
                    );
                }
                Mutation::SetScrollContentSize { id, width, height } => {
                    let w = self
                        .widgets
                        .get_mut(&id)
                        .unwrap_or_else(|| panic!("SetScrollContentSize for unknown widget {id}"));
                    assert_eq!(w.kind, WidgetKind::Scroll);
                    w.scroll_content = Some((width, height));
                }
                Mutation::Destroy { id } => {
                    // Leaf-first contract: nothing may still live inside it.
                    let inside: Vec<WidgetId> = self
                        .widgets
                        .iter()
                        .filter(|(_, w)| w.parent.container() == Some(id))
                        .map(|(id, _)| *id)
                        .collect();
                    assert!(
                        inside.is_empty(),
                        "Destroy {id} while children {inside:?} still exist"
                    );
                    let removed = self
                        .widgets
                        .remove(&id)
                        .unwrap_or_else(|| panic!("Destroy for unknown widget {id}"));
                    self.remove_child(removed.parent, id);
                    self.scroll_offsets.borrow_mut().remove(&id);
                    // A composing input's pre-composition text goes with it.
                    self.composition_base.remove(&id);
                    let was_focused = self.focused == Some(id);
                    if was_focused {
                        // A destroyed widget loses focus silently: there is
                        // no widget left to report it for.
                        self.focused = None;
                    }
                    self.table_destroyed(id, &removed, was_focused);
                    // Its context menu closes and its pointer capture ends,
                    // silently: no widget is left to tell.
                    if self.context_menu.as_ref().is_some_and(|c| c.widget == id) {
                        self.context_menu = None;
                    }
                    if self.capture.is_some_and(|c| c.widget == id) {
                        self.capture = None;
                    }
                    if self.press_target == Some(id) {
                        self.press_target = None;
                    }
                }
                Mutation::CloseWindow { window } => {
                    self.windows
                        .get_mut(&window)
                        .unwrap_or_else(|| panic!("CloseWindow for unknown {window:?}"))
                        .open = false;
                    // Its dialogs go with it, and report nothing.
                    self.alerts.retain(|_, alert| alert.window != Some(window));
                    self.file_dialogs
                        .retain(|_, dialog| dialog.window != window);
                }
                Mutation::Quit => {
                    self.quit = true;
                }
                Mutation::SetWindowBackground { window, background } => {
                    assert!(
                        self.core.capabilities().window_background_updates,
                        "SetWindowBackground sent without window_background_updates"
                    );
                    let fake = self
                        .windows
                        .get_mut(&window)
                        .unwrap_or_else(|| panic!("SetWindowBackground for unknown {window:?}"));
                    assert!(fake.open, "SetWindowBackground for closed {window:?}");
                    // Recorded as `CreateWindow`'s is: a `Solid` colour as its
                    // effective `Rgba`.
                    fake.background = match background {
                        WindowBackground::Solid(color) => {
                            WindowBackground::Solid(color.placeholder_rgba().into())
                        }
                        other => other,
                    };
                    fake.background_updates += 1;
                }
                Mutation::SetWindowAppearance { window, appearance } => {
                    let effective = match appearance {
                        WindowAppearance::Dark => Appearance::Dark,
                        WindowAppearance::Light => Appearance::Light,
                        WindowAppearance::System => self.system_appearance,
                        #[allow(unreachable_patterns)]
                        other => unreferenced_variant("WindowAppearance", &other),
                    };
                    let fake = self.windows.get_mut(&window).expect("unknown window");
                    fake.appearance = appearance;
                    if fake.effective_appearance != effective {
                        fake.effective_appearance = effective;
                        appearance_reports.push((window, effective));
                    }
                }
                Mutation::StartTimer { id, ms } => {
                    self.timers.insert(id, (ms, 0));
                }
                Mutation::StopTimer { id } => {
                    self.timers.remove(&id);
                }
                Mutation::AnswerWebDownload {
                    id,
                    download,
                    answer,
                } => self.download_mutation(id, download, Some(answer)),
                Mutation::CancelWebDownload { id, download } => {
                    self.download_mutation(id, download, None)
                }
                Mutation::DownloadNavigation { id, navigation } => {
                    assert!(self.widgets.contains_key(&id));
                    assert!(self
                        .chrome
                        .navigation_decisions
                        .insert(navigation, false)
                        .is_none());
                    self.downloads.navigation.insert(navigation);
                }
                Mutation::ShowFileDialog {
                    id,
                    window,
                    kind,
                    options,
                } => {
                    self.file_dialogs.insert(
                        id,
                        PendingFileDialog {
                            window,
                            kind,
                            options,
                        },
                    );
                }
                // Wave 6's tables and cell grids.
                other if self.apply_table(&other) || self.apply_grid(&other) => {}
                // WS-1 Phase D's mutations (`headless/chrome.rs`).
                other => self.apply_chrome(other),
            }
        }
        // Contract: every Create is followed by a SetFrame in the same batch.
        for id in created {
            if let Some(w) = self.widgets.get(&id) {
                assert!(
                    w.has_frame,
                    "widget {id} created without a SetFrame in the same batch"
                );
            }
        }
        self.assert_document_order();
        // Before anything of this batch is told: what is told may take a
        // modal surface away again.
        if !self.modal_changes.none_shown() || self.widgets.values().any(|w| w.chrome.modal) {
            let windows = self.windows.keys();
            let shown = windows.map(|window| (*window, self.topmost_modal(*window)));
            self.modal_changes.note(shown);
        }
        self.end_inputs();
        // A context menu appears after the batch, if its widget is still
        // there and visible; a newer one replaces the one on screen.
        // One for a widget hidden by now is not shown, and is reported
        // closed so the core drops its handlers.
        let mut closed = Vec::new();
        for request in context_requests {
            if !self.widgets.contains_key(&request.widget) {
                continue;
            }
            if self.is_hidden(request.widget) {
                closed.push((request.widget, request.opening));
            } else {
                self.context_menu = Some(request);
            }
        }
        // A context menu whose widget became hidden closes, and says so. One
        // whose widget was destroyed closes silently (its id is dead).
        if let Some(shown) = &self.context_menu {
            if !self.widgets.contains_key(&shown.widget) {
                self.context_menu = None;
            } else if self.is_hidden(shown.widget) {
                closed.push((shown.widget, shown.opening));
                self.context_menu = None;
            }
        }
        for (id, opening) in closed {
            self.event(Event::ContextMenuClosed { id, opening });
        }
        // A capture among them hears of it.
        if let Some(capture) = self.capture.take_if(|capture| capture.over) {
            let (x, y) = capture.last;
            self.event(Event::Pointer(
                PointerEvent::new(capture.widget, PointerPhase::Cancel, x, y)
                    .button(Some(capture.button)),
            ));
        }
        // A focused widget that became hidden or disabled loses focus.
        if let Some(id) = self.focused {
            if self.is_hidden(id) || !self.widgets[&id].can_focus() {
                self.focused = None;
                self.event(Event::FocusChanged { id, focused: false });
            }
        }
        // Focus requests take effect after the full batch; one for a widget
        // that cannot take focus (hidden, disabled, not focusable) is
        // ignored.
        for id in focus_requests {
            if self.widgets.contains_key(&id) {
                self.move_focus(Some(id));
            }
        }
        // A native backend may observe the effective appearance synchronously
        // while applying this mutation. Report only after the full batch.
        for (window, appearance) in appearance_reports {
            let batch = self
                .core
                .handle_event(Event::WindowAppearanceChanged { window, appearance });
            self.apply(batch);
        }
        self.retry_reloads();
        self.present_alerts();
        self.report_insets();
    }

    /// End what the user is doing on a widget that is now hidden or gone, or
    /// behind a modal surface: a press, without a click, and the click of a
    /// row. A capture is told of it after the batch. They stay ended when the
    /// surface goes.
    fn end_inputs(&mut self) {
        let gone =
            |ui: &Self, id: WidgetId| !ui.widgets.contains_key(&id) || ui.is_out_of_reach(id);
        if self.press_target.is_some_and(|id| gone(self, id)) {
            self.press_target = None;
            self.press_row = None;
        }
        if self.clicking.is_some_and(|id| gone(self, id)) {
            self.clicking = None;
        }
        let held = self.capture.map(|capture| capture.widget);
        if held.is_some_and(|id| self.is_out_of_reach(id)) {
            if let Some(capture) = self.capture.as_mut() {
                capture.over = true;
            }
        }
    }

    /// Apply the mutations caused by signal writes made outside an event
    /// (see [`UiCore::flush`]).
    pub fn flush(&mut self) {
        let batch = self.core.flush();
        self.apply(batch);
    }

    pub(crate) fn event(&mut self, event: Event) {
        let choice = match &event {
            Event::FileDialogCompleted { id, path } => path.as_ref().map(|p| (*id, p)),
            Event::FileDialogFinished(result) => result.paths.first().map(|p| (result.id, p)),
            _ => None,
        };
        if let Some((id, path)) = choice.filter(|(_, path)| self.existing_paths.contains(*path)) {
            self.core.confirm_download_replacement(id, path);
        }
        let batch = self.core.handle_event(event);
        self.apply(batch);
    }

    /// Apply a hand-written mutation batch as if the core had sent it,
    /// validating it like any other. For testing the validator itself with
    /// batches the core never produces (an out-of-range opacity, a shape
    /// path without a `MoveTo`): a contract violation panics.
    pub fn apply_mutations(&mut self, batch: Vec<Mutation>) {
        self.apply(batch);
    }

    /// Deliver a raw backend event, unchecked, and return how many mutations
    /// it caused. Unlike the typed helpers this does not assert that the
    /// target is live, so it can model a backend that reports an event for a
    /// widget whose `Destroy` it has not processed yet.
    pub fn deliver(&mut self, event: Event) -> usize {
        let batch = self.core.handle_event(event);
        let count = batch.len();
        self.apply(batch);
        count
    }

    /// Complete a pending native file-dialog request in a headless test.
    /// Complete a pending file dialog with every chosen path (empty for a
    /// cancel), as a backend that supports multiple selection does. More
    /// than one path for a dialog without `multiple` is a contract
    /// violation.
    pub fn finish_file_dialog(&mut self, id: u64, paths: Vec<PathBuf>) {
        let dialog = self
            .file_dialogs
            .remove(&id)
            .unwrap_or_else(|| panic!("unknown file dialog {id}"));
        let multiple = dialog.kind == FileDialogKind::Open && dialog.options.multiple;
        assert!(
            multiple || paths.len() <= 1,
            "file dialog {id} allows one path, got {}",
            paths.len()
        );
        self.event(Event::FileDialogFinished(FileDialogResult::new(id, paths)));
    }

    pub fn complete_file_dialog(&mut self, id: u64, path: Option<PathBuf>) {
        self.file_dialogs
            .remove(&id)
            .unwrap_or_else(|| panic!("unknown file dialog {id}"));
        self.event(Event::FileDialogCompleted { id, path });
    }

    // ---- queries -------------------------------------------------------

    /// Find a widget by its visible text (labels, buttons, checkboxes).
    pub fn find_by_text(&self, text: &str) -> Option<WidgetId> {
        let mut hits: Vec<(&WidgetId, &FakeWidget)> = self
            .widgets
            .iter()
            .filter(|(_, w)| w.text == text)
            .collect();
        hits.sort_by_key(|(_, w)| w.order);
        hits.first().map(|(id, _)| **id)
    }

    pub fn has_text(&self, text: &str) -> bool {
        self.find_by_text(text).is_some()
    }

    /// All widget texts, in creation order. Handy for list assertions.
    pub fn texts(&self) -> Vec<String> {
        let mut all: Vec<&FakeWidget> = self.widgets.values().collect();
        all.sort_by_key(|w| w.order);
        all.iter()
            .filter(|w| !w.text.is_empty())
            .map(|w| w.text.clone())
            .collect()
    }

    pub fn widget(&self, id: WidgetId) -> &FakeWidget {
        &self.widgets[&id]
    }

    /// The single widget of `kind`; panics if zero or several exist.
    pub fn only(&self, kind: WidgetKind) -> WidgetId {
        let mut hits: Vec<WidgetId> = self
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == kind)
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(hits.len(), 1, "expected exactly one {kind:?}");
        hits.pop().unwrap()
    }

    pub fn is_quit(&self) -> bool {
        self.quit
    }

    // ---- interactions --------------------------------------------------

    /// Click the button with the given label.
    pub fn click(&mut self, label: &str) {
        let id = self
            .find_by_text(label)
            .unwrap_or_else(|| panic!("no widget with text {label:?}"));
        assert_eq!(self.widgets[&id].kind, WidgetKind::Button);
        self.event(Event::Clicked { id });
    }

    pub fn click_id(&mut self, id: WidgetId) {
        self.event(Event::Clicked { id });
    }

    /// Simulate the user replacing a text input's or text area's contents.
    pub fn type_text(&mut self, id: WidgetId, text: &str) {
        let w = self.widgets.get_mut(&id).expect("unknown input");
        assert!(
            matches!(
                w.kind,
                WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
            ),
            "type_text on a {:?}",
            w.kind
        );
        w.text_selection = w.end_of_text(text);
        w.text = text.to_string();
        w.composing = false;
        let discarded = w.deferred_text.take().is_some();
        self.composition_base.remove(&id);
        if discarded {
            self.event(Event::TextEdited(
                TextEdit::new(id, text).discarded_text(true),
            ));
        } else {
            self.event(Event::TextChanged {
                id,
                text: text.to_string(),
            });
        }
    }

    /// Simulate the user selecting `characters` of a text input, or putting
    /// the caret there (an empty range). The core does not hear of it.
    pub fn select_text(&mut self, id: WidgetId, characters: std::ops::Range<usize>) {
        let w = self.text_widget(id);
        let end = w.text.chars().count();
        assert!(
            characters.start <= characters.end && characters.end <= end,
            "{characters:?} of {end} characters"
        );
        w.text_selection = characters;
    }

    /// Simulate an input method updating its marked (provisional) text:
    /// the input's text becomes `text` and the core receives a `TextEdited`
    /// with `composing: true`. Until the composition ends
    /// ([`HeadlessUi::commit_text`] or [`HeadlessUi::cancel_composition`]),
    /// a programmatic `Text` for the input is held, not applied, as the
    /// contract requires of native backends.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) {
        let w = self.text_widget(id);
        w.text_selection = w.end_of_text(text);
        let before = std::mem::replace(&mut w.text, text.to_string());
        w.composing = true;
        self.composition_base.entry(id).or_insert(before);
        self.event(Event::TextEdited(TextEdit::new(id, text).composing(true)));
    }

    /// Simulate the input method committing its composition as `text`. Any
    /// `Text` held during the composition is discarded, and the core
    /// receives a `TextEdited` with `composing: false` (and
    /// `discarded_text` when a `Text` was discarded). The commit beats any
    /// held write, so the input keeps `text` unless the commit's own
    /// handlers write something else.
    pub fn commit_text(&mut self, id: WidgetId, text: &str) {
        self.end_composition(id, Some(text));
    }

    /// Simulate the user cancelling the composition (Escape in most input
    /// methods): the input reverts to its text before the composition
    /// began, and the core is told as for a commit, with `cancelled` set.
    pub fn cancel_composition(&mut self, id: WidgetId) {
        self.end_composition(id, None);
    }

    fn end_composition(&mut self, id: WidgetId, committed: Option<&str>) {
        let base = self.composition_base.remove(&id);
        let w = self.text_widget(id);
        assert!(w.composing, "no composition in progress on {id}");
        w.text = match committed {
            Some(text) => text.to_string(),
            None => base.unwrap_or_default(),
        };
        // Behind what was committed, or what was there before.
        let end = w.text.chars().count();
        w.text_selection = end..end;
        w.composing = false;
        let discarded = w.deferred_text.take().is_some();
        let text = w.text.clone();
        self.event(Event::TextEdited(
            TextEdit::new(id, text)
                .discarded_text(discarded)
                .cancelled(committed.is_none()),
        ));
    }

    fn text_widget(&mut self, id: WidgetId) -> &mut FakeWidget {
        let w = self.widgets.get_mut(&id).expect("unknown input");
        assert!(
            matches!(
                w.kind,
                WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
            ),
            "text editing on a {:?}",
            w.kind
        );
        w
    }

    pub fn submit(&mut self, id: WidgetId) {
        self.event(Event::Submitted { id });
    }

    /// Toggle the checkbox with the given label.
    pub fn toggle(&mut self, label: &str) {
        let id = self
            .find_by_text(label)
            .unwrap_or_else(|| panic!("no widget with text {label:?}"));
        let w = self.widgets.get_mut(&id).expect("unknown checkbox");
        assert_eq!(w.kind, WidgetKind::Checkbox);
        w.checked = !w.checked;
        let value = w.checked;
        self.event(Event::Toggled { id, value });
    }

    /// Simulate the user dragging a slider to `value`, or an assistive app
    /// setting it: to the nearest value it can have, with `Prop::Step`.
    pub fn set_slider(&mut self, id: WidgetId, value: f64) {
        let w = self.widgets.get_mut(&id).expect("unknown slider");
        assert_eq!(w.kind, WidgetKind::Slider);
        let value = match w.step > 0.0 {
            true => crate::protocol::snap_to_step(value, w.min, w.max, w.step),
            false => value,
        };
        w.value = value;
        self.event(Event::ValueChanged { id, value });
    }

    /// The user presses an arrow key on a slider with a step, or an
    /// assistive app increments or decrements it: one step `up` or down.
    /// Does nothing without a step, whose amount is the platform's, or at
    /// the end of the range.
    pub fn step_slider(&mut self, id: WidgetId, up: bool) {
        let w = self.widgets.get_mut(&id).expect("unknown slider");
        assert_eq!(w.kind, WidgetKind::Slider);
        if !w.enabled || w.step <= 0.0 {
            return;
        }
        let value = crate::protocol::next_step(w.value, w.min, w.max, w.step, up);
        if value != w.value {
            w.value = value;
            self.event(Event::ValueChanged { id, value });
        }
    }

    /// Simulate the user picking an option in a select or radio group.
    pub fn select(&mut self, id: WidgetId, index: usize) {
        let w = self.widgets.get_mut(&id).expect("unknown select");
        assert!(
            matches!(w.kind, WidgetKind::Select | WidgetKind::RadioGroup),
            "select on a {:?}",
            w.kind
        );
        assert!(
            index < w.items.len(),
            "select index {index} out of range ({} items)",
            w.items.len()
        );
        w.selected = index;
        self.event(Event::SelectionChanged { id, index });
    }

    /// Simulate the user flipping a switch to its opposite state.
    pub fn flip(&mut self, id: WidgetId) {
        let w = self.widgets.get_mut(&id).expect("unknown switch");
        assert_eq!(w.kind, WidgetKind::Switch);
        w.checked = !w.checked;
        let value = w.checked;
        self.event(Event::Toggled { id, value });
    }

    /// Simulate an arrow click on a number input: one step up or down,
    /// clamped to the range. Nothing changes — and nothing is emitted —
    /// when the value is already at the bound.
    pub fn spin(&mut self, id: WidgetId, up: bool) {
        let w = self.widgets.get_mut(&id).expect("unknown number input");
        assert_eq!(w.kind, WidgetKind::NumberInput);
        let delta = if up { w.step } else { -w.step };
        let value = crate::protocol::clamp_to_range(w.value + delta, w.min, w.max);
        if value == w.value {
            return;
        }
        w.value = value;
        self.event(Event::ValueChanged { id, value });
    }

    /// Simulate the user typing a number and committing it (Enter or focus
    /// loss): parseable input is clamped to the range and emitted.
    pub fn commit_number(&mut self, id: WidgetId, value: f64) {
        let w = self.widgets.get_mut(&id).expect("unknown number input");
        assert_eq!(w.kind, WidgetKind::NumberInput);
        let value = crate::protocol::clamp_to_range(value, w.min, w.max);
        w.value = value;
        self.event(Event::ValueChanged { id, value });
    }

    /// Simulate the user resizing the window. One of fixed size
    /// ([`WindowControls::resizable`]) keeps its size and reports nothing.
    pub fn resize(&mut self, window: WindowId, width: f32, height: f32) {
        if let Some(w) = self.windows.get_mut(&window) {
            if !w.controls.resizable {
                return;
            }
            w.width = width;
            w.height = height;
        }
        self.event(Event::WindowResized {
            window,
            width,
            height,
        });
    }

    /// Simulate the user closing the window: its close button, Cmd-W,
    /// Alt-F4. Nothing is reported for a window the user may not close
    /// ([`WindowControls::closable`]).
    pub fn request_close(&mut self, window: WindowId) {
        if self
            .windows
            .get(&window)
            .is_some_and(|w| !w.controls.closable)
        {
            return;
        }
        self.event(Event::WindowCloseRequested { window });
    }

    /// Simulate the window losing the keyboard to another window or app.
    /// A status item's popover ([`WindowPlacement::StatusItem`]) is then
    /// asked to close, closable or not, as a backend asks; other windows
    /// hear nothing.
    pub fn resign_key(&mut self, window: WindowId) {
        let popover = self
            .windows
            .get(&window)
            .is_some_and(|w| w.open && matches!(w.placement, WindowPlacement::StatusItem { .. }));
        if popover {
            self.event(Event::WindowCloseRequested { window });
        }
    }

    /// Simulate the user minimising the window. Returns whether it did: not
    /// where [`WindowControls::minimizable`] is off.
    pub fn minimize(&mut self, window: WindowId) -> bool {
        let w = self.windows.get_mut(&window).filter(|w| w.open);
        match w {
            Some(w) if w.controls.minimizable => {
                w.minimized = true;
                true
            }
            _ => false,
        }
    }

    /// Simulate the user zooming or maximising the window, or undoing it.
    /// Returns whether it did: not where [`WindowControls::zoomable`] is
    /// off. Headless has no screen, so the window keeps its size.
    pub fn zoom(&mut self, window: WindowId) -> bool {
        let w = self.windows.get_mut(&window).filter(|w| w.open);
        match w {
            Some(w) if w.controls.zoomable => {
                w.zoomed = !w.zoomed;
                true
            }
            _ => false,
        }
    }

    /// The pointer comes over `id`, or leaves it.
    ///
    /// Behind a modal surface nothing is hovered: the app hears of it as that
    /// goes, if the pointer is still there. What was hovered as one comes ends
    /// with `false`.
    pub fn hover(&mut self, id: WidgetId, hovered: bool) {
        let was = self.pointed.iter().position(|(other, _)| *other == id);
        let was = was.map(|at| self.pointed.remove(at).1);
        let tell = match hovered {
            true => !self.widgets.contains_key(&id) || !self.is_behind_modal(id),
            false => was != Some(false),
        };
        if hovered {
            self.pointed.push((id, tell));
        }
        if tell {
            self.event(Event::HoverChanged { id, hovered });
        }
    }

    /// After a batch: end the hovers behind a modal surface, the last first,
    /// and begin again those no longer behind one. One that ended here does
    /// not begin here: an app may show a modal surface as a hover begins and
    /// end it with that.
    fn settle_hovers(&mut self) {
        if self.pointed.is_empty() || std::mem::replace(&mut self.telling_hovers, true) {
            return;
        }
        let mut ended = Vec::new();
        loop {
            let widgets = &self.widgets;
            self.pointed.retain(|(id, _)| widgets.contains_key(id));
            let all = || self.pointed.iter().enumerate();
            let ends = all().rfind(|(_, (id, told))| *told && self.is_behind_modal(*id));
            let begins = || {
                all().find(|(_, (id, told))| {
                    !told
                        && !ended.contains(id)
                        && !self.is_hidden(*id)
                        && !self.is_behind_modal(*id)
                })
            };
            let Some((at, (id, told))) = ends.or_else(begins) else {
                break;
            };
            let (id, hovered) = (*id, !told);
            self.pointed[at].1 = hovered;
            if !hovered {
                ended.push(id);
            }
            self.event(Event::HoverChanged { id, hovered });
        }
        self.telling_hovers = false;
    }

    pub fn set_appearance(&mut self, value: Appearance) {
        self.system_appearance = value;
        let windows = self.windows.keys().copied().collect::<Vec<_>>();
        for window in windows {
            if self.windows[&window].appearance == WindowAppearance::System {
                let fake = self.windows.get_mut(&window).expect("known window");
                if fake.effective_appearance != value {
                    fake.effective_appearance = value;
                    self.event(Event::WindowAppearanceChanged {
                        window,
                        appearance: value,
                    });
                }
            }
        }
    }
    /// Whether work posted through a [`UiHandle`](crate::UiHandle) (from
    /// another thread, or a local task's wake-up) is waiting to run.
    /// [`HeadlessUi::flush`] runs it.
    pub fn has_posted_work(&self) -> bool {
        self.core.has_posted_work()
    }

    /// Whether any timer is running (started and not stopped): the app
    /// still has work scheduled on the headless clock.
    pub fn has_timers(&self) -> bool {
        !self.timers.is_empty()
    }

    /// Whether any timer that keeps the app from being idle is running:
    /// every timer but background ones
    /// ([`IntervalHandle::set_background`](crate::timer::IntervalHandle::set_background)).
    pub fn has_foreground_timers(&self) -> bool {
        self.timers
            .keys()
            .any(|&id| !self.core.is_background_timer(id))
    }

    /// [`HeadlessUi::next_timer_due`], for foreground timers only.
    fn next_foreground_due(&self) -> Option<u64> {
        self.timers
            .iter()
            .filter(|(&id, _)| !self.core.is_background_timer(id))
            .map(|(_, (period, elapsed))| period.saturating_sub(*elapsed).max(1))
            .min()
    }

    /// Milliseconds of the headless clock until the next timer fires, or
    /// `None` with no timer running.
    pub fn next_timer_due(&self) -> Option<u64> {
        self.timers
            .values()
            .map(|(period, elapsed)| period.saturating_sub(*elapsed).max(1))
            .min()
    }

    /// Run the app until it is idle: no posted work waiting and no timer
    /// running but background ones
    /// ([`IntervalHandle::set_background`](crate::timer::IntervalHandle::set_background)),
    /// which keep ticking as the clock passes them. Posted work runs first; then the headless clock jumps to
    /// the next timer, fires it, and so on. Returns the clock time that
    /// passed, which is exact: the time the last scheduled work needed, not
    /// a guess from the UI looking quiet. Stops early, `Ok`, when the app
    /// quits.
    ///
    /// Work a thread has yet to post is not visible here: join (or
    /// otherwise wait for) such a thread first. Errors when timers are
    /// still running after `max` of clock time (an `interval` that never
    /// stops, say), or when posted work keeps posting more without end.
    pub fn run_until_idle(&mut self, max: Duration) -> Result<Duration, String> {
        let max_ms = u64::try_from(max.as_millis()).unwrap_or(u64::MAX);
        let mut elapsed = 0u64;
        let mut drains = 0u32;
        loop {
            if self.quit {
                return Ok(Duration::from_millis(elapsed));
            }
            // Signal writes made outside an event leave mutations pending
            // with nothing posted, so flush before every idle check: the
            // app is idle only once a flush has nothing left to send.
            let batch = self.core.flush();
            let changed = !batch.is_empty();
            self.apply(batch);
            if changed || self.has_posted_work() {
                drains += 1;
                if drains > IDLE_DRAIN_LIMIT {
                    return Err(format!(
                        "posted work kept posting more: not idle after {IDLE_DRAIN_LIMIT} drains \
                         at {elapsed} ms"
                    ));
                }
                continue;
            }
            drains = 0;
            let Some(due) = self.next_foreground_due() else {
                return Ok(Duration::from_millis(elapsed));
            };
            let remaining = max_ms - elapsed;
            if due > remaining {
                // Spend what is left of the budget, so a later call with
                // more budget carries on from here rather than restarting.
                self.advance_timers(remaining);
                return Err(format!(
                    "{} timer(s) still running after {max_ms} ms of headless clock time; \
                     on screen: {:?}",
                    self.timers
                        .keys()
                        .filter(|&&id| !self.core.is_background_timer(id))
                        .count(),
                    self.texts()
                ));
            }
            elapsed += due;
            self.advance_timers(due);
        }
    }

    /// Advance the deterministic clock; simultaneous timers fire by ascending id.
    pub fn advance_timers(&mut self, elapsed_ms: u64) {
        self.chrome.clock_ms = self.chrome.clock_ms.saturating_add(elapsed_ms);
        self.core.set_download_clock(self.chrome.clock_ms);
        let mut due = Vec::new();
        for (&id, (period, elapsed)) in &mut self.timers {
            // In u128: a period near `u64::MAX` plus a jump must not overflow.
            let total = u128::from(*elapsed) + u128::from(elapsed_ms);
            let count = total / u128::from(*period);
            *elapsed = (total % u128::from(*period)) as u64;
            due.extend(std::iter::repeat_n(id, count as usize));
        }
        due.sort_unstable();
        for id in due {
            if self.timers.contains_key(&id) {
                self.event(Event::Tick { id });
            }
        }
    }
}

/// Focus, keyboard, visibility, scale and accessibility: queries and
/// simulated interactions.
impl HeadlessUi {
    /// The widget with keyboard focus.
    pub fn focused(&self) -> Option<WidgetId> {
        self.focused
    }

    /// What the focus ring is drawn round: the widget with keyboard focus,
    /// or, for a list, the row [`focused_row`](crate::theme::focused_row)
    /// chooses. There is never a second ring, and none for a surface that
    /// is to have none ([`FocusRingVisibility::Hidden`](crate::protocol::FocusRingVisibility)).
    pub fn focus_visual(&self) -> Option<WidgetId> {
        let focused = self.focused?;
        if !self.widgets[&focused].chrome.focus_ring.or_platform(true) {
            return None;
        }
        if self.widgets[&focused].a11y_role != Some(AccessibilityRole::List) {
            return Some(focused);
        }
        let mut rows = Vec::new();
        let mut inside = vec![focused];
        while let Some(id) = inside.pop() {
            for parent in [
                NativeParent::SurfaceContent(id),
                NativeParent::ScrollContent(id),
            ] {
                for child in self.native_children(parent) {
                    let w = &self.widgets[&child];
                    match w.a11y_role {
                        _ if w.hidden => {}
                        Some(AccessibilityRole::ListItem) => rows.push(crate::theme::FocusRow {
                            row: child,
                            selected: w.chrome.a11y_selected,
                            enabled: w.enabled,
                            whole: self.is_whole(child),
                        }),
                        // A list inside this one has a selection of its own.
                        Some(AccessibilityRole::List) => {}
                        _ => inside.push(child),
                    }
                }
            }
        }
        Some(crate::theme::focused_row(rows).unwrap_or(focused))
    }

    /// The focus ring round [`focus_visual`](Self::focus_visual), for a
    /// backend that draws it itself: [`UiCore::focus_ring`] with the theme
    /// there. Its `frame` and `room` are in the control's own coordinates;
    /// [`absolute_frame`](Self::absolute_frame) says where that is.
    pub fn focus_ring(&self) -> Option<crate::RingPlace> {
        let ringed = self.focus_visual()?;
        let place = crate::theme::ThemePlace::Widget(ringed);
        let theme = self.core.theme_at(place)?;
        self.core.focus_ring(ringed, &theme.theme().metrics)
    }

    /// Whether no scroll view, nor the window, cuts any of `id`.
    fn is_whole(&self, id: WidgetId) -> bool {
        let frame = self.absolute_frame(id);
        let inside = |x: f32, y: f32, width: f32, height: f32| {
            let slack = 0.01; // rounding
            frame.x >= x - slack
                && frame.y >= y - slack
                && frame.x + frame.width <= x + width + slack
                && frame.y + frame.height <= y + height + slack
        };
        let mut parent = self.widgets[&id].parent;
        while let Some(p) = parent.container() {
            let view = self.absolute_frame(p);
            if self.widgets[&p].kind == WidgetKind::Scroll
                && !inside(view.x, view.y, view.width, view.height)
            {
                return false;
            }
            parent = self.widgets[&p].parent;
        }
        let window = &self.windows[&self.window_of(id)];
        inside(0.0, 0.0, window.width, window.height)
    }

    /// `modifiers`, pressed in the test's (the host's) convention, as the
    /// core's keyboard platform ([`UiCore::keyboard_platform`]; macOS for
    /// headless unless set) has them: a test's [`Modifiers::PRIMARY`] is
    /// Command on a macOS keyboard and Control elsewhere, whatever the
    /// host, so the same test passes on every host (see
    /// [`Modifiers::for_platform`]). Every input method
    /// that takes modifiers applies it once.
    pub fn platform_modifiers(&self, modifiers: Modifiers) -> Modifiers {
        modifiers.for_platform(
            crate::runtime::host_platform(),
            self.core.keyboard_platform(),
        )
    }

    /// The capabilities this backend declared: [`headless_capabilities`].
    pub fn capabilities(&self) -> Capabilities {
        self.core.capabilities()
    }

    /// Whether a widget is hidden: its own `Hidden`, or a hidden native
    /// ancestor (a surface or scroll it is parented to).
    pub fn is_hidden(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(w) = self.widgets.get(&id) else {
                return false;
            };
            if w.hidden || self.parent_hides(w.parent) {
                return true;
            }
            current = w.parent.container();
        }
        false
    }

    /// Whether `id` lies in `ancestor`'s content, at any depth.
    fn is_inside(&self, id: WidgetId, ancestor: WidgetId) -> bool {
        let mut current = self.widgets.get(&id).and_then(|w| w.parent.container());
        while let Some(c) = current {
            if c == ancestor {
                return true;
            }
            current = self.widgets.get(&c).and_then(|w| w.parent.container());
        }
        false
    }

    /// The native children of `parent`, in native sibling order.
    pub fn native_children(&self, parent: NativeParent) -> Vec<WidgetId> {
        self.children.get(&parent).cloned().unwrap_or_default()
    }

    /// The window a widget belongs to.
    pub fn window_of(&self, id: WidgetId) -> WindowId {
        let mut id = id;
        loop {
            match self.widgets[&id].parent {
                NativeParent::Window(window) => return window,
                other => match other.container() {
                    Some(p) => id = p,
                    None => unreferenced_variant("NativeParent", &other),
                },
            }
        }
    }

    /// Every widget of `window` in document order (depth first, parents
    /// before their content).
    fn widgets_in_order(&self, window: WindowId) -> Vec<WidgetId> {
        fn walk(ui: &HeadlessUi, parent: NativeParent, out: &mut Vec<WidgetId>) {
            for &id in ui.children.get(&parent).map(Vec::as_slice).unwrap_or(&[]) {
                out.push(id);
                for content in ui.content_parents(id) {
                    walk(ui, content, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, NativeParent::Window(window), &mut out);
        out
    }

    /// Whether `id` can take focus right now: live, visible and focusable.
    fn can_take_focus(&self, id: WidgetId) -> bool {
        self.widgets.get(&id).is_some_and(FakeWidget::can_focus) && !self.is_hidden(id)
    }

    /// Move focus to `target` (or clear it), reporting the change. A target
    /// that is hidden or cannot take focus is ignored.
    ///
    /// The losing widget's `FocusChanged(false)` runs app code, and the
    /// reference resolves what it does before completing the move, so the
    /// reported changes always agree with where focus ends up:
    /// * if the handler moved focus itself (a `Focus` request in its reply,
    ///   applied by the nested batch), that newer request wins and the
    ///   original move stops;
    /// * if it made the target unable to take focus (disabled, hidden,
    ///   destroyed), focus stays cleared and the target hears nothing.
    fn move_focus(&mut self, target: Option<WidgetId>) {
        if target.is_some_and(|id| !self.can_take_focus(id)) || self.focused == target {
            return;
        }
        // A widget taking focus takes it from a toolbar search field.
        if let Some(id) = target {
            let window = self.window_of(id);
            if let Some(w) = self.windows.get_mut(&window) {
                w.focused_toolbar_item = None;
            }
        }
        if let Some(old) = self.focused.take() {
            self.event(Event::FocusChanged {
                id: old,
                focused: false,
            });
            if self.focused.is_some() {
                return;
            }
        }
        if let Some(id) = target.filter(|id| self.can_take_focus(*id)) {
            self.focused = Some(id);
            self.event(Event::FocusChanged { id, focused: true });
        }
    }

    /// Simulate the user focusing a widget (clicking into it). Ignored for
    /// a widget that cannot take focus.
    pub fn focus(&mut self, id: WidgetId) {
        self.move_focus(Some(id));
    }

    /// Simulate focus leaving the window's widgets.
    pub fn blur(&mut self) {
        self.move_focus(None);
    }

    /// Simulate Tab (or Shift-Tab when `forward` is false): focus moves to
    /// the next focusable, visible widget of the focused widget's window in
    /// native sibling order, wrapping around. This is the reference key-view
    /// loop: native backends must visit controls in document order. While a
    /// modal surface is shown in `window`, only the widgets in the topmost
    /// one are visited.
    pub fn tab(&mut self, window: WindowId, forward: bool) {
        let modal = self.topmost_modal(window);
        let mut order: Vec<WidgetId> = self
            .widgets_in_order(window)
            .into_iter()
            .filter(|id| !self.is_hidden(*id) && self.widgets[id].can_focus())
            .filter(|id| modal.is_none_or(|modal| self.is_inside(*id, modal)))
            .collect();
        if order.is_empty() {
            return;
        }
        if !forward {
            order.reverse();
        }
        let next = match self
            .focused
            .and_then(|f| order.iter().position(|id| *id == f))
        {
            Some(i) => order[(i + 1) % order.len()],
            None => order[0],
        };
        self.move_focus(Some(next));
    }

    /// The topmost (last in document order) visible modal surface in
    /// `window`, if one is shown.
    pub fn topmost_modal(&self, window: WindowId) -> Option<WidgetId> {
        self.widgets_in_order(window)
            .into_iter()
            .rev()
            .find(|id| self.widgets[id].chrome.modal && !self.is_hidden(*id))
    }

    /// Whether the user cannot do anything to `id`: it is hidden, or behind
    /// its window's topmost modal surface.
    fn is_out_of_reach(&self, id: WidgetId) -> bool {
        self.is_hidden(id) || self.is_behind_modal(id)
    }

    /// Whether `id` is behind its window's topmost modal surface.
    fn is_behind_modal(&self, id: WidgetId) -> bool {
        let window = self.window_of(id);
        let Some(modal) = self.topmost_modal(window) else {
            return false;
        };
        let order = self.widgets_in_order(window);
        let before = order.iter().take_while(|other| **other != modal);
        before.into_iter().any(|other| *other == id)
    }

    /// What the modal surfaces shown in `window` leave of its toolbar;
    /// `None` when none is shown.
    pub fn over_toolbar(&self, window: WindowId) -> Option<crate::protocol::ModalToolbar> {
        let shown = self.widgets_in_order(window).into_iter();
        let modal = shown.filter(|id| self.widgets[id].chrome.modal && !self.is_hidden(*id));
        let choices = modal.map(|id| self.widgets[&id].chrome.modal_toolbar);
        crate::protocol::ModalToolbar::together(choices)
    }

    /// Simulate a key press while `id` has focus: [`HeadlessUi::press_key`]
    /// in `id`'s window, asserting that `id` is the focused widget.
    pub fn key_down(&mut self, id: WidgetId, key: Key, modifiers: Modifiers) -> Option<WidgetId> {
        assert_eq!(self.focused, Some(id), "key_down on unfocused widget {id}");
        let window = self.window_of(id);
        self.press_key(window, key, modifiers)
    }

    /// Simulate a key press in `window`, routed the way "Keyboard dispatch"
    /// in `docs/BACKEND_CONTRACT.md` requires. Returns
    /// the widget the key activated (clicked or toggled), if any.
    ///
    /// 1. **The input method first.** While the focused input has marked
    ///    text, every key belongs to the input method (Return accepts a
    ///    candidate, Escape cancels): nothing else happens.
    /// 2. **The focused widget** of `window` (focus in another window does
    ///    not count) handles its own keys:
    ///    * a text area consumes Return, plain or with Shift or Alt; with
    ///      Control or Command, Return goes on to step 3 and is the text
    ///      area's only if nothing there takes it. Text inputs, secure
    ///      inputs, text areas and number inputs consume typing and editing
    ///      keys (plain or shifted characters, Space, Backspace, Delete,
    ///      arrows, Home, End, Page Up/Down, the primary-modifier editing
    ///      shortcuts A, C, V, X and Z, and the platform's own: see
    ///      "Keyboard dispatch");
    ///    * a text input or secure input reports plain Return as
    ///      `Submitted` and lets it continue;
    ///    * plain Space clicks a focused button and toggles a focused
    ///      checkbox or switch; plain Return clicks a focused button too
    ///      where the metrics' platform gives Return to the focused control
    ///      (Windows, GNOME), and the default button then does not fire. In
    ///      a modal surface a button (or clickable surface) whose role is
    ///      `Destructive` takes that Return and does nothing;
    ///    * a focusable surface reports every key as `KeyDown`; a key its
    ///      handler consumed ([`UiCore::key_consumed`]) stops there (no
    ///      click, key equivalent or button role). Otherwise plain Space then
    ///      clicks it if it is clickable
    ///      (a clickable surface is a button to assistive technology, so the
    ///      keyboard must activate it), and so does plain Return where the
    ///      metrics' platform gives Return to the focused control
    ///      ([`ReturnKey::FocusedControl`](crate::theme::ReturnKey)), which
    ///      is then consumed, so the default button does not fire. Other
    ///      keys continue;
    ///    * sliders, selects and radio groups consume arrows, Home, End,
    ///      Page Up/Down and Space;
    ///    * a text area with [`TextTabKey::InsertsTab`](crate::protocol::TextTabKey) types a tab for Tab,
    ///      takes Shift-Tab and does nothing, and is left with Ctrl-Tab and
    ///      Ctrl-Shift-Tab ([`TextTabKey::press`](crate::protocol::TextTabKey::press)).
    /// 3. **Key equivalents.** A visible, enabled button, or clickable
    ///    surface (`surface_key_equivalents`), whose `KeyEquivalent`
    ///    matches is clicked, the first in document order.
    /// 4. **Button roles.** Plain Return clicks the default button and
    ///    plain Escape the cancel button, if visible and enabled: first a
    ///    clickable surface with that role (`surface_button_roles`), the
    ///    topmost first, then a native button, in document order.
    /// 5. **Tab** and Shift-Tab nothing took move the focus
    ///    ([`HeadlessUi::tab`]); so do Ctrl-Tab and Ctrl-Shift-Tab in a text
    ///    area.
    ///
    /// While a modal surface (`Prop::Modal`) is shown in `window`, every
    /// step considers only the topmost one, the widgets inside it, and those
    /// after it in document order, which are above it (a popover opened from
    /// a dialog): a focused control behind it gets no key, which goes on to
    /// step 3. A handler
    /// that shows or closes a modal while the key is dispatched ends the
    /// dispatch: one key has one owner.
    ///
    /// `modifiers` are in the test's (the host's) convention:
    /// [`Modifiers::PRIMARY`] presses the primary modifier of the core's
    /// keyboard platform (see [`HeadlessUi::platform_modifiers`]).
    ///
    /// A toolbar search field focused (`FocusToolbarItem`) takes the keys
    /// a focused text input would, Return included, before step 3.
    pub fn press_key(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    ) -> Option<WidgetId> {
        let modifiers = self.platform_modifiers(modifiers);
        let plain = modifiers.is_empty();
        // While a modal surface is shown, the widgets behind it are inert:
        // a focused control outside it gets no key (it falls through to
        // the modal's roles), and equivalents and roles stay in reach.
        let modal = self.topmost_modal(window);
        let changes = self.modal_changes.count(window);
        let mut in_reach = self.widgets_in_order(window);
        if let Some(at) = modal.and_then(|m| in_reach.iter().position(|id| *id == m)) {
            in_reach.drain(..at);
        }
        let focused = self.focused.filter(|id| {
            self.widgets.contains_key(id)
                && self.window_of(*id) == window
                && (modal.is_none() || in_reach.contains(id))
        });
        // A focused toolbar search field is a text field: it takes typing,
        // editing keys and Return (which searches) before anything else.
        let toolbar_search = self
            .windows
            .get(&window)
            .is_some_and(|w| w.focused_toolbar_item.is_some());
        if focused.is_none()
            && modal.is_none()
            && toolbar_search
            && (is_editing_key(key, modifiers, self.core.keyboard_platform())
                || (key == Key::Enter && plain))
        {
            return None;
        }
        // Which way the press moves the focus if nothing takes it.
        let mut leaves = match key {
            Key::Tab if plain => Some(true),
            Key::Tab if modifiers == Modifiers::SHIFT => Some(false),
            _ => None,
        };
        if let Some(id) = focused {
            let w = &self.widgets[&id];
            let (kind, clickable, focusable, composing, checked) =
                (w.kind, w.clickable, w.focusable, w.composing, w.checked);
            if composing {
                return None;
            }
            let text_entry = matches!(
                kind,
                WidgetKind::TextInput
                    | WidgetKind::SecureInput
                    | WidgetKind::TextArea
                    | WidgetKind::NumberInput
            );
            if text_entry && is_editing_key(key, modifiers, self.core.keyboard_platform()) {
                return None;
            }
            if kind == WidgetKind::TextArea {
                use crate::protocol::TextTabPress;
                match w.chrome.tab_key.press(key, modifiers, w.enabled) {
                    Some(TextTabPress::Types) => {
                        self.type_tab(id);
                        return None;
                    }
                    Some(TextTabPress::Nothing) => return None,
                    Some(TextTabPress::LeavesFirst { forward }) => {
                        self.tab(window, forward);
                        return None;
                    }
                    Some(TextTabPress::Leaves { forward }) => leaves = Some(forward),
                    None => {}
                }
            }
            // A dialog's destructive action the author did not make its
            // default: Return is spent on it and runs nothing.
            let spared = modal.is_some()
                && w.button_role == ButtonRole::Destructive
                && self.core.return_key() == crate::theme::ReturnKey::FocusedControl;
            match kind {
                WidgetKind::Button if key == Key::Enter && plain && spared => return None,
                WidgetKind::TextArea if key == Key::Enter && !modifiers.has_control_or_meta() => {
                    return None
                }
                WidgetKind::TextInput | WidgetKind::SecureInput if key == Key::Enter && plain => {
                    self.event(Event::Submitted { id });
                    // One key, one owner: a submit handler that showed or
                    // closed a modal, or both, took the key with it.
                    if self.modal_changes.count(window) != changes {
                        return None;
                    }
                }
                WidgetKind::Button
                    if plain
                        && (key == Key::Space
                            || (key == Key::Enter
                                && self.core.return_key()
                                    == crate::theme::ReturnKey::FocusedControl)) =>
                {
                    self.event(Event::Clicked { id });
                    return Some(id);
                }
                WidgetKind::Checkbox | WidgetKind::Switch if key == Key::Space && plain => {
                    let value = !checked;
                    self.widgets.get_mut(&id).expect("focused widget").checked = value;
                    self.event(Event::Toggled { id, value });
                    return Some(id);
                }
                WidgetKind::Surface if focusable => {
                    self.event(Event::KeyDown { id, key, modifiers });
                    // The focused surface has the first claim: a key its
                    // handler consumed goes no further.
                    if self.core.key_consumed() || self.modal_changes.count(window) != changes {
                        // Consumed, or the handler showed or closed a
                        // modal: the key is spent (it must not then click
                        // this surface behind a new dialog).
                        return None;
                    }
                    // The key handler runs app code: activate only if the
                    // surface still has focus and can take it (it may have
                    // hidden, disabled or destroyed itself, or moved focus).
                    // Space presses it everywhere; Return only where the
                    // platform gives Return to the focused control, and
                    // then the default button does not also fire.
                    if key == Key::Enter && plain && spared {
                        return None;
                    }
                    let presses = key == Key::Space
                        || (key == Key::Enter
                            && self.core.return_key() == crate::theme::ReturnKey::FocusedControl);
                    if clickable
                        && presses
                        && plain
                        && self.focused == Some(id)
                        && self.can_take_focus(id)
                    {
                        self.event(Event::Clicked { id });
                        return Some(id);
                    }
                }
                // Return goes on to the default button unless the table
                // would activate something with it.
                WidgetKind::Table => {
                    if self.table_key(id, key, modifiers) {
                        return Some(id);
                    }
                }
                // The core decides whose a grid's keys are; what it takes
                // goes no further, so Return and Escape for the program
                // press no button.
                WidgetKind::CellGrid => {
                    // The text system takes what it can type
                    // (`HeadlessUi::type_cells`), and never reports it as a
                    // key too.
                    let types = matches!(key, Key::Character(_) | Key::Space)
                        && (plain || modifiers == Modifiers::SHIFT);
                    if types && self.grid(id).input {
                        return None;
                    }
                    self.event(Event::KeyDown { id, key, modifiers });
                    if self.core.key_consumed() || self.modal_changes.count(window) != changes {
                        return None;
                    }
                }
                WidgetKind::Slider | WidgetKind::Select | WidgetKind::RadioGroup
                    if matches!(
                        key,
                        Key::ArrowLeft
                            | Key::ArrowRight
                            | Key::ArrowUp
                            | Key::ArrowDown
                            | Key::Home
                            | Key::End
                            | Key::PageUp
                            | Key::PageDown
                            | Key::Space
                    ) =>
                {
                    return None;
                }
                _ => {}
            }
        }
        if !self.windows.get(&window).is_some_and(|w| w.open) {
            return None;
        }
        let mut in_order = self.widgets_in_order(window);
        if let Some(at) = modal.and_then(|m| in_order.iter().position(|id| *id == m)) {
            in_order.drain(..at);
        }
        in_order.retain(|id| self.row_in_view(*id));
        // Role surfaces (a popover's scrim, a themed default or cancel
        // button): visible, enabled and clickable ones only, the topmost
        // (last in document order) first.
        let role_surfaces: Vec<WidgetId> = in_order
            .iter()
            .rev()
            .copied()
            .filter(|id| {
                let w = &self.widgets[id];
                w.kind == WidgetKind::Surface
                    && w.clickable
                    && w.enabled
                    && w.button_role != ButtonRole::Normal
                    && !self.is_hidden(*id)
            })
            .collect();
        let equivalents: Vec<WidgetId> = in_order
            .iter()
            .copied()
            .filter(|id| {
                let w = &self.widgets[id];
                w.enabled
                    && !self.is_hidden(*id)
                    && (w.kind == WidgetKind::Button
                        || (w.kind == WidgetKind::Surface && w.clickable))
            })
            .collect();
        let buttons: Vec<WidgetId> = in_order
            .into_iter()
            .filter(|id| {
                let w = &self.widgets[id];
                w.kind == WidgetKind::Button && w.enabled && !self.is_hidden(*id)
            })
            .collect();
        let shortcut = Shortcut::new(key, modifiers);
        // Buttons and clickable surfaces (themed buttons,
        // `surface_key_equivalents`), in document order.
        let by_equivalent = equivalents
            .iter()
            .copied()
            .find(|id| self.widgets[id].key_equivalent == Some(shortcut));
        let by_role = || {
            let role = match (key, plain) {
                (Key::Enter, true) => ButtonRole::Default,
                (Key::Escape, true) => ButtonRole::Cancel,
                _ => return None,
            };
            role_surfaces
                .iter()
                .chain(&buttons)
                .copied()
                .find(|id| self.widgets[id].button_role == role)
        };
        if let Some(hit) = by_equivalent {
            self.event(Event::Clicked { id: hit });
            return Some(hit);
        }
        // Menu shortcuts: the first enabled menu bar item, depth first, whose
        // shortcut matches exactly.
        let menu_item = self
            .menu_bar
            .iter()
            .flatten()
            .flat_map(NativeMenu::items)
            .find(|item| item.enabled && item.shortcut == Some(shortcut))
            .cloned();
        if let Some(item) = menu_item {
            self.activate_menu_item(&item, Some(window));
            return None;
        }
        // The platform's own shortcuts, of an app with no menu bar that
        // did not turn them off ("The standard bar").
        let standard = self.menu_bar.is_none()
            && self.chrome.standard_menu_bar == crate::protocol::StandardMenuBar::Auto;
        if standard && shortcut.modifiers == self.platform_modifiers(Modifiers::PRIMARY) {
            match key {
                Key::Character('q') => {
                    self.request_quit();
                    return None;
                }
                Key::Character('w') => {
                    self.request_close(window);
                    return None;
                }
                _ => {}
            }
        }
        // 5. The platform: Tab nothing took moves the focus.
        if let Some(forward) = leaves {
            self.tab(window, forward);
            return None;
        }
        let hit = by_role()?;
        self.event(Event::Clicked { id: hit });
        Some(hit)
    }

    /// The user types a tab over the selection of the text area `id`.
    fn type_tab(&mut self, id: WidgetId) {
        let w = &self.widgets[&id];
        let selection = w.text_selection.clone();
        let mut text: Vec<char> = w.text.chars().collect();
        text.splice(selection.clone(), ['\t']);
        self.type_text(id, &text.into_iter().collect::<String>());
        // A handler may have written another text meanwhile, which settled
        // the caret itself.
        if let Some(w) = self.widgets.get_mut(&id) {
            let end = w.text.chars().count();
            let caret = (selection.start + 1).min(end);
            w.text_selection = caret..caret;
        }
    }

    /// Perform a [`NativeAction`] on a widget as a user would, with the
    /// same rules as a native [`BackendTestDriver`](crate::inspect::BackendTestDriver):
    ///
    /// * an action on a disabled widget does nothing (moving the pointer
    ///   over it with `Hover` still counts), nor does one that does not
    ///   apply to the widget's kind;
    /// * `Focus` moves keyboard focus through the headless focus model
    ///   ([`HeadlessUi::focus`]): the widget that loses focus hears
    ///   `FocusChanged(false)` first, and a widget that cannot take focus
    ///   (hidden, disabled, not focusable) is refused;
    /// * no other action moves focus, so a script that needs a widget
    ///   focused (to type into it, or before `Submit` or `Step`) focuses
    ///   it explicitly, on both backends.
    ///
    /// Read the expected native state back with [`HeadlessUi::snapshot`],
    /// which includes focus, so a conformance test never has to work out
    /// which widget should be focused by hand. Returns why nothing
    /// happened, if nothing did.
    pub fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        use WidgetKind as K;
        let w = self
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))?;
        let (kind, enabled, items) = (w.kind, w.enabled, w.items.len());
        if !enabled && !matches!(action, NativeAction::Hover(_)) {
            return Err(format!("{id} is disabled, so a user cannot {action:?} it"));
        }
        let expect = |kinds: &[WidgetKind]| {
            if kinds.contains(&kind) {
                Ok(())
            } else {
                Err(format!("{action:?} does not apply to a {kind:?}"))
            }
        };
        match action {
            NativeAction::Click => {
                expect(&[K::Button, K::Surface])?;
                self.click_id(id);
            }
            // A cell grid's text is what is typed into it (it holds no
            // text to replace).
            NativeAction::SetText(text) if self.widgets[&id].kind == K::CellGrid => {
                self.type_cells(id, text);
            }
            NativeAction::SetText(text) => {
                expect(&[K::TextInput, K::SecureInput, K::TextArea])?;
                self.type_text(id, text);
            }
            NativeAction::Submit => {
                expect(&[K::TextInput, K::SecureInput])?;
                self.submit(id);
            }
            NativeAction::Toggle => {
                expect(&[K::Checkbox, K::Switch])?;
                let w = self.widgets.get_mut(&id).expect("live widget");
                w.checked = !w.checked;
                let value = w.checked;
                self.event(Event::Toggled { id, value });
            }
            NativeAction::SetValue(value) => match kind {
                K::Slider => self.set_slider(id, *value),
                K::NumberInput => self.commit_number(id, *value),
                _ => return expect(&[K::Slider, K::NumberInput]),
            },
            NativeAction::Step(up) => {
                expect(&[K::NumberInput, K::Slider])?;
                match kind {
                    K::Slider if self.widgets[&id].step <= 0.0 => {
                        return Err(format!("slider {id} has no step of its own"));
                    }
                    K::Slider => self.step_slider(id, *up),
                    _ => self.spin(id, *up),
                }
            }
            NativeAction::Select(index) => {
                expect(&[K::Select, K::RadioGroup])?;
                if *index >= items {
                    return Err(format!("index {index} out of range ({items} items)"));
                }
                self.select(id, *index);
            }
            NativeAction::Hover(inside) => self.hover(id, *inside),
            NativeAction::Focus => {
                if !self.can_take_focus(id) {
                    return Err(format!("{id} cannot take keyboard focus"));
                }
                self.focus(id);
            }
            NativeAction::SetDate(value) => {
                expect(&[K::DatePicker])?;
                self.set_date(id, *value);
            }
            NativeAction::SetColor { color, committed } => {
                expect(&[K::ColorWell])?;
                self.set_color(id, *color, *committed);
            }
            #[allow(unreachable_patterns)]
            other => return Err(format!("headless does not perform {other:?}")),
        }
        Ok(())
    }

    /// Simulate the window moving to a display with a different backing
    /// scale.
    pub fn set_scale(&mut self, window: WindowId, scale: f32) {
        let w = self.windows.get_mut(&window).expect("unknown window");
        if w.scale == scale {
            return;
        }
        w.scale = scale;
        self.event(Event::WindowScaleChanged { window, scale });
    }

    /// The widget with this test identifier (`AccessibilityIdentifier`):
    /// the first shown one in creation order, else the first hidden one. A
    /// test id names one thing on screen; a hidden copy (a collapsed
    /// sidebar's rows while its overlay shows them) answers only when none
    /// is shown, as on a native backend, whose hidden views are out of the
    /// accessibility tree.
    pub fn find_by_test_id(&self, test_id: &str) -> Option<WidgetId> {
        let mut hits: Vec<(&WidgetId, &FakeWidget)> = self
            .widgets
            .iter()
            .filter(|(_, w)| w.a11y_identifier.as_deref() == Some(test_id))
            .collect();
        hits.sort_by_key(|(_, w)| w.order);
        hits.iter()
            .find(|(id, _)| !self.is_hidden(**id))
            .or(hits.first())
            .map(|(id, _)| **id)
    }

    /// A widget's state as a [`WidgetSnapshot`], the form native test
    /// drivers report, so conformance tests can compare the two.
    pub fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let w = self.widgets.get(&id)?;
        let mut snap = WidgetSnapshot::new(w.kind, w.frame);
        snap.text = match w.kind {
            WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea => Some(w.text.clone()),
            _ => None,
        };
        snap.enabled = w.enabled;
        snap.checked =
            matches!(w.kind, WidgetKind::Checkbox | WidgetKind::Switch).then_some(w.checked);
        snap.value = matches!(
            w.kind,
            WidgetKind::Slider | WidgetKind::ProgressBar | WidgetKind::NumberInput
        )
        .then_some(w.value);
        snap.selected =
            matches!(w.kind, WidgetKind::Select | WidgetKind::RadioGroup).then_some(w.selected);
        snap.hidden = self.is_hidden(id);
        snap.focused = self.focused == Some(id);
        snap.a11y_role = Some(w.role().name().to_string());
        snap.a11y_label = w.accessible_name().map(str::to_string);
        snap.polish_tag = self.core.polish_tag(id);
        Some(snap)
    }

    /// Interactive widgets (see [`FakeWidget::is_interactive`]) that are in
    /// the accessibility tree but have no accessible name, in document
    /// order.
    pub fn unlabeled_interactive(&self) -> Vec<WidgetId> {
        let mut windows: Vec<WindowId> = self.windows.keys().copied().collect();
        windows.sort();
        windows
            .into_iter()
            .flat_map(|window| self.widgets_in_order(window))
            .filter(|id| {
                let w = &self.widgets[id];
                self.in_a11y_tree(*id) && w.is_interactive() && w.accessible_name().is_none()
            })
            .collect()
    }

    /// Whether a widget is exposed to assistive technology: neither it nor
    /// a native ancestor is hidden or `AccessibilityHidden`.
    fn in_a11y_tree(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            let w = &self.widgets[&id];
            if w.hidden || w.a11y_hidden || self.parent_hides(w.parent) {
                return false;
            }
            current = w.parent.container();
        }
        true
    }

    /// A stable text dump of the accessibility tree of every open window:
    /// one line per exposed widget, indented under its native parent, in
    /// native sibling order. Hidden and `AccessibilityHidden` widgets (and
    /// their content) are left out.
    ///
    /// Each line is the role name, the accessible name in quotes when there
    /// is one, then the widget's state: `id=` (test identifier), `value=`,
    /// `value-text=` (an accessible range's value in words, where they say
    /// more than the number), `checked`, `selected=`, `placeholder=`, `help=`,
    /// `disabled`, `focusable` (a focusable surface) and `focused`. Native test
    /// drivers dump the platform tree in the same form for comparison.
    pub fn a11y_tree(&self) -> String {
        let mut out = String::new();
        let mut windows: Vec<(&WindowId, &FakeWindow)> =
            self.windows.iter().filter(|(_, w)| w.open).collect();
        windows.sort_by_key(|(id, _)| **id);
        for (id, window) in windows {
            let _ = writeln!(out, "window {:?}", window.title);
            self.a11y_children(NativeParent::Window(*id), 1, &mut out);
        }
        out
    }

    fn a11y_children(&self, parent: NativeParent, depth: usize, out: &mut String) {
        for &id in self.children.get(&parent).map(Vec::as_slice).unwrap_or(&[]) {
            let w = &self.widgets[&id];
            // A shape without an accessible name is decoration.
            if w.hidden || w.a11y_hidden || (w.kind == WidgetKind::Shape && w.a11y_label.is_none())
            {
                continue;
            }
            // A presentational surface (an explicit `Group` role, no name, no
            // behaviour: themed chrome around a native editor) is not an
            // element; its content is listed in its place.
            if w.is_presentational() {
                self.a11y_children(NativeParent::SurfaceContent(id), depth, out);
                continue;
            }
            // A table with list semantics is a list (`WAVE6.md` §3.6).
            let list = w.kind == WidgetKind::Table
                && self.tables.get(&id).is_some_and(|t| {
                    t.model
                        .as_ref()
                        .is_none_or(|m| m.semantics == crate::protocol::TableSemantics::List)
                });
            let role = if list {
                AccessibilityRole::List
            } else {
                w.role()
            };
            let _ = write!(out, "{}{}", "  ".repeat(depth), role.name());
            if let Some(name) = w.accessible_name() {
                let _ = write!(out, " {name:?}");
            }
            if let Some(test_id) = &w.a11y_identifier {
                let _ = write!(out, " id={test_id:?}");
            }
            // A surface with a control's role (a themed control) carries
            // that control's value in the same props.
            match w.value_kind() {
                WidgetKind::TextInput | WidgetKind::TextArea => {
                    let _ = write!(out, " value={:?}", w.text);
                }
                WidgetKind::SecureInput => {
                    let _ = write!(out, " value=\"{}\"", "•".repeat(w.text.chars().count()));
                }
                WidgetKind::Slider | WidgetKind::NumberInput => match &w.wave6.range {
                    Some(range) => {
                        let _ = write!(out, " value={}", range.value);
                        if let Some(words) = range.words() {
                            let _ = write!(out, " value-text={words:?}");
                        }
                    }
                    None => {
                        let _ = write!(out, " value={}", w.value);
                    }
                },
                WidgetKind::ProgressBar if w.indeterminate => {
                    let _ = write!(out, " value=indeterminate");
                }
                WidgetKind::ProgressBar => {
                    let _ = write!(out, " value={}", w.value);
                }
                WidgetKind::Checkbox | WidgetKind::Switch if w.checked => {
                    let _ = write!(out, " checked");
                }
                // A group's or a native picker's value in words
                // (`Prop::Text`).
                WidgetKind::Surface | WidgetKind::DatePicker | WidgetKind::ColorWell
                    if !w.text.is_empty() =>
                {
                    let _ = write!(out, " value={:?}", w.text);
                }
                WidgetKind::Select | WidgetKind::RadioGroup => {
                    let item = w.items.get(w.selected).map_or("", String::as_str);
                    let _ = write!(out, " selected={item:?}");
                }
                _ => {}
            }
            if !w.placeholder.is_empty()
                && matches!(w.kind, WidgetKind::TextInput | WidgetKind::SecureInput)
            {
                let _ = write!(out, " placeholder={:?}", w.placeholder);
            }
            if let Some(help) = &w.a11y_help {
                let _ = write!(out, " help={help:?}");
            }
            if !w.enabled {
                let _ = write!(out, " disabled");
            }
            if w.chrome.a11y_selected {
                let _ = write!(out, " selected");
            }
            if w.chrome.a11y_required {
                let _ = write!(out, " required");
            }
            // A surface given a control's role (a themed control) is
            // focusable as that control is; only a plain surface says so.
            let control_role = w.a11y_role.is_some_and(|r| r.is_interactive());
            if w.kind == WidgetKind::Surface && w.focusable && !control_role {
                let _ = write!(out, " focusable");
            }
            if self.focused == Some(id) {
                let _ = write!(out, " focused");
            }
            out.push('\n');
            // A table's rows, built or not, with its hosted views in their
            // cells.
            if w.kind == WidgetKind::Table {
                self.a11y_table_rows(id, depth + 1, out);
                continue;
            }
            for content in self.content_parents(id) {
                if !self.parent_hides(content) {
                    self.a11y_children(content, depth + 1, out);
                }
            }
        }
    }
}

/// Menus, alerts, file dialogs, pointer input, the environment and
/// animation (WS-1 Phase C): queries and simulated interactions.
impl HeadlessUi {
    /// Check a menu the core sent: every item id is new (ids are never
    /// reused), with no duplicates within the menu.
    fn check_new_menu(&mut self, menu: &NativeMenu) {
        self.check_menu_presentation(menu.presentation, &menu.title);
        fn same(menu: &NativeMenu) -> bool {
            menu.entries.iter().all(|e| match e {
                crate::protocol::NativeMenuEntry::Submenu(sub) => {
                    sub.presentation == menu.presentation && same(sub)
                }
                _ => true,
            })
        }
        assert!(
            same(menu),
            "menu {:?}: a submenu is drawn as its parent is",
            menu.title
        );
        for item in menu.items() {
            assert!(
                self.menu_ids_seen.insert(item.id),
                "menu item id {:?} ({:?}) was sent before; ids are never reused",
                item.id,
                item.title
            );
            assert!(
                item.role.is_some() || item.action,
                "menu item {:?} has neither a role nor an action",
                item.title
            );
        }
    }

    /// A menu's (or a toolbar overflow's) presentation as the core must
    /// send it: decided, and `Drawn` only with `drawn_menus`.
    pub(crate) fn check_menu_presentation(
        &self,
        presentation: crate::protocol::MenuPresentation,
        what: &str,
    ) {
        use crate::protocol::MenuPresentation as P;
        assert!(
            matches!(presentation, P::Native | P::Drawn),
            "menu {what:?}: the core decides what {presentation:?} means"
        );
        assert!(
            presentation != P::Drawn || self.core.capabilities().drawn_menus,
            "menu {what:?} drawn without `drawn_menus`"
        );
    }

    /// The menu bar item reached by `path`: a menu title, then submenu
    /// titles, then the item's title (`&["File", "Export", "PDF…"]`).
    pub fn menu_item(&self, path: &[&str]) -> Option<&NativeMenuItem> {
        find_by_path(self.menu_bar.as_deref()?, path)
    }

    /// The window a menu bar action targets: the focused widget's window,
    /// else the first open window.
    pub fn key_window(&self) -> Option<WindowId> {
        if let Some(id) = self.focused.filter(|id| self.widgets.contains_key(id)) {
            return Some(self.window_of(id));
        }
        let mut open: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, w)| w.open)
            .map(|(id, _)| *id)
            .collect();
        open.sort();
        open.first().copied()
    }

    /// The user opens a menu of the bar: `MenuBarShown`. Until
    /// [`close_menu_bar`](Self::close_menu_bar) or a choice, what is on
    /// screen stays as it is now, whatever the app does to its menus.
    pub fn open_menu_bar(&mut self) {
        if self.open_bar.is_some() {
            return;
        }
        let Some(bar) = self.menu_bar.clone() else {
            return;
        };
        let first = bar.iter().flat_map(NativeMenu::items).next().map(|i| i.id);
        self.open_bar = Some(bar);
        if let Some(item) = first {
            self.event(Event::MenuBarShown { item });
        }
    }

    /// The menu the user opened closes, with no choice or after its
    /// choice was reported, as a backend says with
    /// [`UiCore::menu_bar_closed`].
    pub fn close_menu_bar(&mut self) {
        if self.open_bar.take().is_some() {
            let batch = self.core.menu_bar_closed();
            self.apply(batch);
        }
    }

    /// Simulate the user choosing a menu bar item by its path (see
    /// [`HeadlessUi::menu_item`]): from the menu that is open, as it
    /// opened, or opening it first. The menu then closes. A disabled item
    /// does nothing. Returns why nothing happened, if nothing did.
    pub fn choose_menu_item(&mut self, path: &[&str]) -> Result<(), String> {
        let bar = self.open_bar.as_deref().or(self.menu_bar.as_deref());
        let item = bar
            .and_then(|bar| find_by_path(bar, path))
            .cloned()
            .ok_or_else(|| format!("no menu bar item {path:?}"))?;
        if !item.enabled {
            return Err(format!("menu item {path:?} is disabled"));
        }
        self.open_menu_bar();
        let window = self.key_window();
        self.activate_menu_item(&item, window);
        self.close_menu_bar();
        Ok(())
    }

    /// Activate an enabled menu item: report `MenuAction` when the app
    /// handles it, otherwise perform its role's standard behaviour. Of the
    /// standard behaviours, headless models those that reach the core
    /// (Quit and Close Window ask to close windows) and those a window can
    /// refuse (Minimise, Zoom); the rest act on native state headless does
    /// not have (the clipboard, window order).
    fn activate_menu_item(&mut self, item: &NativeMenuItem, window: Option<WindowId>) {
        if item.action {
            self.event(Event::MenuAction {
                item: item.id,
                window,
            });
            return;
        }
        match item.role {
            // A backend with `quit_requests` hands the whole quit to the
            // core, which quits whatever the last-window policy.
            Some(MenuRole::Quit) if self.core.capabilities().quit_requests => {
                self.event(Event::QuitRequested);
            }
            Some(MenuRole::Quit) => {
                let mut open: Vec<WindowId> = self
                    .windows
                    .iter()
                    .filter(|(_, w)| w.open)
                    .map(|(id, _)| *id)
                    .collect();
                open.sort();
                for window in open {
                    if self.windows[&window].open && !self.quit {
                        self.request_close(window);
                    }
                }
            }
            Some(MenuRole::CloseWindow) => {
                if let Some(window) = window.filter(|w| self.windows[w].open) {
                    self.request_close(window);
                }
            }
            Some(MenuRole::Minimize) => {
                if let Some(window) = window {
                    self.minimize(window);
                }
            }
            Some(MenuRole::Zoom) => {
                if let Some(window) = window {
                    self.zoom(window);
                }
            }
            _ => {}
        }
    }

    /// Simulate the user asking for a context menu on `id` at `(x, y)`
    /// (relative to its frame). Nothing happens unless the widget has
    /// `Prop::ContextMenu`; the menu the core answers with is then
    /// [`HeadlessUi::context_menu`]. Returns whether it was requested.
    pub fn request_context_menu(&mut self, id: WidgetId, x: f32, y: f32) -> bool {
        let w = self.widgets.get(&id).expect("unknown widget");
        if !w.context_menu || self.is_hidden(id) {
            return false;
        }
        self.context_menu = None;
        self.event(Event::ContextMenuRequested { id, x, y });
        true
    }

    /// The item of the context menu on screen reached by `path` (submenu
    /// titles, then the item's title).
    pub fn context_menu_item(&self, path: &[&str]) -> Option<&NativeMenuItem> {
        find_in_menu(&self.context_menu.as_ref()?.menu, path)
    }

    /// Simulate the user choosing an item of the context menu on screen,
    /// which closes it. A disabled item does nothing (and the menu stays).
    pub fn choose_context_menu_item(&mut self, path: &[&str]) -> Result<(), String> {
        let item = self
            .context_menu_item(path)
            .cloned()
            .ok_or_else(|| format!("no context menu item {path:?}"))?;
        if !item.enabled {
            return Err(format!("context menu item {path:?} is disabled"));
        }
        let shown = self.context_menu.take().expect("menu on screen");
        let window = self.window_of(shown.widget);
        self.activate_menu_item(&item, Some(window));
        // An item the platform performs itself reports no action, so the
        // menu's end is reported instead.
        if !item.action && self.widgets.contains_key(&shown.widget) {
            self.event(Event::ContextMenuClosed {
                id: shown.widget,
                opening: shown.opening,
            });
        }
        Ok(())
    }

    /// Simulate the user dismissing the context menu (Escape, a click
    /// elsewhere): it closes and reports `ContextMenuClosed`.
    pub fn dismiss_context_menu(&mut self) {
        if let Some(shown) = self.context_menu.take() {
            self.event(Event::ContextMenuClosed {
                id: shown.widget,
                opening: shown.opening,
            });
        }
    }

    /// Complete an alert as the user would: `Some(index)` chooses a
    /// button, `None` closes it without one.
    ///
    /// The user can answer only an alert that takes input
    /// ([`HeadlessUi::alert_takes_input`]): completing one that still waits
    /// for another, or that an alert blocking the whole app blocks, panics.
    /// (Use [`HeadlessUi::deliver`] to model a backend that reports out of
    /// order.)
    pub fn complete_alert(&mut self, id: u64, button: Option<usize>) {
        assert!(self.alerts.contains_key(&id), "no alert {id} on screen");
        if !self.alert_takes_input(id) {
            let state = match self.alert_is_on_screen(id) {
                true => "blocked by",
                false => "queued behind",
            };
            let window = self.alerts[&id].window;
            let front = self.app_alert().or_else(|| self.front_alert_in(window));
            panic!(
                "alert {id} in {window:?} is {state} alert {front:?}; only the front alert can be answered"
            );
        }
        let alert = self.alerts.remove(&id).expect("alert on screen");
        assert!(
            button.is_none_or(|b| b < alert.buttons.len()),
            "alert {id} has {} buttons, not {button:?}",
            alert.buttons.len()
        );
        self.event(Event::AlertCompleted {
            id,
            button,
            suppressed: alert.suppression.is_some_and(|s| s.checked),
        });
    }

    /// Flip the suppression checkbox of alert `id`, as the user would.
    /// Panics when the alert takes no input or has no checkbox.
    pub fn toggle_alert_suppression(&mut self, id: u64) {
        assert!(self.alert_takes_input(id), "alert {id} takes no input");
        let checkbox = self
            .alerts
            .get_mut(&id)
            .and_then(|alert| alert.suppression.as_mut())
            .unwrap_or_else(|| panic!("alert {id} has no suppression checkbox"));
        checkbox.checked = !checkbox.checked;
    }

    /// The button a plain key chooses on alert `id`, as every backend
    /// answers it: Return its first `Default`-role button, Escape its
    /// first `Cancel`-role button. `None` for any other key, or when the
    /// alert has no button with that role.
    pub fn alert_button_for_key(&self, id: u64, key: Key) -> Option<usize> {
        let alert = self
            .alerts
            .get(&id)
            .unwrap_or_else(|| panic!("no alert {id} on screen"));
        let role = match key {
            Key::Enter => ButtonRole::Default,
            Key::Escape => ButtonRole::Cancel,
            _ => return None,
        };
        alert.buttons.iter().position(|b| b.role == role)
    }

    /// Press a plain key in alert `id`, the front alert of its window.
    /// Return chooses the `Default`-role button and Escape the
    /// `Cancel`-role button ([`HeadlessUi::alert_button_for_key`]). Escape
    /// on an alert with no Cancel-role button closes it without one
    /// (`None`), as the platforms that let Escape close such an alert do.
    /// Returns whether the key ended the alert; Return with no default
    /// button, or another key, leaves it up.
    pub fn press_alert_key(&mut self, id: u64, key: Key) -> bool {
        match (key, self.alert_button_for_key(id, key)) {
            (_, Some(button)) => self.complete_alert(id, Some(button)),
            (Key::Escape, None) => self.complete_alert(id, None),
            _ => return false,
        }
        true
    }

    /// Dismiss alert `id` as a user does, with Escape: its `Cancel`-role
    /// button if it has one, otherwise closed without a button. This is
    /// the contract on every backend ("Alerts" in BACKEND_CONTRACT.md);
    /// [`HeadlessUi::complete_alert`] with `None` models the other ways an
    /// alert closes without a button.
    pub fn dismiss_alert(&mut self, id: u64) {
        self.press_alert_key(id, Key::Escape);
    }

    /// The front alert on screen in `window` (see
    /// [`HeadlessUi::front_alert_in`]).
    pub fn front_alert(&self, window: WindowId) -> Option<u64> {
        self.front_alert_in(Some(window))
    }

    /// The front alert on screen in `window`, or, for `None`, among the
    /// alerts with no window: the blocking one, else the
    /// [`AlertBehavior::NonBlocking`] one.
    pub fn front_alert_in(&self, window: Option<WindowId>) -> Option<u64> {
        let earliest = |blocking: bool| {
            self.alerts
                .iter()
                .filter(|(id, _)| self.alerts_shown.contains(id))
                .filter(|(_, a)| a.window == window && a.blocks() == blocking)
                .map(|(id, _)| *id)
                .min()
        };
        earliest(true).or_else(|| earliest(false))
    }

    /// Whether alert `id` is on screen rather than waiting for its turn
    /// ("Alerts", `docs/BACKEND_CONTRACT.md`). Nothing new shows while an
    /// alert that blocks the whole app is up. Otherwise a blocking alert
    /// waits for the blocking ones of its window before it (or, with no
    /// window, of those with none), and a [`AlertBehavior::NonBlocking`]
    /// one for every one before it. One on screen stays there until it is
    /// answered, blocked meanwhile or not.
    pub fn alert_is_on_screen(&self, id: u64) -> bool {
        self.alerts.contains_key(&id) && self.alerts_shown.contains(&id)
    }

    /// Whether the user can answer alert `id`: it is on screen, and no
    /// other alert that blocks the whole app is.
    pub fn alert_takes_input(&self, id: u64) -> bool {
        self.alert_is_on_screen(id) && self.app_alert().is_none_or(|app| app == id)
    }

    /// The alert on screen that blocks the whole app; never two.
    fn app_alert(&self) -> Option<u64> {
        let mut shown = self.alerts_shown.iter().copied();
        shown.find(|id| self.alerts.get(id).is_some_and(PendingAlert::blocks_app))
    }

    /// Show every alert whose turn has come, in the order asked.
    fn present_alerts(&mut self) {
        let alerts = &self.alerts;
        self.alerts_shown.retain(|id| alerts.contains_key(id));
        while self.app_alert().is_none() {
            let waits = |id: u64, alert: &PendingAlert| {
                self.alerts.iter().any(|(&other, a)| {
                    other < id && a.window == alert.window && (a.blocks() || !alert.blocks())
                })
            };
            let ready = self
                .alerts
                .iter()
                .filter(|(id, a)| !self.alerts_shown.contains(id) && !waits(**id, a))
                .map(|(id, _)| *id)
                .min();
            let Some(id) = ready else { break };
            self.alerts_shown.insert(id);
        }
    }

    /// Whether an alert on screen keeps the user from using `window` (the
    /// modality rule in "Alerts", `docs/BACKEND_CONTRACT.md`): an
    /// [`AlertBehavior::Block`] alert of that window or of none, or a
    /// [`AlertBehavior::BlockApp`] alert of any. One that still waits
    /// blocks nothing. Headless still delivers whatever a test sends; this
    /// is what a backend would refuse.
    pub fn alert_blocks_window(&self, window: WindowId) -> bool {
        self.alerts_shown
            .iter()
            .filter_map(|id| self.alerts.get(id))
            .any(|a| a.blocks_app() || (a.blocks() && a.window == Some(window)))
    }

    /// Whether an alert keeps the user from opening the app's status-item
    /// menus: never, whatever alerts are up (the modality rule in
    /// "Alerts", `docs/BACKEND_CONTRACT.md`). Here so the rule has a
    /// reference to test against.
    pub fn alert_blocks_status_menus(&self) -> bool {
        false
    }

    /// The single alert on screen; panics if there are none or several.
    pub fn only_alert(&self) -> (u64, &PendingAlert) {
        assert_eq!(self.alerts.len(), 1, "expected exactly one alert");
        let (id, alert) = self.alerts.iter().next().expect("one alert");
        (*id, alert)
    }

    /// Report new platform settings (only when they changed, as a backend
    /// does).
    pub fn set_environment(&mut self, environment: Environment) {
        if self.environment == environment {
            return;
        }
        self.environment = environment;
        self.event(Event::EnvironmentChanged(environment));
    }

    /// Every change applied inside a `Transaction` so far, in order: what a
    /// native backend would have animated.
    pub fn animations(&self) -> &[AnimatedChange] {
        &self.animations
    }

    /// Return and forget the animated changes recorded so far.
    pub fn take_animations(&mut self) -> Vec<AnimatedChange> {
        std::mem::take(&mut self.animations)
    }

    /// Scroll the `Scroll` widget `scroll` so the point `(x, y)` of its
    /// content is at its viewport's top-left corner, as the user would
    /// (clamped to the content, which reports nothing to the core: native
    /// scroll views do not either). The core reads it back through
    /// [`NativeGeometry::scroll_offset`]; [`HeadlessUi::absolute_frame`] and
    /// hit testing follow it.
    pub fn scroll_to(&mut self, scroll: WidgetId, x: f32, y: f32) {
        let w = self
            .widgets
            .get(&scroll)
            .unwrap_or_else(|| panic!("scroll_to for unknown widget {scroll}"));
        assert_eq!(w.kind, WidgetKind::Scroll, "scroll_to on a {:?}", w.kind);
        let (cw, ch) = w.scroll_content.unwrap_or((0.0, 0.0));
        let x = x.clamp(0.0, (cw - w.frame.width).max(0.0));
        let y = y.clamp(0.0, (ch - w.frame.height).max(0.0));
        self.scroll_offsets.borrow_mut().insert(scroll, (x, y));
    }

    /// How far `scroll` is scrolled ([`HeadlessUi::scroll_to`]), or a table as
    /// [`NativeGeometry::scroll_offset`] has it; `(0, 0)`
    /// until it is.
    pub fn scroll_offset(&self, scroll: WidgetId) -> (f32, f32) {
        self.scroll_offsets
            .borrow()
            .get(&scroll)
            .copied()
            .unwrap_or((0.0, 0.0))
    }

    /// A widget's frame in its window's content coordinates, less the
    /// offset of every scroll view it is in ([`HeadlessUi::scroll_to`]).
    pub fn absolute_frame(&self, id: WidgetId) -> Rect {
        let w = &self.widgets[&id];
        let mut frame = w.frame;
        let mut parent = w.parent;
        while let Some(p) = parent.container() {
            let pw = &self.widgets[&p];
            let (ox, oy) = self.content_origin(parent);
            frame.x += pw.frame.x + ox;
            frame.y += pw.frame.y + oy;
            parent = pw.parent;
        }
        frame
    }

    /// The widget that receives a pointer press at `(x, y)` in `window`:
    /// the topmost visible widget there that takes pointer input. Native
    /// controls take it; a surface or shape takes it when it reports
    /// pointer events or is clickable; labels, images, dividers, progress
    /// bars, scroll views and other surfaces and shapes let it through to
    /// what is beneath. Later siblings are above earlier ones, and content
    /// above its surface.
    pub fn hit_test(&self, window: WindowId, x: f32, y: f32) -> Option<WidgetId> {
        self.hit_in(NativeParent::Window(window), x, y)
    }

    fn hit_in(&self, parent: NativeParent, x: f32, y: f32) -> Option<WidgetId> {
        let children = self.children.get(&parent).map(Vec::as_slice).unwrap_or(&[]);
        for &id in children.iter().rev() {
            let w = &self.widgets[&id];
            if w.hidden {
                continue;
            }
            let f = self.absolute_frame(id);
            if !(x >= f.x && x < f.x + f.width && y >= f.y && y < f.y + f.height) {
                continue;
            }
            let content = match y < f.y + self.header_of(id) {
                true => Vec::new(),
                false => self.content_parents(id),
            };
            let hit = content
                .into_iter()
                .rev()
                .filter(|c| !self.parent_hides(*c))
                .find_map(|c| self.hit_in(c, x, y));
            if hit.is_some() {
                return hit;
            }
            let takes_pointer = match w.kind {
                WidgetKind::Surface | WidgetKind::Shape => {
                    !w.pointer_events.is_empty() || w.clickable
                }
                WidgetKind::Label
                | WidgetKind::Image
                | WidgetKind::Divider
                | WidgetKind::ProgressBar
                | WidgetKind::Scroll => false,
                _ => true,
            };
            if takes_pointer {
                return Some(id);
            }
        }
        None
    }

    /// Simulate pressing `button` at `(x, y)` in `window`'s content
    /// coordinates: a single press with no modifiers. See
    /// [`HeadlessUi::pointer_down_with`].
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        button: PointerButton,
    ) -> Option<WidgetId> {
        self.pointer_down_with(window, x, y, button, Modifiers::NONE, 1)
    }

    /// Simulate a press. The widget under the pointer ([`HeadlessUi::hit_test`])
    /// gets `Down` if it reports [`PointerMask::PRESS`], and then holds the
    /// capture until the `Up` of the same button: moves and the `Up` go to
    /// it wherever the pointer is. A press while another button holds the
    /// capture is ignored. A disabled widget takes the press and nothing comes
    /// of it, as in a real window. A primary press on a table's row focuses the
    /// table, and one on a text field in a cell focuses the field. Returns
    /// the widget under the pointer.
    pub fn pointer_down_with(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: Modifiers,
        click_count: u32,
    ) -> Option<WidgetId> {
        let row_modifiers = modifiers;
        let modifiers = self.platform_modifiers(modifiers);
        if !self.buttons_down.contains(&button) {
            self.buttons_down.push(button);
        }
        if self.capture.is_some() {
            return None;
        }
        if button == PointerButton::Primary {
            // Whatever an earlier press left goes with this one.
            self.press_target = None;
            self.press_row = None;
        }
        let target = self.hit_test(window, x, y)?;
        if !self.widgets[&target].enabled {
            return Some(target);
        }
        if button == PointerButton::Primary {
            self.press_target = Some(target);
            // On macOS a Control-click is the context menu's, as in a list.
            let menu_click = self.core.keyboard_platform() == crate::theme::Platform::MacOS
                && modifiers.contains(Modifiers::CONTROL);
            if !menu_click {
                self.press_row = self.row_press(target, (x, y), row_modifiers, click_count);
                if self.press_row.is_some() || self.is_hosted_text(target) {
                    self.focus(target);
                }
            }
        }
        // The focus may have changed anything.
        let reports = |w: &FakeWidget| w.pointer_events.contains(PointerMask::PRESS);
        if !self.widgets.get(&target).is_some_and(reports) {
            return Some(target);
        }
        let (lx, ly) = self.local(target, x, y);
        self.capture = Some(Capture {
            widget: target,
            button,
            click_count,
            last: (lx, ly),
            over: false,
        });
        self.event(Event::Pointer(
            PointerEvent::new(target, PointerPhase::Down, lx, ly)
                .button(Some(button))
                .modifiers(modifiers)
                .click_count(click_count),
        ));
        Some(target)
    }

    /// Simulate moving the pointer to `(x, y)` in `window`. During a
    /// capture, the capturing widget gets `Move` if it reports
    /// [`PointerMask::DRAG`]; otherwise the widget under the pointer gets
    /// it if it reports [`PointerMask::HOVER`].
    pub fn pointer_move(&mut self, window: WindowId, x: f32, y: f32) {
        if let Some(mut capture) = self.capture {
            let (lx, ly) = self.local(capture.widget, x, y);
            capture.last = (lx, ly);
            self.capture = Some(capture);
            if self.widgets[&capture.widget]
                .pointer_events
                .contains(PointerMask::DRAG)
            {
                self.event(Event::Pointer(
                    PointerEvent::new(capture.widget, PointerPhase::Move, lx, ly)
                        .button(Some(capture.button)),
                ));
            }
            return;
        }
        // Hover reports only while no button is down.
        if !self.buttons_down.is_empty() {
            return;
        }
        let Some(target) = self.hit_test(window, x, y) else {
            return;
        };
        if self.widgets[&target]
            .pointer_events
            .contains(PointerMask::HOVER)
        {
            let (lx, ly) = self.local(target, x, y);
            self.event(Event::Pointer(PointerEvent::new(
                target,
                PointerPhase::Move,
                lx,
                ly,
            )));
        }
    }

    /// Simulate releasing `button` at `(x, y)` in `window`. The capturing
    /// widget gets `Up` (with the press's click count) and the capture
    /// ends. A clickable surface that the press started on then reports
    /// `Clicked` if the pointer is still over it, as the native control
    /// would, and a table's row is clicked if the release hits that row too:
    /// selected, and activated as the model's `RowActivation` says.
    pub fn pointer_up(&mut self, window: WindowId, x: f32, y: f32, button: PointerButton) {
        self.buttons_down.retain(|b| *b != button);
        if let Some(capture) = self.capture.filter(|c| c.button == button) {
            self.capture = None;
            let (lx, ly) = self.local(capture.widget, x, y);
            self.event(Event::Pointer(
                PointerEvent::new(capture.widget, PointerPhase::Up, lx, ly)
                    .button(Some(button))
                    .click_count(capture.click_count),
            ));
        }
        if button != PointerButton::Primary {
            return;
        }
        let press_row = self.press_row.take();
        if let Some(pressed) = self.press_target.take() {
            let over = self.widgets.contains_key(&pressed) && {
                let f = self.absolute_frame(pressed);
                x >= f.x && x < f.x + f.width && y >= f.y && y < f.y + f.height
            };
            let clickable = over
                && self.window_of(pressed) == window
                && self.widgets[&pressed].kind == WidgetKind::Surface
                && self.widgets[&pressed].clickable
                && self.widgets[&pressed].enabled
                && !self.is_hidden(pressed);
            if clickable {
                self.event(Event::Clicked { id: pressed });
            }
            // A table takes the click itself: it selects, and activates. It
            // must be what the release hits too, in this window: not a
            // control in the row, nor something above the table.
            if let Some(press) = press_row {
                if self.hit_test(window, x, y) == Some(pressed) {
                    self.release_row(press, (x, y));
                }
            }
        }
    }

    /// Simulate the system taking the pointer away (the window lost key
    /// status, a gesture began): the capturing widget gets `Cancel`.
    pub fn pointer_cancel(&mut self) {
        self.press_target = None;
        self.press_row = None;
        self.buttons_down.clear();
        if let Some(capture) = self.capture.take() {
            let (x, y) = capture.last;
            self.event(Event::Pointer(
                PointerEvent::new(capture.widget, PointerPhase::Cancel, x, y)
                    .button(Some(capture.button)),
            ));
        }
    }

    /// The widget holding the pointer capture.
    pub fn pointer_capture(&self) -> Option<WidgetId> {
        self.capture.map(|c| c.widget)
    }

    /// `(x, y)` in window coordinates, relative to `id`'s frame.
    fn local(&self, id: WidgetId, x: f32, y: f32) -> (f32, f32) {
        let f = self.absolute_frame(id);
        (x - f.x, y - f.y)
    }
}

/// Keys a focused text-entry control consumes:
/// * typing: plain or shifted characters, and Space;
/// * caret movement and deletion with **any** modifiers: the arrows, Home,
///   End, Page Up/Down, Backspace and Delete (Command/Option-arrow on
///   macOS, Control-arrow elsewhere, word and line deletion, extending the
///   selection with Shift);
/// * the primary-modifier editing shortcuts select all, copy, paste, cut,
///   undo and redo (A, C, V, X, Z with or without Shift, and Y off Apple
///   platforms);
/// * on Linux, Control-Shift-U, which starts GTK's Unicode entry;
/// * on Apple platforms, the Control (Emacs-style) text bindings: A, B, D,
///   E, F, H, K, N, O, P, T, V and Y.
fn is_editing_key(key: Key, modifiers: Modifiers, platform: crate::theme::Platform) -> bool {
    let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
    let primary = Modifiers::primary_for(platform);
    let apple = platform == crate::theme::Platform::MacOS;
    match key {
        Key::Character(_) if shift_only => true,
        Key::Character(c) => {
            let editing = (modifiers == primary || modifiers == (primary | Modifiers::SHIFT))
                && (matches!(c, 'a' | 'c' | 'v' | 'x' | 'z') || (!apple && c == 'y'));
            let emacs = apple
                && modifiers == Modifiers::CONTROL
                && matches!(
                    c,
                    'a' | 'b' | 'd' | 'e' | 'f' | 'h' | 'k' | 'n' | 'o' | 'p' | 't' | 'v' | 'y'
                );
            let unicode_entry = platform == crate::theme::Platform::Linux
                && modifiers == (primary | Modifiers::SHIFT)
                && c == 'u';
            editing || emacs || unicode_entry
        }
        Key::Space => shift_only,
        Key::Backspace
        | Key::Delete
        | Key::ArrowLeft
        | Key::ArrowRight
        | Key::ArrowUp
        | Key::ArrowDown
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown => true,
        _ => false,
    }
}

fn apply_prop(w: &mut FakeWidget, prop: Prop) {
    match prop {
        // The marked-text guard: a programmatic Text never lands while the
        // user is composing. The core holds such writes itself once it
        // knows; this covers one sent before the core saw the composition
        // start. It is discarded when the composition ends.
        Prop::Text(t) if w.composing => w.deferred_text = Some(t),
        Prop::Text(t) => {
            // Controlled-input contract: equal text must not disturb state.
            // The fake tracks it plainly; native backends guard the caret.
            w.text_selection = w.end_of_text(&t);
            w.text = t;
            w.deferred_text = None;
        }
        Prop::Placeholder(p) => w.placeholder = p,
        Prop::Checked(c) => w.checked = c,
        // NumberInput values are range-clamped on application (reference
        // behavior; native spin controls do the same). Sliders and progress
        // bars record as-is. Neither ever emits.
        Prop::Value(v) => {
            w.value = if w.kind == WidgetKind::NumberInput {
                // Never `f64::clamp`: a client may send max below min.
                crate::protocol::clamp_to_range(v, w.min, w.max)
            } else {
                v
            };
        }
        Prop::Range { min, max } => {
            w.min = min;
            w.max = max;
            if w.kind == WidgetKind::NumberInput {
                w.value = crate::protocol::clamp_to_range(w.value, min, max);
            }
        }
        Prop::Enabled(e) => w.enabled = e,
        Prop::FontSize(s) => w.font_size = Some(s),
        Prop::Bold(b) => w.bold = b,
        // The contract assigns TextColor to labels; other kinds ignore it.
        Prop::TextColor(color) if w.kind == WidgetKind::Label => {
            w.text_color = color.map(|c| c.placeholder_rgba());
        }
        Prop::TextColor(_) => {}
        Prop::Wrap(wr) => w.wrap = wr,
        Prop::Align(a) => w.align = a,
        Prop::Source(s) => {
            w.source = s;
            w.symbol = None;
        }
        Prop::Symbol(s) => {
            w.source.clear();
            w.symbol = Some(s);
        }
        // Headless resolves system colours through the static placeholder
        // table, so assertions compare concrete sRGB values.
        Prop::ImageTint(color) => w.image_tint = Some(color.placeholder_rgba()),
        Prop::Fit(f) => w.fit = f,
        Prop::Indeterminate(i) => w.indeterminate = i,
        // Reference implementation of the Select/RadioGroup clamping
        // contract: keep the selection when still in range, clamp otherwise,
        // emit nothing.
        Prop::Items(items) => {
            w.items = items;
            w.selected = w.selected.min(w.items.len().saturating_sub(1));
        }
        Prop::Selected(i) => {
            w.selected = i.min(w.items.len().saturating_sub(1));
        }
        Prop::Step(s) => w.step = s,
        Prop::Background(v) => w.background = Some(v.placeholder_rgba()),
        Prop::BorderColor(v) => w.border_color = Some(v.placeholder_rgba()),
        Prop::BorderWidth(v) => w.border_width = v,
        Prop::CornerRadius(v) => {
            w.corner_radius = v;
            w.corner_radii = CornerRadii::all(v);
        }
        Prop::Material(v) => w.material = v,
        Prop::FontFamily(v) => w.font_family = v,
        Prop::Figures(v) => w.figures = v,
        // Native resource hints; headless interaction helpers dispatch
        // through the core's registered handlers directly. Clickable is
        // recorded because it makes a surface interactive for accessibility.
        Prop::Clickable(v) => w.clickable = v,
        Prop::Hoverable(_) => {}
        Prop::AccessibilityLabel(v) => w.a11y_label = non_empty(v),
        Prop::AccessibilityHelp(v) => w.a11y_help = non_empty(v),
        Prop::AccessibilityRole(v) => w.a11y_role = Some(v),
        Prop::AccessibilityHidden(v) => w.a11y_hidden = v,
        Prop::AccessibilityIdentifier(v) => w.a11y_identifier = non_empty(v),
        Prop::Hidden(v) => w.hidden = v,
        Prop::Focusable(v) => w.focusable = v,
        Prop::KeyEquivalent(v) => w.key_equivalent = Some(v),
        Prop::ButtonRole(v) => w.button_role = v,
        Prop::ButtonStyle(v) => w.button_style = v,
        Prop::ControlSize(v) => w.control_size = v,
        Prop::Tooltip(v) => w.tooltip = non_empty(v),
        Prop::LineLimit(v) => w.line_limit = v,
        Prop::Truncation(v) => w.truncation = v,
        Prop::Selectable(v) => w.selectable = v,
        // The presentation primitives are validated: the core must only
        // send them to the kinds they apply to, with sane values.
        Prop::ContextMenu(v) => w.context_menu = v,
        Prop::PointerEvents(mask) => {
            expect_kind(
                w,
                "PointerEvents",
                // A cell grid takes them too (`BACKEND_CONTRACT.md`).
                &[WidgetKind::Surface, WidgetKind::Shape, WidgetKind::CellGrid],
            );
            w.pointer_events = mask;
        }
        Prop::Cursor(v) => w.cursor = v,
        Prop::Shadow(shadow) => {
            expect_kind(w, "Shadow", &[WidgetKind::Surface]);
            if let Some(s) = &shadow {
                assert!(s.is_valid(), "invalid shadow {s:?}");
            }
            w.shadow = shadow.map(|mut s| {
                s.color = s.color.placeholder_rgba().into();
                s
            });
        }
        Prop::Opacity(v) => {
            expect_kind(w, "Opacity", &[WidgetKind::Surface, WidgetKind::Shape]);
            assert!((0.0..=1.0).contains(&v), "opacity {v} outside 0..=1");
            w.opacity = v;
        }
        Prop::CornerRadii(radii) => {
            expect_kind(w, "CornerRadii", &[WidgetKind::Surface]);
            assert!(radii.is_valid(), "invalid corner radii {radii:?}");
            w.corner_radii = radii;
        }
        Prop::Path(path) => {
            expect_kind(w, "Path", &[WidgetKind::Shape]);
            if let Err(problem) = path.validate() {
                panic!("invalid shape path: {problem}");
            }
            w.path = Some(path);
        }
        Prop::Fill(fill) => {
            expect_kind(w, "Fill", &[WidgetKind::Shape]);
            w.fill = fill.map(|c| c.placeholder_rgba());
        }
        Prop::Stroke(stroke) => {
            expect_kind(w, "Stroke", &[WidgetKind::Shape]);
            if let Some(s) = &stroke {
                assert!(s.is_valid(), "invalid stroke {s:?}");
            }
            w.stroke = stroke.map(|mut s| {
                s.color = s.color.placeholder_rgba().into();
                s
            });
        }
        // WS-1 Phase D's props (`headless/chrome.rs`).
        other => chrome::apply_prop(w, other),
    }
}

/// Panic unless `w` is one of `kinds`: the core never sends a presentation
/// prop to a kind it does not apply to.
fn expect_kind(w: &FakeWidget, prop: &str, kinds: &[WidgetKind]) {
    assert!(
        kinds.contains(&w.kind),
        "{prop} sent to a {:?}; it applies to {kinds:?}",
        w.kind
    );
}

/// Props a `Transaction` animates.
fn is_animatable(prop: &Prop) -> bool {
    matches!(
        prop,
        Prop::Opacity(_)
            | Prop::Background(_)
            | Prop::BorderColor(_)
            | Prop::BorderWidth(_)
            | Prop::CornerRadius(_)
            | Prop::CornerRadii(_)
            | Prop::Shadow(_)
            | Prop::Fill(_)
            | Prop::Stroke(_)
    )
}

/// The item with this id in `menu` or its submenus.
fn find_item_mut(menu: &mut NativeMenu, id: MenuItemId) -> Option<&mut NativeMenuItem> {
    for entry in &mut menu.entries {
        let found = match entry {
            NativeMenuEntry::Item(item) if item.id == id => Some(item),
            NativeMenuEntry::Submenu(sub) => find_item_mut(sub, id),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The item reached by following `path`'s titles through `menus`: the
/// first title names a menu, the last an item, those between submenus.
fn find_by_path<'a>(menus: &'a [NativeMenu], path: &[&str]) -> Option<&'a NativeMenuItem> {
    let (first, rest) = path.split_first()?;
    let menu = menus.iter().find(|m| m.title == *first)?;
    find_in_menu(menu, rest)
}

fn find_in_menu<'a>(menu: &'a NativeMenu, path: &[&str]) -> Option<&'a NativeMenuItem> {
    let (first, rest) = path.split_first()?;
    menu.entries.iter().find_map(|entry| match entry {
        NativeMenuEntry::Item(item) if rest.is_empty() && item.title == *first => Some(item),
        NativeMenuEntry::Submenu(sub) if !rest.is_empty() && sub.title == *first => {
            find_in_menu(sub, rest)
        }
        _ => None,
    })
}

/// `None` for an empty string: the props whose empty value removes them.
fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

/// The headless backend is the protocol's reference implementation: every
/// variant needs reference behaviour here before anything emits it. The
/// wildcard arms that call this are unreachable today; they keep core
/// compiling when a variant is added, and fail loudly in any test that
/// emits the variant before headless handles it.
fn unreferenced_variant(category: &str, value: &dyn std::fmt::Debug) -> ! {
    panic!(
        "headless backend has no reference behaviour for {category} {value:?}; \
         add it to headless.rs before emitting this variant"
    )
}

/// How many drains of posted work in a row (with no clock time passing)
/// [`HeadlessUi::run_until_idle`] allows before it gives up.
const IDLE_DRAIN_LIMIT: u32 = 10_000;

/// Environment variable for the facade's until-idle headless mode: with
/// `ALUMINIUM_HEADLESS_UNTIL_IDLE_MS=<n>` an app built with `aluminium`
/// runs headless ([`HeadlessUntilIdle`]) until it is idle, for at most
/// `n` ms of headless clock time.
pub const UNTIL_IDLE_ENV: &str = "ALUMINIUM_HEADLESS_UNTIL_IDLE_MS";

/// The line [`HeadlessUntilIdle`] writes to stderr when the app went
/// idle: `ALUMINIUM_HEADLESS_IDLE_AFTER_MS=<n>`, the headless clock time
/// its timers and posted work needed.
pub const IDLE_AFTER: &str = "ALUMINIUM_HEADLESS_IDLE_AFTER_MS";

/// Backend that builds the UI, runs it until it is idle
/// ([`HeadlessUi::run_until_idle`]) and returns: for running an example's
/// timers and posted work in CI, where [`HeadlessBackend`] stops right
/// after startup. Still busy after `max` of clock time is an error.
#[derive(Clone, Copy, Debug)]
pub struct HeadlessUntilIdle {
    pub max: Duration,
}

impl HeadlessUntilIdle {
    /// From [`UNTIL_IDLE_ENV`], if it is set to a whole number of
    /// milliseconds. `Some(Err)` explains a value that is not one.
    pub fn from_env() -> Option<Result<Self, AluError>> {
        let raw = std::env::var(UNTIL_IDLE_ENV).ok()?;
        Some(match raw.trim().parse::<u64>() {
            Ok(ms) => Ok(HeadlessUntilIdle {
                max: Duration::from_millis(ms),
            }),
            Err(_) => Err(AluError::Backend(format!(
                "{UNTIL_IDLE_ENV}={raw:?}: expected whole milliseconds"
            ))),
        })
    }
}

impl Backend for HeadlessUntilIdle {
    fn run(self, core: UiCore) -> Result<(), AluError> {
        core.set_measurer(HeuristicMeasurer);
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core.init();
        ui.apply(batch);
        let elapsed = ui.run_until_idle(self.max).map_err(AluError::Backend)?;
        eprintln!("{IDLE_AFTER}={}", elapsed.as_millis());
        Ok(())
    }
}

/// Backend that builds the UI and immediately quits. For smoke-testing app
/// startup (including TypeScript apps) on any platform, CI included.
pub struct HeadlessBackend;

impl Backend for HeadlessBackend {
    fn run(self, core: UiCore) -> Result<(), AluError> {
        core.set_measurer(HeuristicMeasurer);
        // Reuse the validating applier so contract violations fail even in
        // smoke mode. Capabilities are declared (by `from_core`) before
        // `init`, as the contract requires.
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core.init();
        ui.apply(batch);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Astra: destroying a composing input left its pre-composition text in
    /// `composition_base` for the driver's lifetime.
    #[test]
    fn destroying_a_composing_input_forgets_its_composition() {
        let present = crate::reactive::signal(true);
        let mut ui = HeadlessUi::new(App::new().window(crate::app::Window::new("t", move || {
            crate::view::show(
                move || present.get(),
                || crate::view::SecureInput::new().into(),
            )
        })));
        let id = ui.only(WidgetKind::SecureInput);
        ui.compose_text(id, "secret");
        assert!(ui.composition_base.contains_key(&id));
        present.set(false);
        ui.flush();
        assert!(!ui.widgets.contains_key(&id));
        assert!(ui.composition_base.is_empty());
    }

    /// Both headless entry points declare the supported subset before
    /// `init` (Astra: both left every capability false).
    #[test]
    fn both_entry_points_declare_the_headless_capabilities() {
        let app = || {
            App::new().window(crate::app::Window::new("t", || {
                crate::view::Text::new("a").into()
            }))
        };
        let ui = HeadlessUi::new(app());
        assert_eq!(ui.capabilities(), headless_capabilities());

        let core = UiCore::new(app());
        let observer = core.clone();
        HeadlessBackend.run(core).expect("headless run");
        assert_eq!(observer.capabilities(), headless_capabilities());

        let c = headless_capabilities();
        for (name, claimed) in [
            ("sibling_order", c.sibling_order),
            ("hidden", c.hidden),
            ("accessibility", c.accessibility),
            ("focus", c.focus),
            ("key_events", c.key_events),
            ("key_equivalents", c.key_equivalents),
            ("button_roles", c.button_roles),
            ("ime_composition", c.ime_composition),
            ("window_scale", c.window_scale),
            ("timers", c.timers),
            ("file_dialogs", c.file_dialogs),
            ("window_appearance_reports", c.window_appearance_reports),
        ] {
            assert!(claimed, "headless implements {name}");
        }
        // Nothing is drawn, so visual features are not claimed.
        assert!(!c.materials && !c.button_styles && !c.tooltips && !c.system_colors);
    }
    use crate::protocol::{ColorValue, SystemColor};

    fn only_widget(kind: WidgetKind, view: fn() -> crate::view::View) -> FakeWidget {
        let ui = HeadlessUi::new(App::new().window(crate::app::Window::new("t", view)));
        let id = ui.only(kind);
        let mut widgets = ui.widgets;
        widgets.remove(&id).expect("widget exists")
    }

    fn surface() -> FakeWidget {
        only_widget(WidgetKind::Surface, || crate::view::Surface::new().into())
    }

    fn label() -> FakeWidget {
        only_widget(WidgetKind::Label, || crate::view::Text::new("a").into())
    }

    fn two_labels() -> HeadlessUi {
        HeadlessUi::new(App::new().window(crate::app::Window::new("t", || {
            crate::view::Column::new()
                .child(crate::view::Text::new("a"))
                .child(crate::view::Text::new("b"))
                .into()
        })))
    }

    #[test]
    #[should_panic(expected = "differs from document order")]
    fn native_order_that_differs_from_document_order_is_rejected() {
        let mut ui = two_labels();
        let a = ui.find_by_text("a").unwrap();
        // A backend-side move the core never asked for.
        ui.apply(vec![Mutation::Reorder {
            id: a,
            before: None,
        }]);
    }

    #[test]
    #[should_panic(expected = "not a sibling")]
    fn create_before_a_widget_that_is_not_a_sibling_is_rejected() {
        let mut ui = two_labels();
        ui.apply(vec![Mutation::Create {
            id: WidgetId(99),
            kind: WidgetKind::Label,
            parent: NativeParent::Window(WindowId(1)),
            props: Vec::new(),
            before: Some(WidgetId(77)),
        }]);
    }

    #[test]
    fn reorder_moves_a_widget_before_its_anchor() {
        let mut ui = two_labels();
        let (a, b) = (ui.find_by_text("a").unwrap(), ui.find_by_text("b").unwrap());
        let parent = NativeParent::Window(WindowId(1));
        ui.insert_child(parent, WidgetId(50), None);
        ui.remove_child(parent, WidgetId(50));
        ui.remove_child(parent, b);
        ui.insert_child(parent, b, Some(a));
        assert_eq!(ui.native_children(parent), vec![b, a]);
    }

    #[test]
    fn colour_props_resolve_system_colours_through_the_placeholder_table() {
        let mut w = surface();
        apply_prop(&mut w, Prop::Background(SystemColor::Accent.into()));
        apply_prop(
            &mut w,
            Prop::BorderColor(ColorValue::Rgba(Rgba::rgb(1, 2, 3))),
        );
        apply_prop(&mut w, Prop::ImageTint(SystemColor::Label.into()));
        assert_eq!(w.background, Some(SystemColor::Accent.placeholder_rgba()));
        assert_eq!(w.border_color, Some(Rgba::rgb(1, 2, 3)));
        assert_eq!(w.image_tint, Some(SystemColor::Label.placeholder_rgba()));
    }

    #[test]
    fn text_colour_records_the_effective_colour_and_resets_to_default() {
        let mut w = label();
        assert_eq!(w.text_color, None);
        apply_prop(&mut w, Prop::TextColor(Some(Rgba::rgb(9, 8, 7).into())));
        assert_eq!(w.text_color, Some(Rgba::rgb(9, 8, 7)));
        apply_prop(
            &mut w,
            Prop::TextColor(Some(SystemColor::SecondaryLabel.into())),
        );
        assert_eq!(
            w.text_color,
            Some(SystemColor::SecondaryLabel.placeholder_rgba())
        );
        apply_prop(&mut w, Prop::TextColor(None));
        assert_eq!(w.text_color, None, "None restores the platform default");

        // TextColor applies to labels only; a surface ignores it.
        let mut s = surface();
        apply_prop(&mut s, Prop::TextColor(Some(Rgba::rgb(9, 8, 7).into())));
        assert_eq!(s.text_color, None);
    }

    /// An `App` with no builder windows runs; an ops client prepared on the
    /// core before `init` opens its window through ops, and a click on its
    /// button reaches the client's app-event sink.
    #[test]
    fn a_windowless_app_runs_and_an_ops_client_opens_its_window() {
        use crate::runtime::tree::WindowOptions;
        use crate::runtime::tree::{AppEvent, EventMask, NodeEventKind, NodeId, NodeKind, Op};
        use std::cell::RefCell;
        use std::rc::Rc;

        // Through the backend entry point: no "App has no windows" refusal.
        App::new()
            .run_with(HeadlessBackend)
            .expect("a windowless app runs");

        let core = UiCore::new(App::new());
        let heard: Rc<RefCell<Vec<AppEvent>>> = Rc::default();
        let sink = heard.clone();
        core.set_app_event_sink(move |events| sink.borrow_mut().extend(events));
        let (root, button) = (NodeId(1), NodeId(2));
        core.apply_ops(&[
            Op::CreateNode {
                id: root,
                kind: NodeKind::Column,
            },
            Op::CreateNode {
                id: button,
                kind: NodeKind::Button,
            },
            Op::SetProp {
                id: button,
                prop: Prop::Text("Go".into()),
            },
            Op::Listen {
                id: button,
                events: EventMask::CLICKED,
            },
            Op::InsertChild {
                parent: root,
                child: button,
                before: None,
            },
            Op::OpenWindow {
                window: WindowId(7),
                options: WindowOptions::new("Ops"),
                root,
            },
        ])
        .expect("ops apply before init");
        let mut ui = HeadlessUi::from_core(core, headless_capabilities());
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        assert_eq!(ui.capabilities(), headless_capabilities());
        assert_eq!(ui.windows[&WindowId(7)].title, "Ops");
        // The new window reports its appearance; then only the click.
        assert!(matches!(
            heard.borrow()[..],
            [AppEvent::Window {
                window: WindowId(7),
                ..
            }]
        ));
        heard.borrow_mut().clear();
        ui.click("Go");
        assert!(matches!(
            heard.borrow()[..],
            [AppEvent::Node { id, kind: NodeEventKind::Clicked, .. }] if id == button
        ));
    }

    /// Under the default quit policy an app that starts with zero windows
    /// keeps running: quitting on the last close needs a window to close.
    #[test]
    fn an_app_starting_with_no_windows_does_not_quit_at_init() {
        use crate::runtime::tree::{NodeId, NodeKind, Op, WindowOptions};

        let mut ui = HeadlessUi::new(App::new());
        assert!(!ui.is_quit(), "quit at init");
        ui.flush();
        assert!(!ui.is_quit(), "quit on the first flush");
        assert!(ui.windows.is_empty());

        // The policy still applies once a window opens and closes.
        ui.core()
            .apply_ops(&[
                Op::CreateNode {
                    id: NodeId(1),
                    kind: NodeKind::Column,
                },
                Op::OpenWindow {
                    window: WindowId(3),
                    options: WindowOptions::new("Later"),
                    root: NodeId(1),
                },
            ])
            .unwrap();
        ui.flush();
        assert!(!ui.is_quit());
        ui.core()
            .apply_ops(&[Op::CloseWindow {
                window: WindowId(3),
            }])
            .unwrap();
        ui.flush();
        assert!(ui.is_quit(), "closing the last window quits by default");
    }
}

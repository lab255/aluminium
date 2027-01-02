//! # aluminium-core
//!
//! The platform-agnostic heart of [Aluminium](https://github.com/eliotlim/aluminium):
//! a reactive, native-mapping UI runtime. This crate owns:
//!
//! * **Reactivity** — [`signal`], [`memo`], [`effect`], scopes.
//! * **Views** — declarative builders ([`Column`], [`Text`], [`Button`], …)
//!   that describe UI without touching platform APIs.
//! * **Layout** — flexbox (via taffy), computed centrally so all platforms
//!   produce identical geometry.
//! * **The backend protocol** — [`Mutation`]/[`Event`], the entire surface a
//!   platform backend implements. Native widgets, no rendering of our own.
//! * **Headless backend** — the same protocol applied to an in-memory tree,
//!   for tests and CI.
//!
//! Platform crates (`aluminium-macos`, `aluminium-gtk`, `aluminium-windows`,
//! `aluminium-mobile`) implement [`Backend`]; the umbrella crate `aluminium`
//! picks the right one per target. TypeScript support lives in
//! `aluminium-js`.

pub mod app;
pub mod backend;
pub mod cells;
mod clearance;
pub mod components;
pub mod controls;
mod download_name;
pub mod error;
pub mod fonts;
pub mod headless;
pub mod inspect;
pub mod layout;
pub mod metrics;
#[doc(hidden)]
pub mod modals;
pub mod protocol;
pub mod reactive;
pub mod responsive;
pub mod rows;
pub use download_name::{clean_file_name, origin_lines};
pub use protocol::{
    AnnouncementPriority, DownloadAnswer, DownloadsMissed, DownloadsMissedReason,
    WebDownloadFailure, WebDownloadState,
};
pub use runtime::downloads::{
    Download, DownloadLimits, DownloadRequest, DownloadStrings, NavigationAnswer,
};
pub mod runtime;
mod steps;
pub mod style;
pub mod theme;
mod timer;
pub mod view;

#[cfg(test)]
#[path = "../tests/unit/layout_scaling.rs"]
mod layout_scaling;

#[allow(deprecated)]
pub use app::{App, StartContext, Window, TRANSPARENT_TITLEBAR_INSET};
pub use backend::Backend;
pub use components::{HStack, Inset, Page, VStack};
pub use controls::{
    CalendarNames, CalendarWords, ColorNames, ColorPicker, ColorPickerProps, ColorPickerStyle,
    ColorStrings, FlyoutEscape,
};
pub use controls::{
    DateCommit, DatePicker, DatePickerProps, DatePickerStyle, DateTimePicker, DisabledDays,
    TimePicker,
};
pub use error::AluError;
pub use metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
pub use protocol::{
    AccessibilityRole, AlertAnswer, AlertBehavior, AlertButton, AlertOptions, AlertPresentation,
    AlertStyle, AlertSuppression, AnimationCurve, Appearance, ButtonRole, ButtonStyle,
    Capabilities, ColorValue, ControlSize, CornerRadii, CursorKind, DialogPresentation,
    Environment, Event, Figures, FileDialogKind, FileDialogOptions, FileDialogResult, FillRule,
    FontFamily, FontMetrics, GdiHeuristicMeasurer, HeuristicMeasurer, ImageFit, Key, LineCap,
    LineJoin, Material, MenuItemId, MenuRole, Modifiers, Mutation, NativeGeometry, NativeMenu,
    NativeMenuEntry, NativeMenuItem, NativeParent, PathCommand, PlatformHeuristicMeasurer,
    PointerButton, PointerEvent, PointerMask, PointerPhase, Prop, Rect, Rgba, Shadow, ShapePath,
    Shortcut, Size, Stroke, SubmenuRole, SystemColor, TextAlign, TextEdit, TextMeasurer, TextStyle,
    Truncation, WidgetId, WidgetKind, WindowActivation, WindowAppearance, WindowBackground,
    WindowControls, WindowId, WindowPlacement,
};
pub use reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
pub use responsive::{use_breakpoint, use_window_size, Breakpoint};
pub use runtime::tree;
pub use runtime::{spawn_local, ui_handle, UiHandle};
pub use runtime::{RingPlace, SurfaceCounts, UiCore};
pub use runtime::{SetterError, SignalSetter};
pub use style::{Align, Dim, Edges, Justify, Style};
pub use theme::{
    use_control_style, use_theme, Color, ColorToken, ControlStyle, Idiom, Insets, LayoutMetrics,
    Length, Platform, Space, TextRole, Theme, ThemeHandle, ThemeScope, ThemeSource,
};
pub use timer::{interval, IntervalHandle};
pub use view::list_keyed_with;
pub use view::{
    list, list_keyed, show, Animation, Button, Checkbox, Column, Divider, Dyn, FocusHandle, Image,
    IntoReactive, Menu, MenuBar, MenuItem, NumberInput, PathBuilder, ProgressBar, RadioGroup,
    Reactive, Row, Scroll, SecureInput, Select, Shape, Slider, Spacer, Surface, Switch, Text,
    TextArea, TextInput, View, ViewKey, WithKey,
};

/// Reactively read the effective light/dark appearance of the current window.
pub fn use_appearance() -> impl Fn() -> Appearance {
    let signal = runtime::current_appearance()
        .expect("use_appearance() must be called while building a window");
    move || signal.get()
}

/// Capture a setter for the window currently being built.
///
/// Unlike [`set_window_appearance`], this setter keeps targeting that window
/// when called later from an effect or timer callback.
pub fn use_appearance_setter() -> impl Fn(WindowAppearance) + Clone {
    runtime::current_window_appearance_setter()
        .expect("use_appearance_setter() must be called while building a window")
}

/// Set or reset the native appearance override for the current window.
///
/// In an event handler, this targets the window whose event is being handled.
/// Calling it without a current window panics. Effects and timers should
/// capture [`use_appearance_setter`] while building instead.
pub fn set_window_appearance(appearance: WindowAppearance) {
    runtime::set_current_window_appearance(appearance);
}

/// Present a native single-file open panel and receive its result on the UI
/// thread. Must be called while building a window or handling one of its
/// events; event handlers are the normal use.
pub fn open_file_dialog(
    options: FileDialogOptions,
    on_complete: impl FnOnce(Option<std::path::PathBuf>) + 'static,
) {
    runtime::request_file_dialog(FileDialogKind::Open, options, move |paths| {
        on_complete(paths.into_iter().next())
    });
}

/// Present a native open panel that can return several items: set
/// [`FileDialogOptions::multiple`] to let the user pick more than one, and
/// [`FileDialogOptions::directories`] to pick directories instead of files.
/// `on_complete` receives every chosen path, or none when the user
/// cancelled. Must be called while building a window or handling one of its
/// events.
pub fn choose_files(
    options: FileDialogOptions,
    on_complete: impl FnOnce(Vec<std::path::PathBuf>) + 'static,
) {
    runtime::request_file_dialog(FileDialogKind::Open, options, on_complete);
}

/// Present a native save panel and receive its result on the UI thread. Must
/// be called while building a window or handling one of its events.
pub fn save_file_dialog(
    options: FileDialogOptions,
    on_complete: impl FnOnce(Option<std::path::PathBuf>) + 'static,
) {
    runtime::request_file_dialog(FileDialogKind::Save, options, move |paths| {
        on_complete(paths.into_iter().next())
    });
}

/// Present a native alert and receive the index of the button the user
/// chose (in [`AlertOptions::buttons`] order), or `None` when the alert
/// closed without one. The callback runs exactly once, or never if the
/// alert's window closes first.
///
/// Called while building a window or handling one of its events, the alert
/// belongs to that window and, by default ([`AlertBehavior::Block`]),
/// blocks only it: a sheet on macOS, a dialog owned by the window on
/// Windows and GTK. [`AlertBehavior::BlockApp`] blocks the whole app,
/// [`AlertBehavior::NonBlocking`] nothing.
///
/// Called with no window current (a status-item menu's handler, an
/// [`App::on_start`] hook, a timer started there) the alert belongs to no
/// window: by default it blocks all of the app's windows, but the app's
/// status-item menus keep working while it is up;
/// [`AlertBehavior::NonBlocking`] leaves the windows usable too. That needs
/// [`Capabilities::windowless_alerts`](crate::Capabilities::windowless_alerts);
/// without it the callback gets `None` after the current event.
///
/// ```no_run
/// use aluminium_core::{show_alert, AlertButton, AlertOptions, AlertStyle, ButtonRole};
/// show_alert(
///     AlertOptions::new("Delete the draft?")
///         .message("You can't undo this.")
///         .style(AlertStyle::Warning)
///         .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
///         .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
///     |choice| {
///         if choice == Some(0) { /* delete */ }
///     },
/// );
/// ```
///
/// # Panics
///
/// Outside a running app: there must be a core current (a window build,
/// an event handler, an effect or timer of a running app, an `on_start`
/// hook).
pub fn show_alert(options: AlertOptions, on_complete: impl FnOnce(Option<usize>) + 'static) {
    show_alert_with_answer(options, |answer| on_complete(answer.button));
}

/// [`show_alert`], receiving the whole [`AlertAnswer`]: the chosen button
/// and the state of the alert's "Don't ask again" checkbox.
///
/// ```no_run
/// use aluminium_core::{
///     show_alert_with_answer, AlertButton, AlertOptions, AlertSuppression, ButtonRole,
/// };
/// show_alert_with_answer(
///     AlertOptions::new("Empty the bin?")
///         .button(AlertButton::new("Empty").role(ButtonRole::Destructive))
///         .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
///         .suppression(AlertSuppression::new("Don't ask again")),
///     |answer| {
///         if answer.button == Some(0) && answer.suppressed { /* remember it */ }
///     },
/// );
/// ```
///
/// # Panics
///
/// As [`show_alert`].
pub fn show_alert_with_answer(
    options: AlertOptions,
    on_complete: impl FnOnce(AlertAnswer) + 'static,
) {
    let shown = runtime::with_current_host(|host, window, _| {
        view::presentation::request_alert(host, window, options, Box::new(on_complete));
    });
    shown.expect("show_alert() must be called while the app runs (a core must be current)");
}

/// Run `f`, and animate the batch it is part of: every frame and
/// animatable prop change (opacity, colours, radii, shadows, shape fill and
/// stroke) that the current event batch sends moves to its new value over
/// `animation`'s duration, including changes made before `with_animation`,
/// those made by effects it triggers, and the relayout at the end. Changes
/// in later batches are immediate unless they animate too.
///
/// One animation per batch: calling `with_animation` again in the same
/// batch with the same animation (nesting) is fine; a different one is a
/// bug, which panics in debug builds and is ignored in release (the first
/// is kept). Called from an effect, it animates the batch that effect runs
/// in. If `f` panics, the batch is no longer marked by this call.
///
/// When the user asked for reduced motion
/// ([`Environment::reduce_motion`]), or outside an event handler, window
/// build or effect of a running UI, `f` just runs and every change is
/// immediate.
pub fn with_animation<R>(animation: Animation, f: impl FnOnce() -> R) -> R {
    /// Takes the mark back if `f` unwinds.
    struct Unmark(bool);
    impl Drop for Unmark {
        fn drop(&mut self) {
            if self.0 {
                runtime::with_current_host(|host, _, _| view::presentation::unmark_animation(host));
            }
        }
    }
    let marked = runtime::with_current_host(|host, _, _| {
        view::presentation::mark_animation(host, animation)
    })
    .unwrap_or(false);
    let mut guard = Unmark(marked);
    let out = f();
    guard.0 = false;
    out
}

/// Reactively read the platform's accessibility and display settings (see
/// [`Environment`]). Until the backend reports them, they are
/// [`Environment::default`]. Must be called while building a window or
/// handling one of its events.
pub fn use_environment() -> impl Fn() -> Environment {
    let signal =
        runtime::with_current_host(|host, _, _| view::presentation::environment_signal(host))
            .flatten()
            .expect(
                "use_environment() must be called while building a window or handling an event",
            );
    move || signal.get()
}

/// Everything an app typically needs.
pub mod prelude {
    pub use crate::app::{App, StartContext, Window};
    pub use crate::components::{HStack, Inset, Page, VStack};
    pub use crate::{
        AnnouncementPriority, Download, DownloadLimits, DownloadRequest, DownloadStrings,
        DownloadsMissed, DownloadsMissedReason, NavigationAnswer, WebDownloadFailure,
        WebDownloadState,
    };
    // Content components (WS-10A).
    pub use crate::components::content::{
        Banner, EmptyState, Field, Form, Group, LabeledContent, List, ListRow, ProgressView,
        Section, Selection, Severity, SubtitleAccessibility,
    };
    pub use crate::controls::{ColorPicker, ColorPickerStyle, FlyoutEscape};
    pub use crate::controls::{
        DateCommit, DatePicker, DatePickerStyle, DateTimePicker, DisabledDays, TimePicker,
    };
    pub use crate::metrics::{CalendarLocale, Weekday};
    pub use crate::protocol::{
        AccessibilityRole, ButtonRole, ButtonStyle, ColorUpdate, ControlSize, Date, DateError,
        DateTime, ImageFit, Key, Modifiers, Rgba, Shortcut, TextAlign, Time, Truncation,
    };
    pub use crate::reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
    pub use crate::responsive::{use_breakpoint, use_window_size, Breakpoint};
    pub use crate::style::{Align, Dim, Edges, Justify, Style};
    pub use crate::theme::{
        use_theme, Color, ColorToken, ControlStyle, Insets, Space, TextRole, Theme, ThemeScope,
        ThemeSource,
    };
    pub use crate::view::{
        list, list_keyed, show, Button, Checkbox, Column, Divider, Dyn, FocusHandle, Image,
        IntoReactive, NumberInput, ProgressBar, RadioGroup, Row, Scroll, SecureInput, Select,
        Slider, Spacer, Surface, Switch, Text, TextArea, TextInput, View, ViewKey, WithKey,
    };
    pub use crate::view::{Animation, Menu, MenuBar, MenuItem, PathBuilder, Shape};
    // Background data (WS-3 Phase A2): worker threads reach the UI through
    // a handle or a signal setter; keyed lists can have reactive rows.
    pub use crate::runtime::{spawn_local, ui_handle, SignalSetter, UiHandle};
    pub use crate::view::list_keyed_with;
    // The terminal cell grid (W6-D).
    pub use crate::cells::{
        Announce, CellGridHandle, CellGridSender, CellMouse, CellWidth, CopyKey, CursorBlink,
        Follow, GridDimensions, GridFrame, GridMode, GridSize, History, MinimumContrast, OptionKey,
        TabKey, TerminalPalette,
    };
    pub use crate::protocol::{
        Ansi, CellColor, CellCursor, CellInput, CellStyle, CursorShape, Underline,
    };
    pub use crate::view::CellGrid;
    // Windows, quitting, and the non-panicking forms of the window-scoped
    // functions (WS-3A).
    pub use crate::chrome_exports::*;
    pub use crate::runtime::{
        on_close_requested, open_window, quit, quit_on_last_window_closed, try_interval,
        try_open_file_dialog, try_open_window, try_save_file_dialog, try_set_window_appearance,
        try_use_appearance, try_use_appearance_setter, try_use_window_size, CloseDecision,
        ContextError, OpenWindowError, TimerError, WindowHandle,
    };
    #[allow(deprecated)]
    pub use crate::{
        choose_files, interval, open_file_dialog, save_file_dialog, set_window_appearance,
        show_alert, show_alert_with_answer, use_appearance, use_appearance_setter, use_environment,
        with_animation, AlertAnswer, AlertBehavior, AlertButton, AlertOptions, AlertPresentation,
        AlertStyle, AlertSuppression, Appearance, CornerRadii, CursorKind, DialogPresentation,
        Environment, FileDialogOptions, FontFamily, LineCap, LineJoin, Material, MenuRole,
        PointerButton, PointerEvent, PointerMask, PointerPhase, Shadow, Stroke, SystemColor,
        WindowActivation, WindowAppearance, WindowBackground, WindowControls, WindowPlacement,
        TRANSPARENT_TITLEBAR_INSET,
    };
}

/// Window chrome, icons, split views, overlays, web views, logs, status
/// items and quitting (WS-1 Phase D), re-exported at the crate root and in
/// the prelude.
mod chrome_exports {
    pub use crate::protocol::{
        AccessibilityAction, AccessibilityActions, ActivationPolicy, FocusRingVisibility,
        FontWeight, Icon, MenuItemStyle, MenuPresentation, ModalToolbar, NavigationKind,
        NavigationRequest, PaneRole, ScrollBars, SplitChange, SplitPane, StandardMenuBar,
        SurfaceRole, TextTabKey, ToolbarPlacement, WebKeys, WebViewFailure, WebViewFailureReason,
        WindowInsets, WindowStyle,
    };
    pub use crate::runtime::{request_quit, return_key};
    pub use crate::theme::ReturnKey;
    pub use crate::view::{
        announce, announce_with, icon, open_url, set_clipboard_text, show_modal_overlay,
        show_overlay, use_window_insets, AnchorLost, Dismissal, Edge, FocusOnClose, IconView,
        LogHandle, LogSender, LogView, ModalOverlay, OverlayHandle, OverlayPlacement, Pane,
        Popover, SafeArea, SplitDividers, SplitStrings, SplitView, StatusItem, Toolbar,
        ToolbarItem, WebView, WebViewHandle,
    };
}
pub use chrome_exports::*;

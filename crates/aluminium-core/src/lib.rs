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
pub mod error;
pub mod headless;
pub mod inspect;
pub mod layout;
pub mod metrics;
pub mod protocol;
pub mod reactive;
pub mod responsive;
pub mod runtime;
pub mod style;
pub mod theme;
mod timer;
pub mod view;

pub use app::{App, Window, TRANSPARENT_TITLEBAR_INSET};
pub use backend::Backend;
pub use error::AluError;
pub use metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
pub use protocol::{
    AccessibilityRole, Appearance, ButtonRole, ButtonStyle, Capabilities, ColorValue, ControlSize,
    Event, FileDialogKind, FileDialogOptions, FontFamily, HeuristicMeasurer, ImageFit, Key,
    Material, Modifiers, Mutation, NativeParent, Prop, Rect, Rgba, Shortcut, Size, SystemColor,
    TextAlign, TextEdit, TextMeasurer, TextStyle, Truncation, WidgetId, WidgetKind,
    WindowAppearance, WindowBackground, WindowId,
};
pub use reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
pub use responsive::{use_breakpoint, use_window_size, Breakpoint};
pub use runtime::UiCore;
pub use style::{Align, Dim, Edges, Justify, Style};
pub use theme::{
    use_control_style, use_theme, Color, ColorToken, ControlStyle, TextRole, Theme, ThemeHandle,
    ThemeScope, ThemeSource,
};
pub use timer::{interval, IntervalHandle};
pub use view::{
    list, list_keyed, show, Button, Checkbox, Column, Divider, Dyn, FocusHandle, Image,
    IntoReactive, NumberInput, ProgressBar, RadioGroup, Reactive, Row, Scroll, SecureInput, Select,
    Slider, Spacer, Surface, Switch, Text, TextArea, TextInput, View,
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
    runtime::request_file_dialog(FileDialogKind::Open, options, on_complete);
}

/// Present a native save panel and receive its result on the UI thread. Must
/// be called while building a window or handling one of its events.
pub fn save_file_dialog(
    options: FileDialogOptions,
    on_complete: impl FnOnce(Option<std::path::PathBuf>) + 'static,
) {
    runtime::request_file_dialog(FileDialogKind::Save, options, on_complete);
}

/// Everything an app typically needs.
pub mod prelude {
    pub use crate::app::{App, Window};
    pub use crate::protocol::{
        AccessibilityRole, ButtonRole, ButtonStyle, ControlSize, ImageFit, Key, Modifiers, Rgba,
        Shortcut, TextAlign, Truncation,
    };
    pub use crate::reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
    pub use crate::responsive::{use_breakpoint, use_window_size, Breakpoint};
    pub use crate::style::{Align, Dim, Edges, Justify, Style};
    pub use crate::theme::{
        use_theme, Color, ColorToken, ControlStyle, TextRole, Theme, ThemeScope, ThemeSource,
    };
    pub use crate::view::{
        list, list_keyed, show, Button, Checkbox, Column, Divider, Dyn, FocusHandle, Image,
        IntoReactive, NumberInput, ProgressBar, RadioGroup, Row, Scroll, SecureInput, Select,
        Slider, Spacer, Surface, Switch, Text, TextArea, TextInput, View,
    };
    pub use crate::{
        interval, open_file_dialog, save_file_dialog, set_window_appearance, use_appearance,
        use_appearance_setter, Appearance, FileDialogOptions, FontFamily, Material, SystemColor,
        WindowAppearance, WindowBackground, TRANSPARENT_TITLEBAR_INSET,
    };
}

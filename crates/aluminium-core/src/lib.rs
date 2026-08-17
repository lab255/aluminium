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
pub mod layout;
pub mod protocol;
pub mod reactive;
pub mod responsive;
pub mod runtime;
pub mod style;
mod timer;
pub mod view;

pub use app::{App, Window, TRANSPARENT_TITLEBAR_INSET};
pub use backend::Backend;
pub use error::AluError;
pub use protocol::{
    Appearance, Event, FontFamily, HeuristicMeasurer, ImageFit, Material, Mutation, NativeParent,
    Prop, Rect, Rgba, Size, TextAlign, TextMeasurer, TextStyle, WidgetId, WidgetKind,
    WindowAppearance, WindowBackground, WindowId,
};
pub use reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
pub use responsive::{use_breakpoint, use_window_size, Breakpoint};
pub use runtime::UiCore;
pub use style::{Align, Dim, Edges, Justify, Style};
pub use timer::{interval, IntervalHandle};
pub use view::{
    list, show, Button, Checkbox, Column, Divider, Dyn, Image, NumberInput, ProgressBar,
    RadioGroup, Row, Scroll, SecureInput, Select, Slider, Spacer, Surface, Switch, Text, TextArea,
    TextInput, View,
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

/// Everything an app typically needs.
pub mod prelude {
    pub use crate::app::{App, Window};
    pub use crate::protocol::{ImageFit, Rgba, TextAlign};
    pub use crate::reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
    pub use crate::responsive::{use_breakpoint, use_window_size, Breakpoint};
    pub use crate::style::{Align, Dim, Edges, Justify, Style};
    pub use crate::view::{
        list, show, Button, Checkbox, Column, Divider, Dyn, Image, NumberInput, ProgressBar,
        RadioGroup, Row, Scroll, SecureInput, Select, Slider, Spacer, Surface, Switch, Text,
        TextArea, TextInput, View,
    };
    pub use crate::{
        interval, set_window_appearance, use_appearance, use_appearance_setter, Appearance,
        FontFamily, Material, WindowAppearance, WindowBackground, TRANSPARENT_TITLEBAR_INSET,
    };
}

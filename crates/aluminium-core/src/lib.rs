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
pub mod view;

pub use app::{App, Window};
pub use backend::Backend;
pub use error::AluError;
pub use protocol::{
    Event, HeuristicMeasurer, ImageFit, Mutation, NativeParent, Prop, Rect, Rgba, Size, TextAlign,
    TextMeasurer, TextStyle, WidgetId, WidgetKind, WindowId,
};
pub use reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
pub use responsive::{use_breakpoint, use_window_size, Breakpoint};
pub use runtime::UiCore;
pub use style::{Align, Dim, Edges, Justify, Style};
pub use view::{
    list, show, Button, Checkbox, Column, Divider, Dyn, Image, NumberInput, ProgressBar,
    RadioGroup, Row, Scroll, Select, Slider, Spacer, Switch, Text, TextArea, TextInput, View,
};

/// Everything an app typically needs.
pub mod prelude {
    pub use crate::app::{App, Window};
    pub use crate::protocol::{ImageFit, Rgba, TextAlign};
    pub use crate::reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
    pub use crate::responsive::{use_breakpoint, use_window_size, Breakpoint};
    pub use crate::style::{Align, Dim, Edges, Justify, Style};
    pub use crate::view::{
        list, show, Button, Checkbox, Column, Divider, Dyn, Image, NumberInput, ProgressBar,
        RadioGroup, Row, Scroll, Select, Slider, Spacer, Switch, Text, TextArea, TextInput, View,
    };
}

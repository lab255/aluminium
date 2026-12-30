//! Static-or-reactive builder arguments.
//!
//! Builder methods that accept [`IntoReactive<T>`] take either a plain value
//! (`.enabled(false)`) or a closure that the runtime re-runs reactively
//! (`.enabled(move || name.with(|n| !n.is_empty()))`). Signals and memos are
//! accepted directly as well (`.hidden(collapsed)`).
//!
//! # Naming
//!
//! Aluminium settles on one scheme for reactive builder variants:
//!
//! * A setter whose value may be static or reactive takes
//!   `impl IntoReactive<T>` and has a single name (`enabled`, `hidden`).
//! * Where a setter takes only a static value, its reactive twin is named
//!   `dynamic_<setter>` (`color` / `dynamic_color`, `background` /
//!   `dynamic_background`).
//! * A builder whose content is reactive is constructed with
//!   `Builder::dynamic(f)` (`Text::dynamic`, `Select::dynamic`).
//!
//! Older names that do not follow it are deprecated.
//!
//! # Override order
//!
//! When several setters set the same property, **the last call wins**,
//! whether each is static or reactive: `.enabled(permitted).enabled(false)`
//! is disabled even when `permitted` changes, and
//! `.enabled(false).enabled(permitted)` follows the signal. An overridden
//! reactive setter is dropped before mount and never runs. Repeated
//! `font_family` calls are the one exception: they form a fallback list,
//! and the last supported family shows. Builders apply
//! the rule through `Element::push_static_prop`, `push_dyn_prop`,
//! `push_dynamic` and `push_reactive`, so a new setter written with them
//! follows it automatically.

use crate::reactive::{Memo, Signal};
use std::rc::Rc;

/// A builder argument that is either a fixed value or a reactive closure.
pub enum Reactive<T> {
    /// A value applied once, at creation.
    Static(T),
    /// A closure re-run whenever the signals it reads change.
    Dynamic(Rc<dyn Fn() -> T>),
}

impl<T: Clone> Clone for Reactive<T> {
    fn clone(&self) -> Self {
        match self {
            Reactive::Static(v) => Reactive::Static(v.clone()),
            Reactive::Dynamic(f) => Reactive::Dynamic(f.clone()),
        }
    }
}

/// Conversion into a [`Reactive`] builder argument. Implemented for plain
/// values, for closures returning them, and for [`Signal`] and [`Memo`].
pub trait IntoReactive<T> {
    fn into_reactive(self) -> Reactive<T>;
}

impl<T> IntoReactive<T> for Reactive<T> {
    fn into_reactive(self) -> Reactive<T> {
        self
    }
}

impl<T: Clone + 'static> IntoReactive<T> for Signal<T> {
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Dynamic(Rc::new(move || self.get()))
    }
}

impl<T: Clone + PartialEq + 'static> IntoReactive<T> for Memo<T> {
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Dynamic(Rc::new(move || self.get()))
    }
}

/// Implements [`IntoReactive`] for a value type and for closures returning
/// it. (`Fn` is a fundamental trait, so the two impls cannot overlap.)
macro_rules! into_reactive_for {
    ($($ty:ty),* $(,)?) => {$(
        impl IntoReactive<$ty> for $ty {
            fn into_reactive(self) -> Reactive<$ty> {
                Reactive::Static(self)
            }
        }
        impl<F: Fn() -> $ty + 'static> IntoReactive<$ty> for F {
            fn into_reactive(self) -> Reactive<$ty> {
                Reactive::Dynamic(Rc::new(self))
            }
        }
    )*};
}

into_reactive_for!(
    bool,
    f32,
    f64,
    u32,
    usize,
    String,
    crate::protocol::ScrollBars,
    crate::protocol::TextTabKey
);

impl IntoReactive<String> for &str {
    fn into_reactive(self) -> Reactive<String> {
        Reactive::Static(self.to_string())
    }
}

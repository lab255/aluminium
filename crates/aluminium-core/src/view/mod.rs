//! The declarative view API: builders that produce a [`View`] tree.
//!
//! Views are cheap descriptions, not live widgets. The runtime instantiates
//! them into native widgets via the backend protocol. Dynamic content comes
//! in two flavors:
//!
//! * **Dynamic props** — closures like `Text::dynamic(move || …)` re-run
//!   reactively and patch the single native widget in place.
//! * **[`Dyn`] views** — a builder closure re-runs reactively and its whole
//!   subtree is torn down and rebuilt. Use for structural changes (lists,
//!   conditionals).

/// A description of a piece of UI. Obtained from builders like [`Column`],
/// [`Text`], [`Button`] via `.into()` (or implicitly by `child(...)`).
pub struct View {
    pub(crate) node: ViewNode,
}

pub(crate) enum ViewNode {
    // Boxed: an Element is ~360 bytes of style + prop vectors, and Views
    // travel by value through `children` vectors while being assembled.
    Element(Box<Element>),
    Dyn(DynView),
    Keyed(KeyedView),
    Scoped(ScopedView),
}

/// Implements [`ElementBuilder`] for a builder struct with an `el: Element`
/// field.
macro_rules! element_builder {
    ($ty:ident) => {
        impl $crate::view::ElementBuilder for $ty {
            fn el_mut(&mut self) -> &mut $crate::view::Element {
                &mut self.el
            }
        }
    };
}

/// Generates the shared layout-style builder methods.
macro_rules! style_methods {
    ($ty:ident) => {
        impl $ty {
            /// Fixed width in logical points.
            pub fn width(mut self, w: f32) -> Self {
                self.el_mut().style.width = Dim::Px(w);
                self
            }
            /// Fixed height in logical points.
            pub fn height(mut self, h: f32) -> Self {
                self.el_mut().style.height = Dim::Px(h);
                self
            }
            /// Width as a percentage (0–100) of the parent.
            pub fn width_percent(mut self, p: f32) -> Self {
                self.el_mut().style.width = Dim::Percent(p);
                self
            }
            /// Height as a percentage (0–100) of the parent.
            pub fn height_percent(mut self, p: f32) -> Self {
                self.el_mut().style.height = Dim::Percent(p);
                self
            }
            pub fn min_width(mut self, w: f32) -> Self {
                self.el_mut().style.min_width = Dim::Px(w);
                self
            }
            pub fn min_height(mut self, h: f32) -> Self {
                self.el_mut().style.min_height = Dim::Px(h);
                self
            }
            pub fn max_width(mut self, w: f32) -> Self {
                self.el_mut().style.max_width = Dim::Px(w);
                self
            }
            pub fn max_height(mut self, h: f32) -> Self {
                self.el_mut().style.max_height = Dim::Px(h);
                self
            }
            /// Grow to fill available space along the parent's main axis.
            pub fn grow(mut self) -> Self {
                self.el_mut().style.flex_grow = 1.0;
                self
            }
            pub fn flex_grow(mut self, g: f32) -> Self {
                self.el_mut().style.flex_grow = g;
                self
            }
            pub fn flex_shrink(mut self, s: f32) -> Self {
                self.el_mut().style.flex_shrink = s;
                self
            }
            /// Padding on all edges; accepts `f32` or `(horizontal, vertical)`.
            pub fn padding(mut self, e: impl Into<Edges>) -> Self {
                self.el_mut().style.padding = e.into();
                self
            }
            /// Margin on all edges; accepts `f32` or `(horizontal, vertical)`.
            pub fn margin(mut self, e: impl Into<Edges>) -> Self {
                self.el_mut().style.margin = e.into();
                self
            }
            /// Cross-axis self-alignment, overriding the parent's `align_items`.
            pub fn align_self(mut self, a: Align) -> Self {
                self.el_mut().style.align_self = Some(a);
                self
            }
            /// Replace the whole style at once.
            pub fn style(mut self, style: Style) -> Self {
                // The size class is set with `.control_size(..)` and is
                // not part of the layout style it replaces.
                let control_size = self.el_mut().style.control_size;
                self.el_mut().style = style;
                self.el_mut().style.control_size = control_size;
                self
            }
        }
    };
}

/// Generates container-only builder methods.
macro_rules! container_methods {
    ($ty:ident) => {
        impl $ty {
            /// Append a child view.
            pub fn child(mut self, child: impl Into<View>) -> Self {
                self.el.children.push(child.into());
                self
            }
            /// Append many child views: anything that converts into a
            /// [`View`], such as builders or strings.
            pub fn children(mut self, children: impl IntoIterator<Item = impl Into<View>>) -> Self {
                self.el
                    .children
                    .extend(children.into_iter().map(Into::into));
                self
            }
            /// Gap between children in logical points.
            pub fn gap(mut self, gap: f32) -> Self {
                self.el.style.gap = gap;
                self
            }
            /// Cross-axis alignment of children.
            pub fn align(mut self, a: Align) -> Self {
                self.el.style.align_items = Some(a);
                self
            }
            /// Main-axis distribution of children.
            pub fn justify(mut self, j: Justify) -> Self {
                self.el.style.justify_content = Some(j);
                self
            }
        }
    };
}

macro_rules! into_view {
    ($ty:ident) => {
        impl From<$ty> for View {
            fn from(b: $ty) -> View {
                View {
                    node: ViewNode::Element(Box::new(b.el)),
                }
            }
        }
    };
}

mod choice;
mod containers;
mod dynamic;
mod element;
mod inputs;
mod interaction;
mod media;
pub(crate) mod menu;
pub(crate) mod presentation;
mod primitives;
mod text;
mod value;

pub use crate::runtime::FocusHandle;
pub use choice::{Checkbox, RadioGroup, Select, Switch};
pub use containers::{Column, Row, Scroll, Spacer, Surface};
pub use dynamic::{list, list_keyed, show, Dyn};
pub(crate) use element::{
    DynView, Element, ElementBuilder, ElementKind, Handlers, Interaction, KeyedDriver, KeyedView,
    ScopedView,
};
pub use inputs::{Button, NumberInput, SecureInput, Slider, TextArea, TextInput};
pub use media::{Divider, Image, ProgressBar};
pub use menu::{Menu, MenuBar, MenuItem};
pub use presentation::Animation;
pub use primitives::{PathBuilder, Shape};
pub use text::Text;
pub use value::{IntoReactive, Reactive};

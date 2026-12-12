//! `VStack` and `HStack`.

use crate::style::{Align, Justify};
use crate::theme::{Length, Space};
use crate::view::{Column, Row, View};

/// The props of a [`VStack`] or [`HStack`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct StackProps {
    /// The gap between children.
    pub spacing: Length,
    /// Cross-axis alignment of the children; `None` stretches them.
    pub align: Option<Align>,
    /// Main-axis distribution of the children; `None` packs them at the
    /// start.
    pub justify: Option<Justify>,
    /// Grow along the parent's main axis to fill the space left over.
    pub grow: bool,
}

impl StackProps {
    /// A vertical stack's defaults: [`Space::Control`] apart, stretched
    /// across.
    pub const fn vertical() -> Self {
        Self {
            spacing: Length::Space(Space::Control, 1.0),
            align: None,
            justify: None,
            grow: false,
        }
    }

    /// A horizontal stack's defaults: [`Space::Control`] apart, centred on
    /// the cross axis. (WS-9 Phase B makes first-baseline alignment the
    /// default.)
    pub const fn horizontal() -> Self {
        Self {
            align: Some(Align::Center),
            ..Self::vertical()
        }
    }
}

macro_rules! stack {
    ($(#[$doc:meta])* $name:ident, $defaults:expr, $container:ident) => {
        $(#[$doc])*
        pub struct $name {
            /// The stack's props.
            pub props: StackProps,
            /// The `content` slot: the stacked views, in order.
            pub content: Vec<View>,
        }

        impl $name {
            /// An empty stack with the default props.
            #[allow(clippy::new_without_default)]
            pub fn new() -> Self {
                Self::with_props($defaults)
            }

            /// An empty stack with `props`.
            pub fn with_props(props: StackProps) -> Self {
                Self {
                    props,
                    content: Vec::new(),
                }
            }

            /// The gap between children: a [`Space`] or points.
            pub fn spacing(mut self, spacing: impl Into<Length>) -> Self {
                self.props.spacing = spacing.into();
                self
            }

            /// Cross-axis alignment of the children.
            pub fn align(mut self, align: Align) -> Self {
                self.props.align = Some(align);
                self
            }

            /// Main-axis distribution of the children.
            pub fn justify(mut self, justify: Justify) -> Self {
                self.props.justify = Some(justify);
                self
            }

            /// Grow to fill the space left along the parent's main axis.
            pub fn grow(mut self) -> Self {
                self.props.grow = true;
                self
            }

            /// Append a child view.
            pub fn child(mut self, child: impl Into<View>) -> Self {
                self.content.push(child.into());
                self
            }

            /// Append many child views.
            pub fn children(mut self, children: impl IntoIterator<Item = impl Into<View>>) -> Self {
                self.content.extend(children.into_iter().map(Into::into));
                self
            }
        }

        impl From<$name> for View {
            fn from(stack: $name) -> View {
                let StackProps {
                    spacing,
                    align,
                    justify,
                    grow,
                } = stack.props;
                let mut c = $container::new().gap(spacing).children(stack.content);
                if let Some(align) = align {
                    c = c.align(align);
                }
                if let Some(justify) = justify {
                    c = c.justify(justify);
                }
                if grow {
                    c = c.grow();
                }
                c.into()
            }
        }
    };
}

stack!(
    /// A vertical stack with semantic spacing: a [`Column`] whose gap is
    /// [`Space::Control`] unless set, resolved against the theme in scope.
    ///
    /// ```
    /// use aluminium_core::prelude::*;
    /// let form: View = VStack::new()
    ///     .child(Text::new("Name"))
    ///     .child(TextInput::new())
    ///     .into();
    /// ```
    VStack,
    StackProps::vertical(),
    Column
);

stack!(
    /// A horizontal stack with semantic spacing: a [`Row`] whose gap is
    /// [`Space::Control`] unless set, its children centred on the cross
    /// axis.
    HStack,
    StackProps::horizontal(),
    Row
);

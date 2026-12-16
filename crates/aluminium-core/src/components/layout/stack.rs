//! `VStack` and `HStack`.

use super::{aligning_visible_edges, ControlSizeScope};
use crate::protocol::ControlSize;
use crate::style::{Align, Justify};
use crate::theme::{Insets, Length, Space};
use crate::view::{Column, Row, View};

/// The props of a [`VStack`] or [`HStack`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct StackProps {
    /// The gap between children.
    pub spacing: Length,
    /// Padding inside the stack, around its children; `None` for none.
    /// Tokens resolve against the theme in scope.
    pub padding: Option<Insets>,
    /// Cross-axis alignment of the children; `None` stretches them.
    pub align: Option<Align>,
    /// Main-axis distribution of the children; `None` packs them at the
    /// start.
    pub justify: Option<Justify>,
    /// Grow along the parent's main axis to fill the space left over.
    pub grow: bool,
    /// The control size the stack's controls inherit (see
    /// [`ControlSizeScope`](super::ControlSizeScope)); `None` leaves them
    /// as they are.
    pub control_size: Option<ControlSize>,
}

impl StackProps {
    /// A vertical stack's defaults: [`Space::Control`] apart, stretched
    /// across.
    pub const fn vertical() -> Self {
        Self {
            spacing: Length::Space(Space::Control, 1.0),
            padding: None,
            align: None,
            justify: None,
            grow: false,
            control_size: None,
        }
    }

    /// A horizontal stack's defaults: [`Space::Control`] apart, first
    /// baselines aligned ([`Align::Baseline`]), so a label, a field and a
    /// button read as one line of text whatever their heights and fonts.
    pub const fn horizontal() -> Self {
        Self {
            align: Some(Align::Baseline),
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
            pub fn gap(mut self, gap: impl Into<Length>) -> Self {
                self.props.spacing = gap.into();
                self
            }

            /// Another name for [`gap`](Self::gap).
            pub fn spacing(self, spacing: impl Into<Length>) -> Self {
                self.gap(spacing)
            }

            /// Padding around the children: a [`Space`], an
            /// [`Insets`](crate::theme::Insets), points, or a
            /// `(horizontal, vertical)` pair. Tokens follow the theme.
            pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
                self.props.padding = Some(padding.into());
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

            /// The control size the stack's controls inherit.
            pub fn control_size(mut self, size: ControlSize) -> Self {
                self.props.control_size = Some(size);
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
                    padding,
                    align,
                    justify,
                    grow,
                    control_size,
                } = stack.props;
                let mut c = $container::new().gap(spacing).children(stack.content);
                if let Some(padding) = padding {
                    c = c.padding(padding);
                }
                if let Some(align) = align {
                    c = c.align(align);
                }
                if let Some(justify) = justify {
                    c = c.justify(justify);
                }
                if grow {
                    c = c.grow();
                }
                let view = aligning_visible_edges(c.into());
                match control_size {
                    Some(size) => ControlSizeScope::new(size, view).into(),
                    None => view,
                }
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
    /// [`Space::Control`] unless set, its children's first baselines
    /// aligned unless set. The gap, the default or one set with
    /// `spacing`, runs between the children's visible edges (a label's
    /// text, a field's bezel), not their frames; a raw [`Row`] spaces
    /// frames.
    ///
    /// ```
    /// use aluminium_core::prelude::*;
    /// let line: View = HStack::new()
    ///     .child(Text::new("Name"))
    ///     .child(TextInput::new())
    ///     .child(Button::new("Save"))
    ///     .into();
    /// ```
    HStack,
    StackProps::horizontal(),
    Row
);

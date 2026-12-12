//! `Inset`.

use crate::theme::{Insets, Space};
use crate::view::{Column, View};

/// The props of an [`Inset`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct InsetProps {
    /// The padding around the content.
    pub insets: Insets,
}

impl Default for InsetProps {
    fn default() -> Self {
        Self {
            insets: Insets::all(Space::Md),
        }
    }
}

/// Pads its content by a theme space: [`Space::Md`] on every edge unless
/// set. The content is stretched across the inset's width.
///
/// ```
/// use aluminium_core::prelude::*;
/// let row: View = Inset::new(Text::new("Wi-Fi")).insets(Insets::ROW).into();
/// ```
pub struct Inset {
    /// The inset's props.
    pub props: InsetProps,
    /// The `content` slot.
    pub content: View,
}

impl Inset {
    /// Pad `content` by the default inset.
    pub fn new(content: impl Into<View>) -> Self {
        Self {
            props: InsetProps::default(),
            content: content.into(),
        }
    }

    /// The padding: a [`Space`], an [`Insets`], points, or a
    /// `(horizontal, vertical)` pair.
    pub fn insets(mut self, insets: impl Into<Insets>) -> Self {
        self.props.insets = insets.into();
        self
    }
}

impl From<Inset> for View {
    fn from(inset: Inset) -> View {
        Column::new()
            .padding(inset.props.insets)
            .child(inset.content)
            .into()
    }
}

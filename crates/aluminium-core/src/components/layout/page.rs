//! `Page`.

use crate::theme::{Insets, Length, Space};
use crate::view::{Column, View};

/// The props of a [`Page`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct PageProps {
    /// The margin between the page's content and its edges.
    pub margin: Insets,
    /// The gap between the page's children.
    pub spacing: Length,
}

impl Default for PageProps {
    fn default() -> Self {
        Self {
            margin: Insets::all(Space::WindowMargin),
            spacing: Length::Space(Space::Control, 1.0),
        }
    }
}

/// The content root of a window or pane: fills the space it is given and
/// keeps its content [`Space::WindowMargin`] from the edges, stacking its
/// children [`Space::Control`] apart.
///
/// A page is exactly as tall as its container, not at least as tall as its
/// content, so a growing `Scroll` inside it scrolls instead of stretching
/// the page. (Clamping to `content_max_width`, scrolling on overflow and
/// window insets arrive in WS-9 Phase B.)
///
/// ```
/// use aluminium_core::prelude::*;
/// let ui: View = Page::new()
///     .child(Text::new("Nothing here yet").text_style(TextRole::Title2))
///     .into();
/// ```
pub struct Page {
    /// The page's props.
    pub props: PageProps,
    /// The `content` slot: the page's views, stacked in order.
    pub content: Vec<View>,
}

impl Page {
    /// An empty page with the default props.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_props(PageProps::default())
    }

    /// An empty page with `props`.
    pub fn with_props(props: PageProps) -> Self {
        Self {
            props,
            content: Vec::new(),
        }
    }

    /// The margin: a [`Space`], an [`Insets`], points, or a
    /// `(horizontal, vertical)` pair.
    pub fn margin(mut self, margin: impl Into<Insets>) -> Self {
        self.props.margin = margin.into();
        self
    }

    /// The gap between children: a [`Space`] or points.
    pub fn spacing(mut self, spacing: impl Into<Length>) -> Self {
        self.props.spacing = spacing.into();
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

impl From<Page> for View {
    fn from(page: Page) -> View {
        Column::new()
            .padding(page.props.margin)
            .gap(page.props.spacing)
            .grow()
            // A zero floor, not flexbox's content-sized one: the page is
            // its container's height, and overflow scrolls or clips inside.
            .min_height(0.0)
            .children(page.content)
            .into()
    }
}

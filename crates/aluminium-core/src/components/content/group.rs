//! `Group`.

use super::slot::{tagged, tags};
use super::style;
use crate::components::layout::aligning_visible_edges;
use crate::theme::{ControlState, Insets, Length, Space, TextRole};
use crate::view::{Column, ElementBuilder, Surface, Text, View};

/// The props of a [`Group`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct GroupProps {
    /// The title above the group.
    pub title: Option<String>,
    /// The padding inside the group's surface.
    pub padding: Insets,
    /// The gap between the group's children.
    pub spacing: Length,
}

impl Default for GroupProps {
    fn default() -> Self {
        Self {
            title: None,
            padding: Insets::ROW,
            spacing: Space::Control.into(),
        }
    }
}

/// A titled container: its content on the theme's group surface, with the
/// title [`Space::SectionHeader`] above it.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::Group;
/// let group: View = Group::new("Network")
///     .child(Text::new("Connected"))
///     .into();
/// ```
pub struct Group {
    /// The group's props.
    pub props: GroupProps,
    /// The `content` slot: the group's views, stacked in order.
    pub content: Vec<View>,
}

impl Group {
    /// A group titled `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            props: GroupProps {
                title: Some(title.into()),
                ..GroupProps::default()
            },
            content: Vec::new(),
        }
    }

    /// A group without a title.
    pub fn untitled() -> Self {
        Self {
            props: GroupProps::default(),
            content: Vec::new(),
        }
    }

    /// The padding inside the surface: a [`Space`], an [`Insets`], points,
    /// or a `(horizontal, vertical)` pair.
    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.props.padding = padding.into();
        self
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

impl From<Group> for View {
    fn from(group: Group) -> View {
        let GroupProps {
            title,
            padding,
            spacing,
        } = group.props;
        let mut surface = Surface::new()
            .padding(padding)
            .gap(spacing)
            .children(group.content);
        if let Some(title) = &title {
            surface = surface.a11y_label(title.clone());
        }
        // The platform's own group box where the backend paints one and
        // the theme does not draw its own; the theme's group style else.
        let surface = if super::form::native_group_surface() {
            surface.role(crate::protocol::SurfaceRole::Group)
        } else {
            style::paint(surface, |c| c.group, || ControlState::Rest)
        };
        // Its content, and its title over the card, are aligned by their
        // text: a label's text, not its frame, meets the padding's edge
        // and the card's.
        let surface = aligning_visible_edges(tagged(surface, tags::GROUP).into()).part("box");
        // The same with and without a title, so the content keeps its
        // widgets when the group gets one: a column around the box, not
        // there for the layout while the box is alone.
        match title {
            None => {
                let mut alone = Column::new().child(surface);
                alone.el_mut().transparent = true;
                alone.into()
            }
            Some(title) => aligning_visible_edges(
                Column::new()
                    .gap(Space::SectionHeader)
                    .child(
                        View::from(tagged(
                            Text::new(title).text_style(TextRole::Headline),
                            tags::GROUP_TITLE,
                        ))
                        .part("title"),
                    )
                    .child(surface)
                    .into(),
            ),
        }
    }
}

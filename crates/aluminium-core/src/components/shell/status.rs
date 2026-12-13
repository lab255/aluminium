//! `StatusBar`.

use super::tags;
use crate::components::content::{paint_component, slot_tagged};
use crate::components::layout::ControlSizeScope;
use crate::protocol::ControlSize;
use crate::style::Align;
use crate::theme::{ColorToken, Insets, Space, TextRole};
use crate::view::{Row, Spacer, Surface, Text, View};

/// The props of a [`StatusBar`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct StatusBarProps {}

/// Leading and trailing status items along the bottom of a window
/// (`DESIGN_SYSTEM.md` §5.2): composed on every platform, on the toolbar
/// style, with small controls and footnote text in the secondary colour.
/// Put it last in the window's content.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::StatusBar;
/// let bar: View = StatusBar::new().text("12 items").trailing_text("Synced").into();
/// ```
#[derive(Default)]
pub struct StatusBar {
    pub props: StatusBarProps,
    /// The `leading` slot.
    pub leading: Vec<View>,
    /// The `trailing` slot.
    pub trailing: Vec<View>,
}

impl StatusBar {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a leading item.
    pub fn leading(mut self, item: impl Into<View>) -> Self {
        self.leading.push(item.into());
        self
    }

    /// Append a trailing item.
    pub fn trailing(mut self, item: impl Into<View>) -> Self {
        self.trailing.push(item.into());
        self
    }

    /// Append leading status text.
    pub fn text(self, text: impl Into<String>) -> Self {
        self.leading(status_text(text.into()))
    }

    /// Append trailing status text.
    pub fn trailing_text(self, text: impl Into<String>) -> Self {
        self.trailing(status_text(text.into()))
    }
}

fn status_text(text: String) -> Text {
    Text::new(text)
        .text_style(TextRole::Footnote)
        .color(ColorToken::SecondaryLabel)
}

impl From<StatusBar> for View {
    fn from(bar: StatusBar) -> View {
        let mut row = Row::new().gap(Space::Control).align(Align::Center);
        for item in bar.leading {
            row = row.child(item);
        }
        row = row.child(Spacer::new());
        for item in bar.trailing {
            row = row.child(item);
        }
        let surface = paint_component(
            Surface::new()
                .padding(Insets::from((Space::RowInsetHorizontal, Space::Xs)))
                .child(row),
            |c| c.toolbar,
        );
        ControlSizeScope::new(ControlSize::Small, slot_tagged(surface, tags::STATUS_BAR)).into()
    }
}

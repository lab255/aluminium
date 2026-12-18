//! `StatusBar`.

use super::tags;
use crate::components::content::{paint_component, slot_tagged};
use crate::components::layout::ControlSizeScope;
use crate::protocol::ControlSize;
use crate::style::Align;
use crate::theme::{
    use_theme, ColorToken, ComponentStyle, Insets, Length, Platform, Space, StateStyle, TextRole,
};
use crate::view::{Column, Row, Spacer, Surface, Text, View};

/// The props of a [`StatusBar`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct StatusBarProps {}

/// Leading and trailing status items along the bottom of a window
/// (`DESIGN_SYSTEM.md` §5.2): composed on every platform, on the toolbar
/// style, with small controls and footnote text in the secondary colour.
/// Put it last in the window's content.
///
/// GNOME's apps have no status bar, so under the GNOME idiom it is hidden
/// (it takes no space and is not in the accessibility tree): show what it
/// says elsewhere there, such as a count in the list's header, where
/// [`StatusBar::shown`] is false.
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

    /// Whether the idiom in scope shows a status bar: everywhere but
    /// GNOME. Tracked, so a view that reads it follows an idiom change.
    pub fn shown() -> bool {
        use_theme().with(|t| shown_on(t.idiom.platform))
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

/// Whether `platform`'s idiom has status bars: GNOME's has none (the HIG
/// puts counts and status in the content, a list's header or a banner).
fn shown_on(platform: Platform) -> bool {
    platform != Platform::Linux
}

fn status_text(text: String) -> Text {
    Text::new(text)
        .text_style(TextRole::Footnote)
        .color(ColorToken::SecondaryLabel)
}

impl From<StatusBar> for View {
    fn from(bar: StatusBar) -> View {
        let theme = use_theme();
        let mut row = Row::new().gap(Space::Control).align(Align::Center);
        for item in bar.leading {
            row = row.child(item);
        }
        row = row.child(Spacer::new());
        for item in bar.trailing {
            row = row.child(item);
        }
        // The bar's border is one divider along its top: its other sides
        // lie on the window's edges, where a box would double the window
        // frame (R5-W12). The divider takes the style's border colour and
        // width; the bar keeps its fill.
        let hairline = theme.with(|t| {
            t.components
                .toolbar
                .rest
                .border_width
                .map_or(0.0, |w| w.resolve(t))
        });
        // The divider takes its line from the top padding, so the bar is
        // as tall, and its text sits where it did, as when the border was
        // drawn over the padding.
        let inset = theme.with(|t| {
            let xs = t.space(Space::Xs);
            if xs > 0.0 {
                (xs - hairline).max(0.0) / xs
            } else {
                0.0
            }
        });
        let padding = Insets {
            top: Length::Space(Space::Xs, inset),
            ..Insets::from((Space::RowInsetHorizontal, Space::Xs))
        };
        // Decoration only: assistive tools see the bar's content alone.
        let divider = paint_component(Surface::new().height(hairline).a11y_hidden(true), |c| {
            ComponentStyle::new(StateStyle {
                background: c.toolbar.rest.border,
                ..StateStyle::default()
            })
        });
        let surface = paint_component(
            Surface::new()
                .hidden(move || theme.with(|t| !shown_on(t.idiom.platform)))
                .child(Column::new().child(divider).child(row.padding(padding))),
            |c| {
                let mut bar = c.toolbar;
                bar.rest.border = None;
                bar.rest.border_width = None;
                bar
            },
        );
        ControlSizeScope::new(ControlSize::Small, slot_tagged(surface, tags::STATUS_BAR)).into()
    }
}

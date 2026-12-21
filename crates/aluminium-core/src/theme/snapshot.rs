//! A theme as it is at one moment, for a backend that draws something
//! itself (a drawn menu): see [`UiCore::theme_at`](crate::UiCore::theme_at).

use super::{Color, TextRole, Theme, TypeStyle};
use crate::protocol::{Appearance, ColorValue, TextStyle, WidgetId, WindowId};

/// Where a backend asks for the theme ([`UiCore::theme_at`](crate::UiCore::theme_at)).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ThemePlace {
    /// Around a widget that has, or shows, a context menu: the innermost
    /// [`ThemeScope`](super::ThemeScope) it is in, else its window's theme.
    Widget(WidgetId),
    /// A window's own theme: what its toolbar and menu bar are in.
    Window(WindowId),
    /// The app's theme: a status item has no window.
    App,
}

/// The theme of a place in the app, resolved: plain data that stays as it
/// was when the app's theme changes. Two are equal while nothing drawn with
/// them would differ, so a backend can ask again and compare.
#[derive(Clone, PartialEq, Debug)]
pub struct ThemeSnapshot {
    // On the heap, as every `Theme` a frame would otherwise hold is.
    theme: Box<Theme>,
    appearance: Appearance,
    increase_contrast: bool,
    body: TextStyle,
}

impl ThemeSnapshot {
    pub(crate) fn new(
        theme: Box<Theme>,
        appearance: Appearance,
        increase_contrast: bool,
        body: TextStyle,
    ) -> Self {
        Self {
            theme,
            appearance,
            increase_contrast,
            body,
        }
    }

    /// The snapshot in `appearance`: for a place without a window, whose
    /// appearance only the backend knows ([`ThemePlace::App`]).
    pub fn in_appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
        self
    }

    /// The theme's tokens.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    /// Whether the high-contrast palette applies, by the platform's setting
    /// and the theme's own ([`Theme::contrast`]).
    pub fn high_contrast(&self) -> bool {
        self.theme.resolves_high(self.increase_contrast)
    }

    /// `color` in this theme, appearance and contrast. A system colour stays
    /// one, for the backend to look up.
    pub fn resolve(&self, color: impl Into<Color>) -> ColorValue {
        self.theme
            .resolve_with(color, self.appearance, self.increase_contrast)
    }

    /// The font of `role`, as [`ThemeHandle::type_style`](super::ThemeHandle::type_style)
    /// gives it.
    pub fn type_style(&self, role: TextRole) -> TypeStyle {
        self.theme.type_scale.resolve(role, &self.body)
    }
}

//! How a drawn menu looks (wave 6, W6-M1): [`Components::menu`] and
//! [`Components::menu_item`], and [`MenuLook`], both resolved for a
//! backend that draws menus itself.

use super::{
    Color, ColorToken as T, ComponentStyle, Components, ControlState, Elevation, Insets, Length,
    MetricToken as M, StateStyle, TextRole, ThemeSnapshot, TypeStyle,
};
use crate::protocol::{ColorValue, CornerRadii};
use crate::style::Edges;

/// A menu: a floating surface, so its fill and shadow are its elevation's.
/// Its padding is also how far a highlighted row's fill stays from the
/// menu's sides and from its neighbours.
#[inline(never)]
pub(super) fn menu() -> ComponentStyle {
    ComponentStyle::new(
        StateStyle::default()
            .foreground(T::Label)
            .border(T::GroupBorder, M::StrokeHairline)
            .radius(M::RadiusLarge)
            .padding((M::SpacingXs, M::SpacingXxs))
            .elevation(Elevation::Overlay),
    )
}

/// One item: `height` is its share of the menu, highlight and gap
/// together; `padding` is inside the highlight.
#[inline(never)]
pub(super) fn menu_item() -> ComponentStyle {
    ComponentStyle {
        rest: StateStyle::default()
            .foreground(T::Label)
            .radius(M::RadiusMedium)
            .padding((M::SpacingMd, 0.0))
            .height(M::ControlHeightRegular),
        hover: StateStyle::default().background(T::FillHover),
        pressed: StateStyle::default().background(T::FillPressed),
        disabled: StateStyle::default().foreground(T::TertiaryLabel),
        ..ComponentStyle::default()
    }
}

/// WinUI's MenuFlyoutItem: 11 points beside its content, and the subtle
/// fill under the pointer. That fill is the selection's, which a contrast
/// theme draws in its own Highlight and HighlightText; pressed stays the
/// same rather than losing them.
#[inline(never)]
pub(super) fn fluent(c: &mut Components) {
    let highlight = StateStyle::default()
        .background(T::SelectedBackground)
        .foreground(T::SelectedLabel);
    c.menu_item.rest.padding = Some(Insets::symmetric(Length::Points(11.0), Length::Points(0.0)));
    c.menu_item.hover = highlight;
    c.menu_item.pressed = highlight;
}

/// One item's colours in one state.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct MenuItemLook {
    /// The highlight's fill, over the menu's.
    pub background: Option<ColorValue>,
    /// The title, icon and check or radio mark.
    pub text: ColorValue,
    /// The shortcut and a submenu's chevron.
    pub secondary: ColorValue,
    /// The title and icon of a destructive item.
    pub destructive: ColorValue,
}

/// A drawn menu's colours, sizes and font, resolved: everything in logical
/// points. From [`ThemeSnapshot::menu`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct MenuLook {
    pub background: ColorValue,
    pub border: ColorValue,
    pub border_width: f32,
    pub radius: f32,
    /// Around the items. `left` and `top` are also how far a highlight
    /// stays inside its row.
    pub padding: Edges,
    /// None where the theme casts none and at high contrast, where the
    /// border shows the menu's edge.
    pub shadow: Option<crate::protocol::Shadow>,
    pub separator: ColorValue,
    pub separator_width: f32,
    /// A row's height, its highlight and the gap around it together.
    pub item_height: f32,
    pub item_radius: f32,
    /// Inside the highlight.
    pub item_padding: Edges,
    pub rest: MenuItemLook,
    /// Under the pointer, chosen with the keyboard, or with its submenu
    /// open.
    pub highlighted: MenuItemLook,
    pub pressed: MenuItemLook,
    pub disabled: MenuItemLook,
    pub font: TypeStyle,
}

impl ThemeSnapshot {
    /// How a drawn menu looks here: [`Components::menu`] and
    /// [`Components::menu_item`], resolved.
    #[inline(never)]
    pub fn menu(&self) -> MenuLook {
        let theme = self.theme();
        let menu = theme.components.menu.rest;
        let item = &theme.components.menu_item;
        let points = |length: Option<Length>| length.map_or(0.0, |l| l.resolve(theme));
        let edges = |insets: Option<Insets>| insets.map(|i| i.resolve(theme)).unwrap_or_default();
        MenuLook {
            background: self.resolve(
                menu.resolved_background(theme)
                    .unwrap_or(Color::Token(T::ElevatedBackground)),
            ),
            border: self.resolve(menu.border.unwrap_or(Color::Token(T::Separator))),
            border_width: points(menu.border_width),
            radius: points(menu.radius),
            padding: edges(menu.padding),
            shadow: menu
                .resolved_shadow(theme)
                .filter(|_| !self.high_contrast())
                .map(|s| crate::protocol::Shadow {
                    color: self.resolve(s.color),
                    offset_x: s.offset_x,
                    offset_y: s.offset_y,
                    blur: s.blur,
                }),
            separator: self.resolve(T::Separator),
            separator_width: M::StrokeHairline.times(1.0).resolve(theme),
            item_height: points(item.rest.height),
            item_radius: points(item.rest.radius),
            item_padding: edges(item.rest.padding),
            rest: self.menu_item(ControlState::Rest),
            highlighted: self.menu_item(ControlState::Hover),
            pressed: self.menu_item(ControlState::Pressed),
            disabled: self.menu_item(ControlState::Disabled),
            font: self.type_style(TextRole::Body),
        }
    }

    /// The colours of an item in `state`. Where the state has a text colour
    /// of its own (a contrast theme's HighlightText on Highlight, disabled
    /// text), every part of the item takes it: the shortcut's and the
    /// destructive colour are solved on the menu's own fill only.
    fn menu_item(&self, state: ControlState) -> MenuItemLook {
        let item = &self.theme().components.menu_item;
        let label = |s: StateStyle| self.resolve(s.foreground.unwrap_or(Color::Token(T::Label)));
        let style = item.resolve(state);
        let text = label(style);
        let own = |token: T| {
            if text == label(item.rest) {
                self.resolve(token)
            } else {
                text
            }
        };
        MenuItemLook {
            background: style.background.map(|c| self.resolve(c)),
            text,
            secondary: own(T::SecondaryLabel),
            destructive: own(T::Danger),
        }
    }
}

impl MenuLook {
    /// The menu's corners.
    pub fn corners(&self) -> CornerRadii {
        CornerRadii::all(self.radius)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Appearance, Rgba, SystemColor, TextStyle};
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    use crate::theme::kit::{built_in_kits, contrast_models, reference_system_color};
    use crate::theme::{Contrast, Platform, Theme};

    fn look(theme: &Theme, appearance: Appearance, high: bool) -> MenuLook {
        // What the Win32 backend reports: Segoe UI Variable at 14.
        let body = TextStyle {
            size: 14.0,
            ..TextStyle::default()
        };
        ThemeSnapshot::new(Box::new(theme.clone()), appearance, high, body).menu()
    }

    /// The text of every kind of item reads on its fill, in every state a
    /// menu draws, in light and dark at every contrast: 4.5:1, and 7:1 for
    /// the title at high contrast. The Windows preset on Windows and every
    /// built-in kit on every platform. (The macOS and GNOME presets are
    /// never drawn: their platforms' menus are native.)
    #[test]
    fn menu_text_reads_in_every_state_of_every_theme_a_menu_is_drawn_in() {
        let mut themes = vec![(
            "Fluent".to_string(),
            Theme::for_platform(Platform::Windows),
            Platform::Windows,
        )];
        for kit in built_in_kits() {
            for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
                themes.push((kit.name.clone(), kit.build_for(platform), platform));
                let mut high = kit.clone();
                high.contrast = Contrast::High;
                let name = format!("{} (high)", kit.name);
                themes.push((name, high.build_for(platform), platform));
            }
        }
        let mut failures = Vec::new();
        for (name, theme, platform) in themes {
            for (high, system) in contrast_models(platform) {
                for appearance in [Appearance::Light, Appearance::Dark] {
                    // Without a contrast theme the Fluent preset keeps its
                    // standard palette (`Theme::resolves_high`).
                    let asked = high && (system || !theme.high_contrast_follows_os());
                    let look = look(&theme, appearance, asked);
                    let rgba = |c: ColorValue| match c {
                        ColorValue::System(s) => {
                            reference_system_color(platform, s, appearance, system)
                        }
                        ColorValue::Rgba(c) => c,
                    };
                    let menu = composite(rgba(look.background), Rgba::rgb(128, 128, 128));
                    assert_eq!(rgba(look.background).a, 255, "{name}: opaque");
                    for (state, item) in [
                        ("at rest", look.rest),
                        ("highlighted", look.highlighted),
                        ("pressed", look.pressed),
                    ] {
                        let fill = item.background.map_or(menu, |c| composite(rgba(c), menu));
                        for (part, color, min) in [
                            ("title", item.text, if asked { 7.0 } else { 4.5 }),
                            ("shortcut", item.secondary, 4.5),
                            ("destructive", item.destructive, 4.5),
                        ] {
                            let ratio = contrast_ratio(composite(rgba(color), fill), fill);
                            if ratio < min {
                                failures.push(format!(
                                    "{name} {platform:?} {appearance:?} high {high} system \
                                     {system}: {part} {state} {ratio:.2}:1"
                                ));
                            }
                        }
                        if state != "at rest" {
                            assert_ne!(fill, menu, "{name} {appearance:?}: {state} shows");
                        }
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// WinUI's MenuFlyout, from the Fluent tokens.
    #[test]
    fn the_fluent_menu_is_winuis() {
        let look = look(&Theme::fluent(), Appearance::Light, false);
        assert_eq!((look.radius, look.item_radius), (8.0, 4.0));
        assert_eq!(look.item_height, 32.0);
        assert_eq!((look.padding.left, look.padding.top), (4.0, 2.0));
        assert_eq!(look.item_padding.left, 11.0);
        assert_eq!((look.font.size, look.font.line_height), (14.0, 20.0));
        assert!(look.shadow.is_some());
        assert_eq!(
            look.rest.destructive,
            ColorValue::Rgba(Rgba::rgb(196, 43, 28))
        );
        assert_ne!(look.rest.text, look.disabled.text);
    }

    /// Under a contrast theme every colour is one of its own, the item
    /// under the pointer is Highlight with everything on it in
    /// HighlightText, and there is no shadow.
    #[test]
    fn a_contrast_theme_draws_the_whole_menu_in_its_own_colours() {
        use SystemColor as S;
        let look = look(&Theme::fluent(), Appearance::Dark, true);
        let sys = ColorValue::System;
        assert_eq!(look.background, sys(S::ControlBackground));
        assert_eq!(look.border, sys(S::Label));
        assert_eq!(look.shadow, None);
        for item in [look.highlighted, look.pressed] {
            assert_eq!(item.background, Some(sys(S::SelectedContentBackground)));
            for part in [item.text, item.secondary, item.destructive] {
                assert_eq!(part, sys(S::SelectedContentText));
            }
        }
        let disabled = look.disabled;
        assert_eq!(disabled.text, sys(S::TertiaryLabel));
        assert_eq!(disabled.destructive, disabled.text);
    }

    /// The table is written in tokens, so a theme's own edits reach menus.
    #[test]
    fn a_themes_edits_reach_its_menus() {
        let mut theme = Theme::aluminium();
        theme.metrics.radius.large = 3.0;
        theme.metrics.control_height_regular = 40.0;
        theme = theme.with_color(T::Danger, Rgba::rgb(1, 2, 3));
        theme.components.menu.rest.background = Some(Rgba::rgb(9, 9, 9).into());
        let look = look(&theme, Appearance::Light, false);
        assert_eq!((look.radius, look.item_height), (3.0, 40.0));
        assert_eq!(look.background, ColorValue::Rgba(Rgba::rgb(9, 9, 9)));
        assert_eq!(look.rest.destructive, ColorValue::Rgba(Rgba::rgb(1, 2, 3)));
    }
}

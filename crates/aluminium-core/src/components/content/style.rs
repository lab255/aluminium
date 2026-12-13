//! Container styles for the composed pieces, and the helpers that apply a
//! style's metrics to a surface reactively.
//!
//! The styles come from the theme's component table
//! (`theme.components`: `group`, `list`, `list_row`, `banner`), so every
//! theme and design kit restyles them. The content components add only
//! what the table leaves to them: a selected row in a focused list takes
//! the selected-content colours (`SelectedBackground`, `SelectedLabel`).

use crate::protocol::{Prop, Rgba};
use crate::theme::{
    self, Color, ColorToken, ComponentStyle, ControlState, Length, StateStyle, Theme,
};
use crate::view::{ElementBuilder, Surface};
use std::rc::Rc;

/// Fully transparent: a surface that paints nothing in this state. No
/// colour token means "no fill", and a surface's background must always be
/// set (a re-presented surface keeps the props it had), so this is the one
/// colour literal the content components use.
pub(crate) const CLEAR: Rgba = Rgba::new(0, 0, 0, 0);

/// The container styles the content components use.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct ContentStyles {
    /// The background behind a grouped form section or a [`Group`](super::Group).
    pub group: ComponentStyle,
    /// A list row; `selected` is the selected row in a focused list, and
    /// `pressed` the selected row in a list without focus.
    pub list_row: ComponentStyle,
    /// The surface of a list.
    pub list: ComponentStyle,
    /// A sidebar's row; `selected` and `pressed` as for `list_row`.
    pub sidebar_row: ComponentStyle,
    /// A banner, before its severity's colours are applied.
    pub banner: ComponentStyle,
}

/// The container styles for `theme`, from its component table.
pub fn content_styles(theme: &Theme) -> ContentStyles {
    let c = &theme.components;
    let row = c.list_row;
    let selected = |row: ComponentStyle| ComponentStyle {
        selected: StateStyle::default()
            .background(ColorToken::SelectedBackground)
            .foreground(ColorToken::SelectedLabel)
            .or(row.selected),
        ..row
    };
    ContentStyles {
        sidebar_row: selected(c.sidebar_row),
        group: c.group,
        list: c.list,
        banner: c.banner,
        list_row: ComponentStyle {
            selected: StateStyle::default()
                .background(ColorToken::SelectedBackground)
                .foreground(ColorToken::SelectedLabel)
                .or(row.selected),
            ..row
        },
    }
}

/// Paint `surface` with a container style in a state chosen reactively:
/// background and shadow (the style's own, else its elevation's), border
/// colour and width, and corner radius, each a
/// reactive prop that follows the theme in scope (and `pick` and `state`,
/// when they read signals). Every prop is always set, so
/// a surface re-presented in another state never keeps a stale value.
pub(crate) fn paint(
    surface: Surface,
    pick: impl Fn(&ContentStyles) -> ComponentStyle + 'static,
    state: impl Fn() -> ControlState + 'static,
) -> Surface {
    paint_with(surface, move |t| pick(&content_styles(t)), state)
}

/// [`paint`] with a style picked from the whole theme.
pub(crate) fn paint_with(
    mut surface: Surface,
    pick: impl Fn(&Theme) -> ComponentStyle + 'static,
    state: impl Fn() -> ControlState + 'static,
) -> Surface {
    let state = Rc::new(state);
    let pick = Rc::new(pick);
    // One theme lookup per prop, made on the prop's first run (at mount,
    // where the scope and window are known).
    let el = surface.el_mut();
    {
        let (state, pick) = (state.clone(), pick.clone());
        let theme = Rc::new(theme::LazyTheme::default());
        el.push_dyn_prop(
            Prop::Background(CLEAR.into()),
            Rc::new(move || {
                let theme = theme.get();
                // The style's own fill, else its elevation's (a tinted kit
                // fills raised surfaces instead of shadowing them).
                let background = theme.with(|t| pick(t).resolve(state()).resolved_background(t));
                Prop::Background(theme.resolve(background.unwrap_or(Color::Rgba(CLEAR))))
            }),
        );
    }
    {
        // The style's own shadow, else its elevation's: a toast floats at
        // the Overlay level, a dialog at the Dialog level, as the kit draws
        // them.
        let (state, pick) = (state.clone(), pick.clone());
        let theme = Rc::new(theme::LazyTheme::default());
        el.push_dyn_prop(
            Prop::Shadow(None),
            Rc::new(move || {
                let theme = theme.get();
                let shadow = theme.with(|t| pick(t).resolve(state()).resolved_shadow(t));
                Prop::Shadow(shadow.map(|s| {
                    crate::protocol::Shadow::new(
                        theme.resolve(s.color),
                        s.offset_x,
                        s.offset_y,
                        s.blur,
                    )
                }))
            }),
        );
    }
    {
        let (state, pick) = (state.clone(), pick.clone());
        let theme = Rc::new(theme::LazyTheme::default());
        el.push_dyn_prop(
            Prop::BorderColor(CLEAR.into()),
            Rc::new(move || {
                let theme = theme.get();
                let color = theme
                    .with(|t| pick(t).resolve(state()))
                    .border
                    .unwrap_or(Color::Rgba(CLEAR));
                Prop::BorderColor(theme.resolve(color))
            }),
        );
    }
    {
        let (state, pick) = (state.clone(), pick.clone());
        let theme = Rc::new(theme::LazyTheme::default());
        el.push_dyn_prop(
            Prop::BorderWidth(0.0),
            Rc::new(move || {
                let theme = theme.get();
                Prop::BorderWidth(theme.with(|t| {
                    let style = pick(t).resolve(state());
                    length(style.border_width, t)
                }))
            }),
        );
    }
    {
        let theme = Rc::new(theme::LazyTheme::default());
        el.push_dyn_prop(
            Prop::CornerRadius(0.0),
            Rc::new(move || {
                let theme = theme.get();
                Prop::CornerRadius(theme.with(|t| {
                    let style = pick(t).resolve(state());
                    length(style.radius, t)
                }))
            }),
        );
    }
    surface
}

/// An optional style length in points, 0 when unset.
fn length(length: Option<Length>, theme: &Theme) -> f32 {
    length.map_or(0.0, |l| l.resolve(theme))
}

/// Paint `surface` at rest with a component style from the theme's table
/// (`theme.components`), following the theme in scope: background, border
/// colour and width, and corner radius. For the shell's containers
/// (dialogs, toasts, badges, tabs, a composed status bar).
pub(crate) fn paint_component(
    surface: Surface,
    pick: impl Fn(&theme::Components) -> ComponentStyle + 'static,
) -> Surface {
    paint_component_in(surface, pick, || ControlState::Rest)
}

/// [`paint_component`] in a state chosen reactively.
pub(crate) fn paint_component_in(
    surface: Surface,
    pick: impl Fn(&theme::Components) -> ComponentStyle + 'static,
    state: impl Fn() -> ControlState + 'static,
) -> Surface {
    let pick = Rc::new(pick);
    paint_with(surface, move |t| pick(&t.components), state)
}

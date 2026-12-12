//! Container styles for the composed pieces, and the helpers that apply a
//! style's metrics to a surface reactively.
//!
//! `DESIGN_SYSTEM.md` §4.3 gives `Components` container styles (`group`,
//! `list_row`, `banner`, …). `theme/components.rs` belongs to WS-2 Phase B,
//! so until those land there these are the local defaults the components
//! read: written against tokens only, never copied values, so they follow
//! every theme and kit. When `Components` gains them, [`content_styles`]
//! reads the theme's instead and this table goes.

use crate::protocol::{Prop, Rgba};
use crate::theme::{
    self, Color, ColorToken, ComponentStyle, ControlState, Length, MetricToken, StateStyle, Theme,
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
    /// A banner, before its severity colour is applied to the border.
    pub banner: ComponentStyle,
}

impl Default for ContentStyles {
    fn default() -> Self {
        Self {
            group: ComponentStyle::new(
                StateStyle::default()
                    .background(ColorToken::ControlBackground)
                    .border(ColorToken::Separator, MetricToken::BorderWidth)
                    .radius(MetricToken::RadiusLarge),
            ),
            list_row: ComponentStyle {
                rest: StateStyle::default()
                    .background(CLEAR)
                    .foreground(ColorToken::Label)
                    .radius(MetricToken::RadiusSmall),
                selected: StateStyle::default()
                    .background(ColorToken::Accent)
                    .foreground(ColorToken::OnAccent),
                pressed: StateStyle::default().background(ColorToken::FillPressed),
                ..ComponentStyle::default()
            },
            list: ComponentStyle::new(
                StateStyle::default()
                    .background(ColorToken::ControlBackground)
                    .border(ColorToken::Separator, MetricToken::BorderWidth)
                    .radius(MetricToken::RadiusMedium),
            ),
            banner: ComponentStyle::new(
                StateStyle::default()
                    .background(ColorToken::ControlBackground)
                    .border(ColorToken::Separator, MetricToken::BorderWidth)
                    .radius(MetricToken::RadiusMedium),
            ),
        }
    }
}

/// The container styles for `theme`: the local defaults until `Components`
/// carries them (WS-2 Phase B).
pub fn content_styles(_theme: &Theme) -> ContentStyles {
    ContentStyles::default()
}

/// Paint `surface` with a container style in a state chosen reactively:
/// background, border colour and width, and corner radius, each a
/// reactive prop that follows the theme in scope (and `state` and
/// `override_border`, when they read signals). Every prop is always set, so
/// a surface re-presented in another state never keeps a stale value.
pub(crate) fn paint(
    mut surface: Surface,
    pick: impl Fn(&ContentStyles) -> ComponentStyle + 'static,
    state: impl Fn() -> ControlState + 'static,
    override_border: Option<Rc<dyn Fn() -> Color>>,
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
                let style = theme.with(|t| pick(&content_styles(t)).resolve(state()));
                Prop::Background(theme.resolve(style.background.unwrap_or(Color::Rgba(CLEAR))))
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
                let color = match &override_border {
                    Some(color) => color(),
                    None => theme
                        .with(|t| pick(&content_styles(t)).resolve(state()))
                        .border
                        .unwrap_or(Color::Rgba(CLEAR)),
                };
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
                    let style = pick(&content_styles(t)).resolve(state());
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
                    let style = pick(&content_styles(t)).resolve(state());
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

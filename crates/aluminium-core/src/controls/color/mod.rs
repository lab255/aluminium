//! The colour picker (`WAVE6.md` §5): a well that opens a panel, the panel
//! in the page, or swatches.
//!
//! One state, [`Picker`](state::Picker), holds the colour being edited; the
//! well ([`well`]), the panel ([`panel`]) and the swatches ([`swatches`])
//! are views of it. What a colour is while it is edited, and as hex, is
//! [`model`], which knows no views; what the parts and the colours are
//! called is [`names`].
//!
//! A well is the platform's own where the backend has one and the app asks
//! for nothing its panel cannot do ([`native`]); it is drawn otherwise, under
//! a kit theme and with `.control_style(ControlStyle::Themed)`. The panel in
//! the page and the swatches are always drawn.

mod model;
mod names;
mod native;
mod panel;
mod state;
mod swatches;
mod well;

#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod tests;

pub use names::{ColorNames, ColorStrings};

use super::dispatch::{by_tier, current_capabilities, Common};
use super::state::Model;
use super::Tier;
use crate::protocol::{ColorUpdate, ControlSize, Prop, Rgba};
use crate::reactive::Signal;
use crate::style::Dim;
use crate::theme::ControlStyle;
use crate::view::{
    Element, ElementKind, FocusHandle, IntoReactive, Reactive, ScopedView, View, ViewNode,
};
use state::Choice;
use std::rc::Rc;

/// How a colour picker looks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum ColorPickerStyle {
    /// A well that opens the platform's panel. The default.
    #[default]
    Automatic,
    /// A well that opens a panel.
    Well,
    /// The panel itself, in the page.
    Inline,
    /// The palette alone: colours to choose from.
    Swatches,
}

/// What Escape does in a colour well's flyout. (A click outside, and
/// Return, always close it and keep the colour.)
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum FlyoutEscape {
    /// Close it and restore the colour from before it opened, as Escape
    /// cancels elsewhere. The default.
    #[default]
    Revert,
    /// Close it and keep the new colour.
    Keep,
}

/// The props of a [`ColorPicker`].
#[derive(Clone)]
#[non_exhaustive]
pub struct ColorPickerProps {
    pub value: Reactive<Rgba>,
    pub style: ColorPickerStyle,
    /// Whether the user can choose an alpha; a chosen colour is opaque
    /// otherwise.
    pub alpha: Reactive<bool>,
    /// The colours to choose from, set with
    /// [`palette`](ColorPicker::palette).
    palette: Reactive<Option<Vec<Choice>>>,
    pub update: Reactive<ColorUpdate>,
    /// What Escape does in the flyout. `None` leaves it to the panel the
    /// platform has; the drawn one takes the change back.
    pub escape: Reactive<Option<FlyoutEscape>>,
    /// Whether the panel has a field for the hex code. `None` leaves it to
    /// the panel the platform has; the drawn one has it.
    pub hex_field: Reactive<Option<bool>>,
    pub strings: ColorStrings,
    pub size: Reactive<ControlSize>,
    pub enabled: Reactive<bool>,
    /// The tier asked for: the theme's unless set. A picker the backend has
    /// no native well for is drawn whatever it says.
    pub control_style: Option<ControlStyle>,
}

impl ColorPickerProps {
    /// An enabled, regular-size picker showing `value`, with every option
    /// at its default.
    pub fn new(value: impl Fn() -> Rgba + 'static) -> Self {
        ColorPickerProps {
            value: Reactive::Dynamic(Rc::new(value)),
            style: ColorPickerStyle::Automatic,
            alpha: Reactive::Static(false),
            palette: Reactive::Static(None),
            update: Reactive::Static(ColorUpdate::Live),
            escape: Reactive::Static(None),
            hex_field: Reactive::Static(None),
            strings: ColorStrings::default(),
            size: Reactive::Static(ControlSize::Regular),
            enabled: Reactive::Static(true),
            control_style: None,
        }
    }

    /// The colours to choose from, by their own names.
    pub(crate) fn set_palette(&mut self, colors: Reactive<Vec<Rgba>>) {
        let unnamed = |colors: Vec<Rgba>| {
            let choices = colors.into_iter();
            Some(choices.map(|color| Choice { color, name: None }).collect())
        };
        self.palette = match colors {
            Reactive::Static(colors) => Reactive::Static(unnamed(colors)),
            Reactive::Dynamic(f) => Reactive::Dynamic(Rc::new(move || unnamed(f()))),
        };
    }
}

/// `color` as text: `#1A2B3C`, with the alpha after it unless it is opaque.
pub(crate) fn write(color: Rgba) -> String {
    model::hex(color, color.a != u8::MAX)
}

/// The colour a hex code names, alpha included.
pub(crate) fn parse(text: &str) -> Option<Rgba> {
    model::parse_hex(text, true)
}

impl IntoReactive<Vec<Rgba>> for Vec<Rgba> {
    fn into_reactive(self) -> Reactive<Vec<Rgba>> {
        Reactive::Static(self)
    }
}

impl<F: Fn() -> Vec<Rgba> + 'static> IntoReactive<Vec<Rgba>> for F {
    fn into_reactive(self) -> Reactive<Vec<Rgba>> {
        Reactive::Dynamic(Rc::new(self))
    }
}

/// A colour picker, bound to a signal.
///
/// ```
/// use aluminium_core::prelude::*;
/// let accent = signal(Rgba::rgb(0x33, 0x66, 0x99));
/// let field = Field::new("Accent", move || ColorPicker::new(accent));
/// // The colours of a tag, and nothing else.
/// let tag = ColorPicker::new(accent)
///     .style(ColorPickerStyle::Swatches)
///     .palette(vec![Rgba::rgb(0xCC, 0x33, 0x33), Rgba::rgb(0x33, 0x66, 0x99)]);
/// # let _ = (field, tag);
/// ```
///
/// Keep it outside the [`Dyn`](crate::Dyn) that reads its colour: a rebuild
/// around the picker closes its panel, as it drops any state built inside.
///
/// ```
/// # use aluminium_core::prelude::*;
/// # let accent = signal(Rgba::rgb(0x33, 0x66, 0x99));
/// # fn preview(_: Rgba) -> View { Text::new("").into() }
/// let form = Column::new()
///     .child(ColorPicker::new(accent))
///     .child(Dyn::new(move || preview(accent.get())));
/// # let _ = form;
/// ```
pub struct ColorPicker {
    props: ColorPickerProps,
    model: Model,
    /// Carries the common parts (layout, focus, accessibility) as any
    /// control's element does.
    el: Box<Element>,
    store: Rc<dyn Fn(Rgba)>,
    report: Rc<dyn Fn(Rgba, bool)>,
    on_change: Option<Rc<dyn Fn(Rgba)>>,
}

impl ColorPicker {
    /// A picker of the colour in `value`.
    pub fn new(value: Signal<Rgba>) -> Self {
        ColorPicker::with(
            ColorPickerProps::new(move || value.get()),
            Model::Signal(value.key()),
            move |color| value.set(color),
            |_, _| {},
        )
    }

    fn with(
        props: ColorPickerProps,
        model: Model,
        store: impl Fn(Rgba) + 'static,
        report: impl Fn(Rgba, bool) + 'static,
    ) -> Self {
        ColorPicker {
            props,
            model,
            el: Box::new(Element::new(ElementKind::Surface)),
            store: Rc::new(store),
            report: Rc::new(report),
            on_change: None,
        }
    }

    /// A well (the default), the panel in the page, or swatches alone.
    pub fn style(mut self, style: ColorPickerStyle) -> Self {
        self.props.style = style;
        self
    }

    /// Let the user choose an alpha too. Not offered unless set: a chosen
    /// colour is opaque. (One the app sets is shown as it is.) A `bool`, a
    /// closure or a signal.
    pub fn alpha(mut self, offered: impl IntoReactive<bool>) -> Self {
        self.props.alpha = offered.into_reactive();
        self
    }

    /// Colours to choose from, under the panel or as the swatches. None
    /// under a panel unless set; swatches alone are then twelve hues, black,
    /// white and two greys. A `Vec`, a closure or a signal.
    pub fn palette(mut self, colors: impl IntoReactive<Vec<Rgba>>) -> Self {
        self.props.set_palette(colors.into_reactive());
        self
    }

    /// [`palette`](Self::palette), each colour with the name assistive
    /// technology calls it by.
    pub fn palette_named<N: Into<String>>(
        mut self,
        colors: impl IntoIterator<Item = (Rgba, N)>,
    ) -> Self {
        let choices = colors.into_iter().map(|(color, name)| Choice {
            color,
            name: Some(name.into()),
        });
        self.props.palette = Reactive::Static(Some(choices.collect()));
        self
    }

    /// When the signal changes: while the user drags unless set, or with
    /// [`ColorUpdate::OnCommit`] once they let go, leave the slider the
    /// arrow keys changed, or close the flyout.
    pub fn update(mut self, update: ColorUpdate) -> Self {
        self.props.update = Reactive::Static(update);
        self
    }

    /// What Escape does in the flyout: takes the change back unless set.
    pub fn escape(mut self, escape: FlyoutEscape) -> Self {
        self.props.escape = Reactive::Static(Some(escape));
        self
    }

    /// Whether the panel has a field for the hex code. It has unless set.
    pub fn hex_field(mut self, shown: bool) -> Self {
        self.props.hex_field = Reactive::Static(Some(shown));
        self
    }

    /// What the picker calls its parts and colours, for assistive
    /// technology: English unless set.
    pub fn strings(mut self, strings: ColorStrings) -> Self {
        self.props.strings = strings;
        self
    }

    /// Called after the user changed the colour, with the new one.
    pub fn on_change(mut self, f: impl Fn(Rgba) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    /// Enable or disable: a `bool`, a closure or a signal. Disabling
    /// closes an open flyout; the colour stays what the signal has.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.props.enabled = enabled.into_reactive();
        self
    }

    /// Hide the picker without destroying it. Hiding closes an open flyout
    /// as disabling does.
    pub fn hidden(mut self, hidden: impl IntoReactive<bool>) -> Self {
        self.el.interaction.hidden = Some(hidden.into_reactive());
        self
    }

    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.props.size = Reactive::Static(size);
        self
    }

    /// Which tier draws it, instead of the theme's: `Themed` draws it on
    /// every platform. `Native` (and the default, under a theme without a
    /// look of its own) is the platform's well and panel on macOS and Linux.
    /// Setting [`hex_field`](Self::hex_field) or [`escape`](Self::escape)
    /// draws it there too, as the platform's panel has its own, and so do
    /// the styles that are not a well.
    pub fn control_style(mut self, style: ControlStyle) -> Self {
        self.props.control_style = Some(style);
        self
    }

    /// The accessible name of the picker (a
    /// [`Field`](crate::components::content::Field)'s label unless set).
    pub fn a11y_label(mut self, label: impl IntoReactive<String>) -> Self {
        self.el.push_reactive(label, Prop::AccessibilityLabel);
        self
    }

    /// A stable identifier for UI tests. Its parts get theirs from it:
    /// `accent.panel`, `accent.square`, `accent.saturation`,
    /// `accent.brightness`, `accent.hue`, `accent.opacity`,
    /// `accent.preview`, `accent.hex`, `accent.swatches` and
    /// `accent.swatch.0`.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.el
            .push_static_prop(Prop::AccessibilityIdentifier(id.into()));
        self
    }

    /// Bind a focus handle: focusing it goes to the well, the square or
    /// the chosen swatch.
    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.el.interaction.focus_handle = Some(handle.clone());
        self
    }

    /// Take the focus when created.
    pub fn autofocus(mut self) -> Self {
        self.el.interaction.autofocus = true;
        self
    }

    /// Grow along the parent's main axis.
    pub fn grow(mut self) -> Self {
        self.el.style.flex_grow = 1.0;
        self
    }

    /// A fixed width in points.
    pub fn width(mut self, width: f32) -> Self {
        self.el.style.width = Dim::Px(width);
        self
    }
}

impl From<ColorPicker> for View {
    fn from(picker: ColorPicker) -> View {
        View {
            place: None,
            node: ViewNode::Scoped(ScopedView {
                told: None,
                shape: crate::view::ViewShape::Unknown,
                build: Box::new(move || {
                    let ColorPicker {
                        props,
                        model,
                        el,
                        store,
                        report,
                        on_change,
                    } = picker;
                    let test_id = el.props.iter().find_map(|p| match p {
                        Prop::AccessibilityIdentifier(id) => Some(id.clone()),
                        _ => None,
                    });
                    let store: Rc<dyn Fn(Rgba)> = Rc::new(move |color| {
                        store(color);
                        if let Some(f) = &on_change {
                            f(color);
                        }
                    });
                    let caps = current_capabilities();
                    let native = native::can_show(&props, &caps);
                    let explicit = props.control_style;
                    let build = move |tier: Tier, mut el: Box<Element>| {
                        state::build(
                            props.clone(),
                            native && tier == Tier::Native,
                            model,
                            Common::take(&mut el),
                            test_id.clone(),
                            store.clone(),
                            report.clone(),
                        )
                    };
                    match native {
                        false => build(Tier::Themed, el),
                        true => by_tier(el, explicit, build, move |theme| {
                            native::tier(explicit, theme, &caps)
                        }),
                    }
                }),
                scope: None,
                control: None,
                inline: None,
            }),
        }
    }
}

/// The colours of a composite kind's palette, with their names; `None`
/// where it has none.
pub(crate) type NamedPalette = Option<Vec<(Rgba, Option<String>)>>;

/// A picker as its composite kind builds it (`tree::composite`): from
/// props, with a palette of colours and their names, storing the user's
/// colour with `store` and telling `report` of it, and whether it is final.
pub(crate) fn from_props(
    mut props: ColorPickerProps,
    palette: impl Fn() -> NamedPalette + 'static,
    client: crate::runtime::tree::NodeId,
    focus: &FocusHandle,
    store: impl Fn(Rgba) + 'static,
    report: impl Fn(Rgba, bool) + 'static,
) -> View {
    let choice = |(color, name)| Choice { color, name };
    props.palette = Reactive::Dynamic(Rc::new(move || {
        palette().map(|colors| colors.into_iter().map(choice).collect())
    }));
    let mut picker =
        ColorPicker::with(props, Model::Client(client), store, report).focus_handle(focus);
    picker.el.interaction.client = Some(client);
    picker.into()
}

//! The interaction state machine every themed control shares, and how a
//! component style in that state becomes surface props.

use crate::protocol::{PointerEvent, PointerPhase, Prop, Rgba};
use crate::reactive::{signal, Signal, SignalKey};
use crate::runtime::tree::NodeId;
use crate::theme::{
    self, Color, ColorToken, ComponentStyle, MetricToken, StateStyle, Theme, ThemeHandle,
};
use crate::view::Element;
use std::cell::Cell;
use std::rc::Rc;

/// Nothing painted: a part with no fill or stroke in its style.
pub(crate) const CLEAR: Color = Color::Rgba(Rgba::new(0, 0, 0, 0));

/// What a control edits. A rebuild can put a control of something else in
/// the place, and so the widget, of another: what the user had not finished
/// there goes on only where this is the same.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Model {
    /// The signal the app gave it.
    Signal(SignalKey),
    /// The value of a client's node, whose own signal is a new one each
    /// time the kind is built. The client says so when the node is of
    /// something else ([`Model::on_another`]).
    Client(NodeId),
}

impl Model {
    /// Have `f` run when the client says that its node, which stays, stands
    /// for something else from now on.
    pub(crate) fn on_another(self, f: impl Fn() + 'static) {
        if let Model::Client(id) = self {
            crate::tree::composite::host::on_another_subject(id, Rc::new(f));
        }
    }

    /// How often it became something else that way, as that goes on: what was
    /// put by for a control to go on with is for the same number only.
    pub(crate) fn subjects(self) -> Rc<Cell<u64>> {
        let count = match self {
            Model::Client(id) => crate::tree::composite::host::subjects_of(id),
            Model::Signal(_) => None,
        };
        count.unwrap_or_default()
    }
}

/// A themed control's interaction state: hovered, pressed (a pointer press
/// that started on it and has not ended), focused, and enabled. The
/// signals live in the control's reactive scope.
#[derive(Clone)]
pub(super) struct Machine {
    pub hovered: Signal<bool>,
    pub pressed: Signal<bool>,
    pub focused: Signal<bool>,
    pub enabled: Rc<dyn Fn() -> bool>,
}

/// One reading of a [`Machine`], plus whether the control is "on".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct Flags {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub selected: bool,
    pub enabled: bool,
}

/// Provided by a container that disables the controls it holds (a form
/// section's [`enabled`](crate::components::content::Section::enabled)):
/// whether they may be enabled now (tracked). A themed control's state
/// reads it with its own `enabled`, so the control also looks disabled
/// (R5-W6); the container gates the native element itself.
#[derive(Clone)]
pub(crate) struct EnabledGate(pub(crate) Rc<dyn Fn() -> bool>);

/// `enabled` under the [`EnabledGate`] in scope, if any: what every path
/// that acts later (a menu's commit, a button that shows and acts on its
/// own) checks, as well as the painted state.
pub(crate) fn gated(enabled: Rc<dyn Fn() -> bool>) -> Rc<dyn Fn() -> bool> {
    match crate::reactive::use_context::<EnabledGate>() {
        Some(EnabledGate(gate)) => Rc::new(move || gate() && enabled()),
        None => enabled,
    }
}

impl Machine {
    pub fn new(enabled: Rc<dyn Fn() -> bool>) -> Self {
        let enabled = gated(enabled);
        Machine {
            hovered: signal(false),
            pressed: signal(false),
            focused: signal(false),
            enabled,
        }
    }

    /// Read the state (tracked), with `selected` as the on state.
    pub fn flags(&self, selected: bool) -> Flags {
        Flags {
            hovered: self.hovered.get(),
            pressed: self.pressed.get(),
            focused: self.focused.get(),
            selected,
            enabled: (self.enabled)(),
        }
    }

    /// Whether the control is enabled (tracked).
    pub fn is_enabled(&self) -> bool {
        (self.enabled)()
    }

    /// Track a pointer press for the pressed state: a `Down` presses, the
    /// `Up` or `Cancel` that ends the capture releases. A disabled control
    /// never looks pressed.
    pub fn pointer(&self, event: &PointerEvent) {
        match event.phase {
            PointerPhase::Down => self.pressed.set(self.is_enabled()),
            PointerPhase::Up | PointerPhase::Cancel => self.pressed.set(false),
            _ => {}
        }
    }

    /// A focus change: track it, then tell the app's handler.
    pub fn focus(&self, focused: bool, app: &Option<Rc<dyn Fn(bool)>>) {
        self.focused.set(focused);
        if !focused {
            self.pressed.set(false);
        }
        if let Some(f) = app {
            f(focused);
        }
    }

    /// A hover change: track it, then tell the app's handler.
    pub fn hover(&self, hovered: bool, app: &Option<Rc<dyn Fn(bool)>>) {
        self.hovered.set(hovered);
        if let Some(f) = app {
            f(hovered);
        }
    }
}

impl Flags {
    /// The single [`ControlState`] that best names these flags: disabled,
    /// then pressed, hovered, focused, selected, rest. (For tests and
    /// diagnostics: drawing layers every state that applies.)
    #[cfg(test)]
    pub fn state(self) -> crate::theme::ControlState {
        use crate::theme::ControlState;
        if !self.enabled {
            ControlState::Disabled
        } else if self.pressed {
            ControlState::Pressed
        } else if self.hovered {
            ControlState::Hover
        } else if self.focused {
            ControlState::Focused
        } else if self.selected {
            ControlState::Selected
        } else {
            ControlState::Rest
        }
    }
}

/// `style` in the state `f` describes. States layer over rest, in this
/// order, each over the ones before: hover, pressed, selected (so an "on"
/// control keeps its fill while hovered), focused, disabled, then
/// `selected_disabled` for a disabled control that is on.
pub(super) fn layered(style: &ComponentStyle, f: Flags) -> StateStyle {
    let mut acc = style.rest;
    if f.enabled && f.hovered {
        acc = style.hover.or(acc);
    }
    if f.enabled && f.pressed {
        acc = style.pressed.or(acc);
    }
    if f.selected {
        acc = style.selected.or(acc);
    }
    if f.enabled && f.focused {
        acc = style.focused.or(acc);
    }
    if !f.enabled {
        acc = style.disabled.or(acc);
        if f.selected {
            acc = style.selected_disabled.or(acc);
        }
    }
    acc
}

/// The fill a part with `style` paints under `flags`: its state styles
/// layered, then an elevation's background where it sets none. The painter
/// paints with it, and a mark drawn on the part (a switch's knob, a radio
/// button's dot) is chosen against it, so the two cannot disagree.
pub(super) fn painted_background(style: &ComponentStyle, flags: Flags, t: &Theme) -> Option<Color> {
    layered(style, flags).resolved_background(t)
}

/// Picks a component style out of a theme.
pub(super) type Pick = Rc<dyn Fn(&Theme) -> ComponentStyle>;

/// How a painted part follows the control's state.
#[derive(Clone)]
pub(super) struct Painter {
    pub theme: ThemeHandle,
    pub pick: Pick,
    pub flags: Rc<dyn Fn() -> Flags>,
    /// The part's height when the style does not fix it (a control's
    /// outer surface: its control height), which bounds its corner radius.
    pub cap: Option<Cap>,
}

/// A part's height under a theme (see [`Painter::cap`]).
pub(super) type Cap = Rc<dyn Fn(&Theme) -> f32>;

/// A painter's `cap` for a control's outer surface at `size`: half its
/// control height bounds the radius.
pub(super) fn control_cap(size: crate::protocol::ControlSize) -> Option<Cap> {
    Some(Rc::new(move |t: &Theme| t.metrics.control_height(size)))
}

impl Painter {
    /// The fill the part paints now under `t` ([`painted_background`];
    /// tracks the control's state).
    pub fn background_in(&self, t: &Theme) -> Option<Color> {
        painted_background(&(self.pick)(t), (self.flags)(), t)
    }

    /// The fill the part paints under `t` while selected, in its other
    /// states as they are now: what a mark shown only when the control is
    /// on (a switch's knob in its on colour, a radio button's dot) sits on.
    pub fn selected_background_in(&self, t: &Theme) -> Option<Color> {
        let flags = Flags {
            selected: true,
            ..(self.flags)()
        };
        painted_background(&(self.pick)(t), flags, t)
    }

    /// The part's style now (tracked).
    pub fn style(&self) -> StateStyle {
        let flags = (self.flags)();
        self.theme.with(|t| layered(&(self.pick)(t), flags))
    }

    /// `f` of the part's style now and the theme (tracked).
    fn with_style<R>(&self, f: impl FnOnce(&StateStyle, &Theme) -> R) -> R {
        let flags = (self.flags)();
        self.theme.with(|t| f(&layered(&(self.pick)(t), flags), t))
    }

    /// A length of the current style, in points (tracked).
    fn length(&self, get: fn(&StateStyle) -> Option<theme::Length>) -> f32 {
        let flags = (self.flags)();
        self.theme
            .with(|t| get(&layered(&(self.pick)(t), flags)).map_or(0.0, |l| l.resolve(t)))
    }

    /// Paint a surface element from the style: background, border, corner
    /// radius and shadow, each a reactive prop that follows the theme, the
    /// window's appearance and the control's state. With `ring`, focus
    /// draws the theme's focus ring as the border, unless the focused style
    /// sets a border of its own ([`rings_itself`]).
    pub fn paint(&self, el: &mut Element, ring: bool) {
        let p = self.clone();
        theme::push_dynamic_color_prop(
            el,
            move || p.theme.with(|t| p.background_in(t)).unwrap_or(CLEAR),
            Prop::Background,
        );
        let p = self.clone();
        theme::push_dynamic_color_prop(
            el,
            move || match p.ring(ring) {
                Some(_) => Color::Token(ColorToken::FocusRing),
                None => p.style().border.unwrap_or(CLEAR),
            },
            Prop::BorderColor,
        );
        let p = self.clone();
        el.push_dynamic(Prop::BorderWidth, move || match p.ring(ring) {
            Some(width) => width,
            None => p.length(|s| s.border_width),
        });
        let p = self.clone();
        el.push_dynamic(Prop::CornerRadius, move || p.radius());
        let p = self.clone();
        el.push_dyn_prop(
            Prop::Shadow(None),
            Rc::new(move || {
                let shadow = p.with_style(|s, t| s.resolved_shadow(t)).map(|s| {
                    crate::protocol::Shadow::new(
                        p.theme.resolve(s.color),
                        s.offset_x,
                        s.offset_y,
                        s.blur,
                    )
                });
                Prop::Shadow(shadow)
            }),
        );
    }

    /// The corner radius now, in points (tracked). A control that can grow
    /// tall (its `cap`) is no rounder than one of its usual height. The
    /// tree fits it to the box, as it does every radius.
    pub fn radius(&self) -> f32 {
        let flags = (self.flags)();
        self.theme.with(|t| {
            let style = layered(&(self.pick)(t), flags);
            let radius = style.radius.map_or(0.0, |l| l.resolve(t));
            let (_, height) = style.resolved_size(t);
            match height.or_else(|| self.cap.as_ref().map(|c| c(t))) {
                Some(height) => radius.min(height.max(0.0) / 2.0),
                None => radius,
            }
        })
    }

    /// The focus ring's width when it should show instead of the border.
    fn ring(&self, ring: bool) -> Option<f32> {
        if !ring {
            return None;
        }
        let flags = (self.flags)();
        if !(flags.focused && flags.enabled) {
            return None;
        }
        self.theme.with(|t| {
            let focused_border = (self.pick)(t).focused.border;
            focused_border
                .is_none()
                .then(|| t.metrics.get(MetricToken::FocusRingWidth))
        })
    }

    /// The foreground colour now (tracked): text and glyphs.
    pub fn foreground(&self) -> Color {
        self.style()
            .foreground
            .unwrap_or(Color::Token(ColorToken::Label))
    }
}

/// Whether a focusable surface shows its focus with a border of its own:
/// only where the backend draws no ring. Win32 and GTK ring every focused
/// surface themselves ([`ring_frame`](crate::theme::ring_frame)), keyline
/// and all, and only while the window shows focus cues, so not after a
/// click: a border as well would be a second ring, and stay where the
/// platform shows none. A field's shell is not what has the focus, and keeps
/// its own.
pub(super) fn rings_itself() -> bool {
    use crate::theme::Platform;
    crate::runtime::with_current_host(|host, _, _| host.platform())
        .is_none_or(|platform| !matches!(platform, Platform::Windows | Platform::Linux))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Appearance;

    fn flags(selected: bool, enabled: bool) -> Flags {
        Flags {
            selected,
            enabled,
            ..Flags::default()
        }
    }

    /// The alpha a part's fill resolves to in `appearance` (0: none).
    fn alpha(theme: &Theme, style: &StateStyle, appearance: Appearance) -> u8 {
        style
            .resolved_background(theme)
            .map_or(0, |c| theme.resolve(c, appearance).placeholder_rgba().a)
    }

    /// Wave 5 R5-W6: under Fluent a disabled switch that is on keeps a
    /// filled track with no accent outline and a visible knob, and one that
    /// is off keeps an empty track; before, `disabled` replaced the on
    /// fill and the knob with a 1.05:1 fill for both.
    #[test]
    fn a_fluent_disabled_switch_that_is_on_still_reads_as_on() {
        let theme = Theme::fluent();
        let c = &theme.components;
        for appearance in [Appearance::Light, Appearance::Dark] {
            let on = layered(&c.switch, flags(true, false));
            let off = layered(&c.switch, flags(false, false));
            assert!(alpha(&theme, &on, appearance) >= 40, "{appearance:?}");
            assert_eq!(alpha(&theme, &off, appearance), 0, "{appearance:?}");
            let outline = on
                .border
                .map(|b| theme.resolve(b, appearance).placeholder_rgba().a);
            assert_eq!(outline, Some(0), "no accent outline when on");
            let knob = layered(&c.switch_thumb, flags(true, false));
            assert!(alpha(&theme, &knob, appearance) >= 135, "{appearance:?}");
        }
    }

    /// Wave 5 R5-W20: under Fluent a disabled Prominent button is a slab
    /// of `AccentFillColorDisabled` with its disabled on-accent text, with
    /// a shape on the card in both appearances. Before, it took the
    /// standard table's `ControlFillColorDisabled`: #FAFAFA on the light
    /// card's #FBFBFB (1.01:1).
    #[test]
    fn a_fluent_disabled_prominent_button_has_a_shape_on_its_card() {
        use crate::theme::kit::color_space::{composite, contrast_ratio};
        let theme = Theme::fluent();
        let style = layered(&theme.components.button.prominent, flags(false, false));
        let opaque = |token: ColorToken, appearance| {
            theme
                .resolve(Color::Token(token), appearance)
                .placeholder_rgba()
        };
        for (appearance, fill, text) in [
            (
                Appearance::Light,
                Rgba::new(0, 0, 0, 55),
                Rgba::rgb(255, 255, 255),
            ),
            (
                Appearance::Dark,
                Rgba::new(255, 255, 255, 40),
                Rgba::rgb(171, 171, 171),
            ),
        ] {
            let resolve =
                |c: Option<Color>| c.map(|c| theme.resolve(c, appearance).placeholder_rgba());
            assert_eq!(resolve(style.background), Some(fill), "{appearance:?}");
            assert_eq!(resolve(style.foreground), Some(text), "{appearance:?}");
            // On the card, over the window.
            let card = composite(
                opaque(ColorToken::GroupBackground, appearance),
                opaque(ColorToken::WindowBackground, appearance),
            );
            let slab = composite(fill, card);
            let ratio = contrast_ratio(slab, card);
            assert!(
                ratio >= 1.3,
                "{appearance:?}: {slab:?} on {card:?} is {ratio:.2}:1"
            );
        }
        // The other presets keep the standard table's disabled button.
        let standard = crate::theme::Components::standard()
            .button
            .prominent
            .disabled;
        for other in [Theme::aluminium(), Theme::macos(), Theme::adwaita()] {
            assert_eq!(other.components.button.prominent.disabled, standard);
        }
    }

    /// The new state is empty by default: other themes draw a disabled
    /// switch as before.
    #[test]
    fn selected_disabled_is_empty_by_default() {
        let theme = Theme::aluminium();
        let c = &theme.components;
        assert_eq!(c.switch.selected_disabled, StateStyle::default());
        let mut without = c.switch;
        without.selected_disabled = StateStyle::default();
        assert_eq!(
            layered(&c.switch, flags(true, false)),
            layered(&without, flags(true, false))
        );
    }
}

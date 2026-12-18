//! The interaction state machine every themed control shares, and how a
//! component style in that state becomes surface props.

use crate::protocol::{PointerEvent, PointerPhase, Prop, Rgba};
use crate::reactive::{signal, Signal};
use crate::theme::{
    self, Color, ColorToken, ComponentStyle, MetricToken, StateStyle, Theme, ThemeHandle,
};
use crate::view::Element;
use std::rc::Rc;

/// Nothing painted: a part with no fill or stroke in its style.
pub(super) const CLEAR: Color = Color::Rgba(Rgba::new(0, 0, 0, 0));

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
/// control keeps its fill while hovered), focused, disabled.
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
    }
    acc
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
    /// window's appearance and the control's state. With `ring`, keyboard
    /// focus draws the theme's focus ring as the border, unless the
    /// focused style sets a border of its own.
    pub fn paint(&self, el: &mut Element, ring: bool) {
        let p = self.clone();
        theme::push_dynamic_color_prop(
            el,
            move || {
                p.with_style(|s, t| s.resolved_background(t))
                    .unwrap_or(CLEAR)
            },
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

    /// The corner radius now, in points (tracked), at most half the part's
    /// shorter fixed side (its style's width and height, else its `cap`).
    /// A radius past that means "fully rounded", a capsule; it is never
    /// sent larger, because a backend that clips content to the shape
    /// (AppKit, with a continuous corner curve) draws nothing at all for
    /// a radius beyond half the box: a pill design kit's
    /// `RadiusMedium` of 999 made themed selects vanish.
    pub fn radius(&self) -> f32 {
        let flags = (self.flags)();
        self.theme.with(|t| {
            let style = layered(&(self.pick)(t), flags);
            let radius = style.radius.map_or(0.0, |l| l.resolve(t));
            let (w, h) = style.resolved_size(t);
            let side = match (w, h.or_else(|| self.cap.as_ref().map(|c| c(t)))) {
                (Some(w), Some(h)) => Some(w.min(h)),
                (w, h) => w.or(h),
            };
            match side {
                Some(side) => radius.min(side.max(0.0) / 2.0),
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

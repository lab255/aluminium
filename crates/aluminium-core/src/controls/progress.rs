//! The themed progress bar and divider: controls the user does not
//! operate.

use super::dispatch::{reader, take_value, Common};
use super::shell::Shell;
use super::state::{Machine, Painter, CLEAR};
use crate::protocol::{AccessibilityRole, Prop};
use crate::style::{Align, Dim};
use crate::theme::{push_dynamic_color_prop, use_theme, Theme};
use crate::view::{Dyn, Element, ElementBuilder, Reactive, Row, Surface, View};
use std::rc::Rc;

/// The share of the rail an indeterminate bar covers.
const INDETERMINATE_SHARE: f32 = 1.0 / 3.0;

/// A themed progress bar's props.
#[non_exhaustive]
pub struct ProgressProps {
    pub min: f64,
    pub max: f64,
    pub value: Reactive<f64>,
    /// Progress of unknown extent.
    pub indeterminate: Reactive<bool>,
}

/// A themed progress bar from a [`ProgressBar`](crate::view::ProgressBar)
/// builder's element.
pub(super) fn from_element(mut el: Element) -> View {
    let common = Common::take(&mut el);
    let (min, max) = match take_value(&mut el, Prop::Range { min: 0.0, max: 1.0 }, |p| match p {
        Prop::Range { min, max } => Some((min, max)),
        _ => None,
    }) {
        Some(Reactive::Static(range)) => range,
        _ => (0.0, 1.0),
    };
    let props = ProgressProps {
        min,
        max,
        value: take_value(&mut el, Prop::Value(0.0), |p| match p {
            Prop::Value(v) => Some(v),
            _ => None,
        })
        .unwrap_or(Reactive::Static(min)),
        indeterminate: take_value(&mut el, Prop::Indeterminate(false), |p| match p {
            Prop::Indeterminate(v) => Some(v),
            _ => None,
        })
        .unwrap_or(Reactive::Static(false)),
    };
    build(props, common)
}

fn build(props: ProgressProps, common: Common) -> View {
    let theme = use_theme();
    let machine = Machine::new(Rc::new(|| true));
    let m = machine.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.progress),
        flags: Rc::new(move || m.flags(false)),
    };
    let (min, max) = (props.min, props.max.max(props.min));
    let value = reader(props.value);
    let indeterminate = reader(props.indeterminate);
    let rail = theme.with(|t| {
        t.components
            .progress
            .rest
            .height
            .map_or(0.0, |h| h.resolve(t))
    });
    let content = {
        let value = value.clone();
        let indeterminate = indeterminate.clone();
        let painter = painter.clone();
        Dyn::new(move || {
            let (lead, bar, tail) = if indeterminate() {
                let side = (1.0 - INDETERMINATE_SHARE) / 2.0;
                (side, INDETERMINATE_SHARE, side)
            } else {
                let f = if max > min {
                    ((value() - min) / (max - min)).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                (0.0, f, 1.0 - f)
            };
            let mut row = Row::new().height(rail);
            for (share, filled) in [(lead, false), (bar, true), (tail, false)] {
                let mut part = Surface::new().flex_grow(share).a11y_hidden(true);
                fill(&painter, part.el_mut(), filled);
                row = row.child(part);
            }
            row.into()
        })
    };
    let shell = Shell {
        role: AccessibilityRole::ProgressIndicator,
        machine,
        common,
        name: None,
        activate: None,
        keys: None,
        drag: None,
    };
    let mut surface = shell.build(vec![content.into()], None, false);
    let el = surface.el_mut();
    el.style.align_items = Some(Align::Stretch);
    let p = painter.clone();
    push_dynamic_color_prop(
        el,
        move || p.style().background.unwrap_or(CLEAR),
        Prop::Background,
    );
    let p = painter;
    el.push_dynamic(Prop::CornerRadius, move || {
        let style = p.style();
        p.theme.with(|t| style.radius.map_or(0.0, |r| r.resolve(t)))
    });
    el.push_static_prop(Prop::Range { min, max });
    el.push_dynamic(Prop::Value, move || value());
    el.push_dynamic(Prop::Indeterminate, move || indeterminate());
    if el.style.height == Dim::Auto && el.style.min_height == Dim::Auto {
        el.style.min_height = Dim::Px(rail);
    }
    surface.into()
}

/// Paint one part of the rail: the bar in the foreground, the rest clear
/// (the rail's surface shows through).
fn fill(painter: &Painter, el: &mut Element, filled: bool) {
    let p = painter.clone();
    push_dynamic_color_prop(
        el,
        move || {
            if filled {
                p.style().foreground.unwrap_or(CLEAR)
            } else {
                CLEAR
            }
        },
        Prop::Background,
    );
    let p = painter.clone();
    el.push_dynamic(Prop::CornerRadius, move || {
        let style = p.style();
        p.theme.with(|t| style.radius.map_or(0.0, |r| r.resolve(t)))
    });
}

/// A themed divider from a [`Divider`](crate::view::Divider) builder's
/// element: a rule as thick as the style's height, along whichever axis
/// its stack runs (it is at least that thick both ways, and stretches
/// across its stack).
pub(super) fn divider_from_element(mut el: Element) -> View {
    let mut common = Common::take(&mut el);
    let theme = use_theme();
    let machine = Machine::new(Rc::new(|| true));
    let m = machine.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.divider),
        flags: Rc::new(move || m.flags(false)),
    };
    let thickness = theme.with(|t| {
        t.components
            .divider
            .rest
            .height
            .map_or(t.metrics.border_width, |h| h.resolve(t))
    });
    let style = &mut common.style;
    if style.min_width == Dim::Auto {
        style.min_width = Dim::Px(thickness);
    }
    if style.min_height == Dim::Auto {
        style.min_height = Dim::Px(thickness);
    }
    let shell = Shell {
        role: AccessibilityRole::Separator,
        machine,
        common,
        name: None,
        activate: None,
        keys: None,
        drag: None,
    };
    let mut surface = shell.build(Vec::new(), None, false);
    let p = painter;
    push_dynamic_color_prop(
        surface.el_mut(),
        move || p.style().background.unwrap_or(CLEAR),
        Prop::Background,
    );
    surface.into()
}

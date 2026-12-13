//! The themed progress bar and divider: controls the user does not
//! operate.

use super::dispatch::{reader, take_value, Common};
use super::shell::Shell;
use super::state::{Machine, Painter, CLEAR};
use crate::protocol::{AccessibilityRole, Prop};
use crate::reactive::{effect, memo, signal};
use crate::style::{Align, Dim};
use crate::theme::{push_dynamic_color_prop, use_theme, Theme};
use crate::view::{Dyn, Element, ElementBuilder, Reactive, Row, Surface, View};
use std::cell::RefCell;
use std::rc::Rc;

/// The share of the rail an indeterminate bar covers.
const INDETERMINATE_SHARE: f32 = 1.0 / 3.0;
/// The indeterminate sweep: one step every `SWEEP_TICK_MS`, across the
/// rail in `SWEEP_TICKS` steps (about 1.2 s).
const SWEEP_TICK_MS: u64 = 50;
const SWEEP_TICKS: u32 = 24;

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
        cap: None,
    };
    let (min, max) = (props.min, props.max.max(props.min));
    let value = reader(props.value);
    let indeterminate = reader(props.indeterminate);
    // An indeterminate bar sweeps across the rail, unless the user asked
    // for reduced motion (then it rests in the middle).
    let phase = signal(0u32);
    {
        let indeterminate = indeterminate.clone();
        let environment = crate::runtime::with_current_host(|host, _, _| {
            crate::view::presentation::environment_signal(host)
        })
        .flatten();
        // The core this bar is built in: the switch to indeterminate may
        // come between events, when no core is current.
        let context = crate::runtime::core_context();
        let ticking: Rc<RefCell<Option<crate::IntervalHandle>>> = Rc::default();
        // Whether it moves, as a memo: the environment changes with every
        // theme switch, and only a change to this restarts the sweep.
        let moving = memo(move || {
            indeterminate() && environment.is_some_and(|e| !e.with(|e| e.reduce_motion))
        });
        effect(move || {
            let moving = moving.get();
            let mut ticking = ticking.borrow_mut();
            // Each run starts afresh: the previous run's interval is
            // cancelled with it.
            *ticking = None;
            if moving {
                let start = || {
                    crate::timer::try_interval(SWEEP_TICK_MS, move || {
                        phase.update(|p| *p = (*p + 1) % SWEEP_TICKS);
                    })
                };
                *ticking = match &context {
                    Some(context) => context.enter(start),
                    None => start(),
                }
                .ok();
            }
        });
    }
    let content = {
        let value = value.clone();
        let indeterminate = indeterminate.clone();
        let painter = painter.clone();
        Dyn::new(move || {
            let (lead, bar, tail) = if indeterminate() {
                let free = 1.0 - INDETERMINATE_SHARE;
                let lead = free * phase.get() as f32 / (SWEEP_TICKS - 1) as f32;
                (lead, INDETERMINATE_SHARE, free - lead)
            } else {
                let f = if max > min {
                    ((value() - min) / (max - min)).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                (0.0, f, 1.0 - f)
            };
            let mut row = Row::new();
            super::shell::sized(row.el_mut(), |t| {
                (
                    None,
                    t.components.progress.rest.height.map(|h| h.resolve(t)),
                )
            });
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
    el.push_dynamic(Prop::CornerRadius, move || p.radius());
    el.push_static_prop(Prop::Range { min, max });
    el.push_dynamic(Prop::Value, move || value());
    el.push_dynamic(Prop::Indeterminate, move || indeterminate());
    super::shell::control_box(&mut surface, |t| {
        (
            t.components.progress.rest.height.map(|h| h.resolve(t)),
            None,
        )
    });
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
    el.push_dynamic(Prop::CornerRadius, move || p.radius());
}

/// A themed divider from a [`Divider`](crate::view::Divider) builder's
/// element: a rule as thick as the style's height, along whichever axis
/// its stack runs (it is at least that thick both ways, and stretches
/// across its stack).
pub(super) fn divider_from_element(mut el: Element) -> View {
    let common = Common::take(&mut el);
    let theme = use_theme();
    let machine = Machine::new(Rc::new(|| true));
    let m = machine.clone();
    let painter = Painter {
        theme: theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.divider),
        flags: Rc::new(move || m.flags(false)),
        cap: None,
    };
    // The rule's thickness follows the live theme, along both axes the
    // app left unset.
    let style = &common.style;
    let (width, height) = (style.min_width == Dim::Auto, style.min_height == Dim::Auto);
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
    surface.el_mut().style.set_sizer(move |t, style| {
        let thickness = t
            .components
            .divider
            .rest
            .height
            .map_or(t.metrics.border_width, |h| h.resolve(t));
        if width {
            style.min_width = Dim::Px(thickness);
        }
        if height {
            style.min_height = Dim::Px(thickness);
        }
    });
    let p = painter;
    push_dynamic_color_prop(
        surface.el_mut(),
        move || p.style().background.unwrap_or(CLEAR),
        Prop::Background,
    );
    surface.into()
}

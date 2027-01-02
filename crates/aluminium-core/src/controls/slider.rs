//! The themed slider.

use super::dispatch::{reader, take_value, Common};
use super::indicator::mirror;
use super::shell::Shell;
use super::state::{Machine, Painter};
use crate::protocol::{
    next_step, snap_to_step, AccessibilityRange, AccessibilityRole, ControlSize, Key, PointerEvent,
    PointerPhase, Prop,
};
use crate::reactive::untrack;
use crate::style::Align;
use crate::theme::{use_theme, Theme};
use crate::view::{
    can_adjust, push_adjustable, Dyn, Element, ElementBuilder, Reactive, Row, Surface, View,
};
use std::rc::Rc;

/// The share of the range an arrow key moves a slider: a twentieth, so
/// twenty presses cross it (AppKit and WinUI step a continuous slider by a
/// comparable fraction).
const ARROW_STEP: f64 = 0.05;
/// The share of the range Page Up and Page Down move it.
const PAGE_STEP: f64 = 0.25;
/// The share of the range that is a step to assistive technology where the
/// slider has none: one percent, as of a native one.
const ASSISTIVE_STEP: f64 = 0.01;

/// A themed slider's props.
#[non_exhaustive]
pub struct SliderProps {
    pub min: f64,
    pub max: f64,
    /// The distance between the values the user can choose; 0: all.
    pub step: f64,
    /// The value, clamped to the range when drawn. The slider shows a
    /// user's drag at once and follows the value when it changes.
    pub value: Reactive<f64>,
    pub size: ControlSize,
    pub enabled: Reactive<bool>,
}

/// A themed slider from a [`Slider`](crate::view::Slider) builder's element.
pub(super) fn from_element(mut el: Element) -> View {
    let common = Common::take(&mut el);
    let (min, max) = match take_value(&mut el, Prop::Range { min: 0.0, max: 1.0 }, |p| match p {
        Prop::Range { min, max } => Some((min, max)),
        _ => None,
    }) {
        Some(Reactive::Static(range)) => range,
        _ => (0.0, 1.0),
    };
    let step = match take_value(&mut el, Prop::Step(0.0), |p| match p {
        Prop::Step(step) => Some(step),
        _ => None,
    }) {
        Some(Reactive::Static(step)) => step,
        _ => 0.0,
    };
    let value = take_value(&mut el, Prop::Value(0.0), |p| match p {
        Prop::Value(v) => Some(v),
        _ => None,
    });
    let enabled = take_value(&mut el, Prop::Enabled(true), |p| match p {
        Prop::Enabled(v) => Some(v),
        _ => None,
    });
    let props = SliderProps {
        min,
        max,
        step,
        value: value.unwrap_or(Reactive::Static(min)),
        size: common.style.control_size,
        enabled: enabled.unwrap_or(Reactive::Static(true)),
    };
    let writeback = el.handlers.change_writeback.take();
    let on_change = el.handlers.on_change.take();
    build(props, writeback, on_change, common)
}

/// `value`'s position in `min..=max`, from 0 to 1.
fn fraction(value: f64, min: f64, max: f64) -> f64 {
    if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// What assistive technology that asked for `asked` gets from `now`. Platforms
/// have no step that clients ask for (UI Automation, AT-SPI) or make a value of
/// it, so a value one step away is a step: to the next value there is, as by an
/// arrow key. Any other goes to the nearest.
fn adjusted(asked: f64, now: f64, min: f64, max: f64, step: f64) -> f64 {
    let steps = (asked - now) / step;
    if step > 0.0 && (steps.abs() - 1.0).abs() <= 0.1 {
        return next_step(now, min, max, step, steps > 0.0);
    }
    snap_to_step(asked, min, max, step)
}

fn build(
    props: SliderProps,
    writeback: Option<Rc<dyn Fn(f64)>>,
    on_change: Option<Rc<dyn Fn(f64)>>,
    mut common: Common,
) -> View {
    let theme = use_theme();
    let machine = Machine::new(reader(props.enabled));
    let (min, max, step) = (props.min, props.max.max(props.min), props.step);
    let value = mirror(props.value);
    let set = Rc::new(move |v: f64| {
        let v = snap_to_step(v, min, max, step);
        if v == value.get_untracked() {
            return;
        }
        value.set(v);
        if let Some(f) = &writeback {
            f(v);
        }
        if let Some(f) = &on_change {
            f(v);
        }
    });
    let m = machine.clone();
    let flags = Rc::new(move || m.flags(false));
    let track = Painter {
        theme: theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.slider),
        flags: flags.clone(),
        cap: None,
    };
    let thumb = Painter {
        theme: theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.slider_thumb),
        flags,
        cap: None,
    };

    // The rail is two surfaces either side of the thumb, sharing the free
    // width by the value: rebuilt (frames only) when the value changes.
    let content = {
        let track = track.clone();
        let thumb = thumb.clone();
        Dyn::new(move || {
            let f = fraction(value.get(), min, max) as f32;
            let mut filled = Surface::new().flex_grow(f).a11y_hidden(true);
            rail(filled.el_mut());
            filled_paint(&track, filled.el_mut(), true);
            let mut rest = Surface::new().flex_grow(1.0 - f).a11y_hidden(true);
            rail(rest.el_mut());
            filled_paint(&track, rest.el_mut(), false);
            let mut knob = Surface::new().a11y_hidden(true);
            super::shell::part(knob.el_mut(), |t| t.components.slider_thumb);
            thumb.paint(knob.el_mut(), super::state::rings_itself());
            Row::new()
                .align(Align::Center)
                .child(filled)
                .child(knob)
                .child(rest)
                .into()
        })
    };

    // A press or drag moves the thumb's centre to the pointer.
    let handle = common
        .interaction
        .focus_handle
        .get_or_insert_with(crate::view::FocusHandle::new)
        .clone();
    let drag_set = set.clone();
    let m = machine.clone();
    let drag_theme = theme.clone();
    let drag = Rc::new(move |event: PointerEvent| {
        if !m.is_enabled() || !matches!(event.phase, PointerPhase::Down | PointerPhase::Move) {
            return;
        }
        let Some(width) = handle.widget().and_then(super::frame_of).map(|f| f.width) else {
            return;
        };
        let tw = drag_theme.with(|t| {
            t.components
                .slider_thumb
                .rest
                .resolved_size(t)
                .0
                .unwrap_or(0.0)
        });
        let free = (width - tw).max(1.0);
        let f = ((event.x - tw / 2.0) / free).clamp(0.0, 1.0) as f64;
        drag_set(min + f * (max - min));
    });
    let key_set = set.clone();
    let keys = Rc::new(move |key: Key, modifiers: crate::protocol::Modifiers| {
        if !modifiers.is_empty() {
            return false;
        }
        let range = max - min;
        let current = untrack(|| value.get());
        let up = matches!(key, Key::ArrowRight | Key::ArrowUp);
        let next = match key {
            Key::ArrowRight | Key::ArrowUp | Key::ArrowLeft | Key::ArrowDown if step > 0.0 => {
                next_step(current, min, max, step, up)
            }
            // At least a step, so that a page of a coarse slider moves it.
            Key::PageUp => current + (range * PAGE_STEP).max(step),
            Key::PageDown => current - (range * PAGE_STEP).max(step),
            Key::ArrowRight | Key::ArrowUp => current + range * ARROW_STEP,
            Key::ArrowLeft | Key::ArrowDown => current - range * ARROW_STEP,
            Key::Home => min,
            Key::End => max,
            _ => return false,
        };
        key_set(next);
        true
    });
    let m = machine.clone();
    let shell = Shell {
        role: AccessibilityRole::Slider,
        machine,
        common,
        name: None,
        activate: None,
        keys: Some(keys),
        drag: Some(drag),
    };
    let mut surface = shell.build(vec![content.into()], None, false);
    let el = surface.el_mut();
    if can_adjust() {
        let by = match step > 0.0 && step.is_finite() {
            true => step,
            false => (max - min) * ASSISTIVE_STEP,
        };
        let range = move || AccessibilityRange::new(value.get(), min, max, by);
        // As a key does it, also while the pointer holds the thumb: the next
        // move of the pointer says where it is then.
        let adjust = move |asked: f64| {
            if m.is_enabled() {
                let now = value.get_untracked();
                set(adjusted(asked, now, min, max, step));
            }
        };
        push_adjustable(el, Rc::new(range), Rc::new(adjust));
    } else {
        el.push_static_prop(Prop::Range { min, max });
        el.push_dynamic(Prop::Value, move || value.get());
    }
    // Stretch the rail across the control, at the control's height.
    el.style.align_items = Some(Align::Stretch);
    let size = props.size;
    super::shell::control_box(&mut surface, move |t| {
        let thumb = t.components.slider_thumb.rest.resolved_size(t).1;
        let height = t.metrics.control_height(size).max(thumb.unwrap_or(0.0));
        (Some(height), None)
    });
    surface.into()
}

/// Size one side of the rail to the slider style's height.
fn rail(el: &mut crate::view::Element) {
    super::shell::sized(el, |t| {
        (None, t.components.slider.rest.height.map(|h| h.resolve(t)))
    });
}

/// Paint one side of the rail: the filled side in the style's
/// foreground, the rest in its background.
fn filled_paint(track: &Painter, el: &mut Element, filled: bool) {
    let p = track.clone();
    crate::theme::push_dynamic_color_prop(
        el,
        move || {
            let style = p.style();
            let color = if filled {
                style.foreground
            } else {
                style.background
            };
            color.unwrap_or(super::state::CLEAR)
        },
        Prop::Background,
    );
    let p = track.clone();
    el.push_dynamic(Prop::CornerRadius, move || p.radius());
}

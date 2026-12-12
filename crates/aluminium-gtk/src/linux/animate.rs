//! Transactions ("Transactions" in `docs/BACKEND_CONTRACT.md`).
//!
//! `Mutation::Transaction` opens an animation scope for the rest of its
//! batch (up to the next `Transaction`); one with a duration of 0 closes
//! it. Inside it, a `SetFrame` for a widget that already had a frame, and
//! the animatable props (`Opacity`; a surface's `Background`,
//! `BorderColor`, `BorderWidth`, `CornerRadius`, `CornerRadii` and
//! `Shadow`; a shape's `Fill` and `Stroke`), move from the value on screen
//! to the new one over the duration, along the curve. Everything else
//! applies at once.
//!
//! Each animated value is a *channel* of a widget (its frame, its surface
//! style, its opacity, its shape paint). A channel animates on the
//! widget's frame clock (`gtk_widget_add_tick_callback`), interpolating
//! from the value on screen when it started; a new change to a channel
//! still animating starts again from what is on screen then, and a change
//! outside a transaction stops it and applies at once. A widget that is not
//! realized has no frame clock and takes the new value at once. `Destroy`
//! stops a widget's animations ([`forget`]).
//!
//! The core's own state is always final: only what GTK presents moves.

use super::canvas::{ShadowStyle, SurfaceStyle};
use super::shape::{ShapePaint, StrokeStyle};
use super::Shared;
use aluminium_core::protocol::{AnimationCurve, Rect, WidgetId};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::rc::Rc;

/// What a widget animates.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Channel {
    Frame,
    Style,
    Opacity,
    Paint,
}

/// A running animation.
pub(crate) struct Running {
    tick: gtk4::TickCallbackId,
}

/// The transaction in force while a batch is applied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Transaction {
    pub duration_ms: u32,
    pub curve: AnimationCurve,
}

/// `Mutation::Transaction`: the scope for what follows in the batch.
pub(crate) fn begin(shared: &Shared, duration_ms: u32, curve: AnimationCurve) {
    shared
        .transaction
        .set((duration_ms > 0).then_some(Transaction { duration_ms, curve }));
}

/// Stop every animation of `id` (it is being destroyed).
pub(crate) fn forget(shared: &Shared, id: WidgetId) {
    let stopped: Vec<Running> = {
        let mut animations = shared.animations.borrow_mut();
        let keys: Vec<(WidgetId, Channel)> = animations
            .keys()
            .filter(|(w, _)| *w == id)
            .copied()
            .collect();
        keys.into_iter()
            .filter_map(|k| animations.remove(&k))
            .collect()
    };
    for running in stopped {
        running.tick.remove();
    }
}

/// Move `id`'s `channel` to its new value: animated when a transaction is
/// in force and `animate` allows it, else at once. `step(t)` presents the
/// value at eased progress `t` (1 is the new value); it captures the value
/// on screen now as its start.
pub(crate) fn change(
    shared: &Rc<Shared>,
    id: WidgetId,
    channel: Channel,
    widget: &gtk4::Widget,
    animate: bool,
    step: impl Fn(f64) + 'static,
) {
    if let Some(old) = shared.animations.borrow_mut().remove(&(id, channel)) {
        old.tick.remove();
    }
    let transaction = shared.transaction.get().filter(|_| animate);
    let clock = widget.frame_clock().filter(|_| widget.is_mapped());
    let (Some(transaction), Some(clock)) = (transaction, clock) else {
        step(1.0);
        return;
    };
    let start = clock.frame_time();
    let duration = i64::from(transaction.duration_ms) * 1000;
    let curve = transaction.curve;
    let weak = Rc::downgrade(shared);
    let tick = widget.add_tick_callback(move |_, clock| {
        let t = ((clock.frame_time() - start) as f64 / duration as f64).clamp(0.0, 1.0);
        step(ease(curve, t));
        if t < 1.0 {
            return glib::ControlFlow::Continue;
        }
        if let Some(shared) = weak.upgrade() {
            // Returning `Break` removes this callback: forget it without
            // removing it again.
            shared.animations.borrow_mut().remove(&(id, channel));
        }
        glib::ControlFlow::Break
    });
    shared
        .animations
        .borrow_mut()
        .insert((id, channel), Running { tick });
}

/// The eased progress at linear progress `t` (0 to 1): the CSS timing
/// functions `linear`, `ease-in`, `ease-out` and `ease-in-out`.
pub(crate) fn ease(curve: AnimationCurve, t: f64) -> f64 {
    let (x1, y1, x2, y2) = match curve {
        AnimationCurve::Linear => return t,
        AnimationCurve::EaseIn => (0.42, 0.0, 1.0, 1.0),
        AnimationCurve::EaseOut => (0.0, 0.0, 0.58, 1.0),
        AnimationCurve::EaseInOut => (0.42, 0.0, 0.58, 1.0),
        other => {
            aluminium_core::unhandled!("gtk", "AnimationCurve", &other);
            (0.42, 0.0, 0.58, 1.0)
        }
    };
    cubic_bezier(x1, y1, x2, y2, t)
}

/// `cubic-bezier(x1, y1, x2, y2)` at `x`: solve the curve's x for its
/// parameter (Newton's method, then bisection), then evaluate y.
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let coord = |p1: f64, p2: f64, s: f64| {
        let u = 1.0 - s;
        3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s
    };
    let slope = |p1: f64, p2: f64, s: f64| {
        let u = 1.0 - s;
        3.0 * u * u * p1 + 6.0 * u * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
    };
    let mut s = x;
    for _ in 0..8 {
        let error = coord(x1, x2, s) - x;
        if error.abs() < 1e-7 {
            return coord(y1, y2, s);
        }
        let d = slope(x1, x2, s);
        if d.abs() < 1e-6 {
            break;
        }
        s -= error / d;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    s = x;
    for _ in 0..40 {
        let value = coord(x1, x2, s);
        if (value - x).abs() < 1e-7 {
            break;
        }
        if value < x {
            lo = s;
        } else {
            hi = s;
        }
        s = (lo + hi) / 2.0;
    }
    coord(y1, y2, s)
}

fn lerp(a: f32, b: f32, t: f64) -> f32 {
    a + (b - a) * t as f32
}

pub(crate) fn lerp_rect(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(
        lerp(a.x, b.x, t),
        lerp(a.y, b.y, t),
        lerp(a.width, b.width, t),
        lerp(a.height, b.height, t),
    )
}

pub(crate) fn lerp_f32(a: f32, b: f32, t: f64) -> f32 {
    lerp(a, b, t)
}

fn lerp_rgba(a: gdk::RGBA, b: gdk::RGBA, t: f64) -> gdk::RGBA {
    gdk::RGBA::new(
        lerp(a.red(), b.red(), t),
        lerp(a.green(), b.green(), t),
        lerp(a.blue(), b.blue(), t),
        lerp(a.alpha(), b.alpha(), t),
    )
}

fn transparent(color: gdk::RGBA) -> gdk::RGBA {
    gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.0)
}

/// A colour that may be absent: absent reads as the other end, fully
/// transparent, so a colour fades in or out rather than jumping.
fn lerp_color(a: Option<gdk::RGBA>, b: Option<gdk::RGBA>, t: f64) -> Option<gdk::RGBA> {
    match (a, b) {
        (Some(a), Some(b)) => Some(lerp_rgba(a, b, t)),
        (None, Some(b)) => Some(lerp_rgba(transparent(b), b, t)),
        (Some(a), None) if t < 1.0 => Some(lerp_rgba(a, transparent(a), t)),
        _ => None,
    }
}

fn lerp_shadow(a: Option<ShadowStyle>, b: Option<ShadowStyle>, t: f64) -> Option<ShadowStyle> {
    let mix = |a: ShadowStyle, b: ShadowStyle| ShadowStyle {
        color: lerp_rgba(a.color, b.color, t),
        dx: lerp(a.dx, b.dx, t),
        dy: lerp(a.dy, b.dy, t),
        blur: lerp(a.blur, b.blur, t),
    };
    match (a, b) {
        (Some(a), Some(b)) => Some(mix(a, b)),
        (None, Some(b)) => Some(mix(
            ShadowStyle {
                color: transparent(b.color),
                ..b
            },
            b,
        )),
        (Some(a), None) if t < 1.0 => Some(mix(
            a,
            ShadowStyle {
                color: transparent(a.color),
                ..a
            },
        )),
        _ => None,
    }
}

pub(crate) fn lerp_style(a: SurfaceStyle, b: SurfaceStyle, t: f64) -> SurfaceStyle {
    if t >= 1.0 {
        return b;
    }
    let mut radii = [0.0; 4];
    for (i, r) in radii.iter_mut().enumerate() {
        *r = lerp(a.radii[i], b.radii[i], t);
    }
    SurfaceStyle {
        background: lerp_color(a.background, b.background, t),
        border: lerp_color(a.border, b.border, t),
        border_width: lerp(a.border_width, b.border_width, t),
        radii,
        shadow: lerp_shadow(a.shadow, b.shadow, t),
    }
}

pub(crate) fn lerp_paint(a: ShapePaint, b: ShapePaint, t: f64) -> ShapePaint {
    if t >= 1.0 {
        return b;
    }
    let stroke = match (a.stroke, b.stroke) {
        (Some(a), Some(b)) => Some(StrokeStyle {
            color: lerp_rgba(a.color, b.color, t),
            width: lerp(a.width, b.width, t),
            ..b
        }),
        (None, Some(b)) => Some(StrokeStyle {
            color: lerp_rgba(transparent(b.color), b.color, t),
            ..b
        }),
        (Some(a), None) => Some(StrokeStyle {
            color: lerp_rgba(a.color, transparent(a.color), t),
            ..a
        }),
        (None, None) => None,
    };
    ShapePaint {
        fill: lerp_color(a.fill, b.fill, t),
        stroke,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_start_at_zero_end_at_one_and_rise() {
        for curve in [
            AnimationCurve::Linear,
            AnimationCurve::EaseIn,
            AnimationCurve::EaseOut,
            AnimationCurve::EaseInOut,
        ] {
            assert_eq!(ease(curve, 0.0), 0.0);
            assert_eq!(ease(curve, 1.0), 1.0);
            let mut last = 0.0;
            for i in 1..=100 {
                let v = ease(curve, f64::from(i) / 100.0);
                assert!(v >= last - 1e-9, "{curve:?} falls at {i}");
                last = v;
            }
        }
        // Ease-in starts slow, ease-out starts fast; ease-in-out is
        // symmetric about the middle.
        assert!(ease(AnimationCurve::EaseIn, 0.25) < 0.25);
        assert!(ease(AnimationCurve::EaseOut, 0.25) > 0.25);
        assert!((ease(AnimationCurve::EaseInOut, 0.5) - 0.5).abs() < 1e-4);
        // The CSS reference value: ease-in-out at 0.25 is about 0.1291.
        assert!((ease(AnimationCurve::EaseInOut, 0.25) - 0.1291).abs() < 1e-3);
    }

    #[test]
    fn a_fill_fades_in_from_transparent() {
        let red = gdk::RGBA::new(1.0, 0.0, 0.0, 1.0);
        let half = lerp_color(None, Some(red), 0.5).unwrap();
        assert_eq!((half.red(), half.alpha()), (1.0, 0.5));
        assert_eq!(lerp_color(Some(red), None, 1.0), None);
    }
}

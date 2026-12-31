//! `Mutation::Transaction`: animating frames and the animatable props.
//!
//! * **Scope.** `begin` sets the batch's current transaction (a duration of
//!   0 ends it); `end_batch` clears it, so the next batch starts without
//!   one. Within it, a `SetFrame` of a widget that had a frame before the
//!   batch, and a change to `Opacity`, `Background`, `BorderColor`,
//!   `BorderWidth`, `CornerRadius`, `CornerRadii`, `Shadow`, `Fill` or
//!   `Stroke` of a widget that existed before the batch, animate; anything
//!   else (and anything for a widget the batch created) applies at once.
//! * **Frames.** The widget's frame (`WidgetData::frame`, what the core's
//!   layout holds) is the final one at once; what moves is the native
//!   window, through `WidgetData::presented`, which `flush_frames` uses
//!   while it is set.
//! * **Props.** Each tick applies an interpolated prop (colours as
//!   literal `Rgba`s, resolved from the start and end colours), and the
//!   last tick applies the prop exactly as the core sent it, so a system
//!   colour stays one.
//! * **Interruption.** A new animation of a channel that is still
//!   animating starts from the value on screen now. A change outside a
//!   transaction stops the channel's animation and applies at once; a
//!   `Destroy` drops the widget's animations.
//! * **Clock.** A 16 ms timer on the session's broadcast window advances
//!   every animation; it stops when none is left. A tick that arrives
//!   while the core is dispatching waits for the next one.
//!
//! Curves are CSS cubic Béziers (`logic::curve_progress`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::protocol::{
    AnimationCurve, ColorValue, CornerRadii, Prop, Rect, Rgba, Shadow, Stroke, WidgetId,
};

use super::frames::{apply_frame, flush_frames};
use super::palette::{resolve, Palette};
use super::state::{Shared, State, WidgetData};
use super::widgets::apply_prop;
use crate::logic::{curve_progress, lerp, lerp_u8};

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

/// The animation timer's id on the broadcast window.
pub(super) const ANIMATION_TIMER: usize = 0xA17A;
/// The animation frame interval, milliseconds.
const FRAME_MS: u32 = 16;

/// What can animate on a widget.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Channel {
    Frame,
    Opacity,
    Background,
    BorderColor,
    BorderWidth,
    Radii,
    Shadow,
    Fill,
    Stroke,
}

/// A channel's value, resolved for interpolation.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Value {
    Frame(Rect),
    Scalar(f32),
    /// A colour; `None` is no colour (drawn as the other end, transparent).
    Color(Option<Rgba>),
    Radii(CornerRadii),
    /// Colour, offset and blur; `None` is no shadow.
    Shadow(Option<(Rgba, f32, f32, f32)>),
    /// Colour and width (cap and join come from the final prop).
    Stroke(Option<(Rgba, f32)>),
}

struct Animation {
    from: Value,
    to: Value,
    /// Applied on the last tick, as the core sent it (`None` for frames).
    last: Option<Prop>,
    start: Instant,
    duration: Duration,
    curve: AnimationCurve,
}

/// The session's transaction state (`Shared::transactions`).
#[derive(Default)]
pub(super) struct Transactions {
    /// The current batch's transaction: duration and curve.
    current: Option<(Duration, AnimationCurve)>,
    /// Widgets the current batch created: they never animate in it.
    created: HashSet<u64>,
    animations: HashMap<(u64, Channel), Animation>,
    timer: bool,
}

/// `Mutation::Transaction`: what follows in the batch animates (a
/// duration of 0: applies at once).
pub(super) fn begin(shared: &Shared, duration_ms: u32, curve: AnimationCurve) {
    shared.transactions.borrow_mut().current =
        (duration_ms > 0).then(|| (Duration::from_millis(u64::from(duration_ms)), curve));
}

/// `Mutation::Create`: the widget appears as created, unanimated.
pub(super) fn created(shared: &Shared, id: WidgetId) {
    shared.transactions.borrow_mut().created.insert(id.0);
}

/// `Mutation::Destroy`: the widget's animations go with it.
pub(super) fn destroyed(shared: &Shared, id: WidgetId) {
    shared
        .transactions
        .borrow_mut()
        .animations
        .retain(|(w, _), _| *w != id.0);
}

/// The batch is done: the next one starts without a transaction. Starts
/// the clock if anything animates.
pub(super) fn end_batch(shared: &Shared) {
    let start = {
        let mut t = shared.transactions.borrow_mut();
        t.current = None;
        t.created.clear();
        let start = !t.timer && !t.animations.is_empty();
        t.timer |= start;
        start
    };
    if start {
        let hwnd = shared.state.borrow().shell.broadcast_hwnd;
        // SAFETY: a timer on the session's live broadcast window.
        unsafe {
            SetTimer(Some(hwnd), ANIMATION_TIMER, FRAME_MS, None);
        }
    }
}

/// The channel a prop animates on, if it is animatable.
fn channel_of(prop: &Prop) -> Option<Channel> {
    Some(match prop {
        Prop::Opacity(_) => Channel::Opacity,
        Prop::Background(_) => Channel::Background,
        Prop::BorderColor(_) => Channel::BorderColor,
        Prop::BorderWidth(_) => Channel::BorderWidth,
        Prop::CornerRadius(_) | Prop::CornerRadii(_) => Channel::Radii,
        Prop::Shadow(_) => Channel::Shadow,
        Prop::Fill(_) => Channel::Fill,
        Prop::Stroke(_) => Channel::Stroke,
        _ => return None,
    })
}

fn rgba(c: ColorValue, palette: Palette) -> Rgba {
    resolve(c, palette)
}

/// The value `prop` sets, resolved.
fn value_of_prop(prop: &Prop, palette: Palette) -> Option<Value> {
    Some(match *prop {
        Prop::Opacity(o) => Value::Scalar(o),
        Prop::Background(c) | Prop::BorderColor(c) => Value::Color(Some(rgba(c, palette))),
        Prop::BorderWidth(w) => Value::Scalar(w),
        Prop::CornerRadius(r) => Value::Radii(CornerRadii::all(r)),
        Prop::CornerRadii(r) => Value::Radii(r),
        Prop::Shadow(s) => {
            Value::Shadow(s.map(|s| (rgba(s.color, palette), s.offset_x, s.offset_y, s.blur)))
        }
        Prop::Fill(f) => Value::Color(f.map(|c| rgba(c, palette))),
        Prop::Stroke(s) => Value::Stroke(s.map(|s| (rgba(s.color, palette), s.width))),
        _ => return None,
    })
}

/// The value a channel holds in the widget's state (when not animating).
fn value_in_state(w: &WidgetData, channel: Channel, palette: Palette) -> Value {
    let shape = w.shape.as_deref();
    match channel {
        Channel::Frame => Value::Frame(w.presented.unwrap_or(w.frame)),
        Channel::Opacity => Value::Scalar(w.opacity),
        Channel::Background => Value::Color(w.background),
        Channel::BorderColor => Value::Color(w.border_color),
        Channel::BorderWidth => Value::Scalar(w.border_width),
        Channel::Radii => Value::Radii(w.radii),
        Channel::Shadow => Value::Shadow(
            w.shadow
                .map(|s| (rgba(s.color, palette), s.offset_x, s.offset_y, s.blur)),
        ),
        Channel::Fill => Value::Color(shape.and_then(|s| s.fill).map(|c| rgba(c, palette))),
        Channel::Stroke => Value::Stroke(
            shape
                .and_then(|s| s.stroke)
                .map(|s| (rgba(s.color, palette), s.width)),
        ),
    }
}

fn transparent(c: Rgba) -> Rgba {
    Rgba { a: 0, ..c }
}

fn mix(a: Rgba, b: Rgba, p: f32) -> Rgba {
    Rgba {
        r: lerp_u8(a.r, b.r, p),
        g: lerp_u8(a.g, b.g, p),
        b: lerp_u8(a.b, b.b, p),
        a: lerp_u8(a.a, b.a, p),
    }
}

/// `from` to `to` at progress `p`. A missing colour, shadow or stroke at
/// one end is the other end's, transparent.
fn interpolate(from: Value, to: Value, p: f32) -> Value {
    match (from, to) {
        (Value::Frame(a), Value::Frame(b)) => Value::Frame(Rect::new(
            lerp(a.x, b.x, p),
            lerp(a.y, b.y, p),
            lerp(a.width, b.width, p),
            lerp(a.height, b.height, p),
        )),
        (Value::Scalar(a), Value::Scalar(b)) => Value::Scalar(lerp(a, b, p)),
        (Value::Color(a), Value::Color(b)) => Value::Color(match (a, b) {
            (Some(a), Some(b)) => Some(mix(a, b, p)),
            (None, Some(b)) => Some(mix(transparent(b), b, p)),
            (Some(a), None) => Some(mix(a, transparent(a), p)),
            (None, None) => None,
        }),
        (Value::Radii(a), Value::Radii(b)) => Value::Radii(CornerRadii::new(
            lerp(a.top_left, b.top_left, p),
            lerp(a.top_right, b.top_right, p),
            lerp(a.bottom_right, b.bottom_right, p),
            lerp(a.bottom_left, b.bottom_left, p),
        )),
        (Value::Shadow(a), Value::Shadow(b)) => {
            let (a, b) = match (a, b) {
                (Some(a), Some(b)) => (a, b),
                (None, Some(b)) => ((transparent(b.0), b.1, b.2, b.3), b),
                (Some(a), None) => (a, (transparent(a.0), a.1, a.2, a.3)),
                (None, None) => return Value::Shadow(None),
            };
            Value::Shadow(Some((
                mix(a.0, b.0, p),
                lerp(a.1, b.1, p),
                lerp(a.2, b.2, p),
                lerp(a.3, b.3, p),
            )))
        }
        (Value::Stroke(a), Value::Stroke(b)) => {
            let (a, b) = match (a, b) {
                (Some(a), Some(b)) => (a, b),
                (None, Some(b)) => ((transparent(b.0), b.1), b),
                (Some(a), None) => (a, (transparent(a.0), a.1)),
                (None, None) => return Value::Stroke(None),
            };
            Value::Stroke(Some((mix(a.0, b.0, p), lerp(a.1, b.1, p))))
        }
        // Mismatched kinds cannot happen; show the end.
        (_, to) => to,
    }
}

/// The prop that shows `value` on `channel`; `last` (the final prop)
/// supplies what does not interpolate (a stroke's cap and join).
fn prop_for(channel: Channel, value: Value, last: Option<&Prop>) -> Option<Prop> {
    let color = ColorValue::Rgba;
    Some(match (channel, value) {
        (Channel::Opacity, Value::Scalar(o)) => Prop::Opacity(o.clamp(0.0, 1.0)),
        (Channel::Background, Value::Color(Some(c))) => Prop::Background(color(c)),
        (Channel::BorderColor, Value::Color(Some(c))) => Prop::BorderColor(color(c)),
        (Channel::BorderWidth, Value::Scalar(w)) => Prop::BorderWidth(w.max(0.0)),
        (Channel::Radii, Value::Radii(r)) => Prop::CornerRadii(r),
        (Channel::Shadow, Value::Shadow(s)) => {
            Prop::Shadow(s.map(|(c, x, y, blur)| Shadow::new(color(c), x, y, blur.max(0.0))))
        }
        (Channel::Fill, Value::Color(c)) => Prop::Fill(c.map(color)),
        (Channel::Stroke, Value::Stroke(s)) => Prop::Stroke(s.map(|(c, width)| {
            let mut stroke = Stroke::new(color(c), width.max(0.0));
            if let Some(Prop::Stroke(Some(end))) = last {
                stroke = stroke.cap(end.cap).join(end.join);
            }
            stroke
        })),
        _ => return None,
    })
}

/// The value on screen for `channel` of widget `w` now: the animation's,
/// if one runs, else the state's.
fn on_screen(
    t: &Transactions,
    st: &State,
    id: u64,
    channel: Channel,
    now: Instant,
) -> Option<Value> {
    if let Some(a) = t.animations.get(&(id, channel)) {
        return Some(interpolate(a.from, a.to, progress(a, now)));
    }
    let w = st.content.widgets.get(&id)?;
    Some(value_in_state(w, channel, Palette::of(st, w.window)))
}

fn progress(a: &Animation, now: Instant) -> f32 {
    let elapsed = now.saturating_duration_since(a.start).as_secs_f32();
    let t = (elapsed / a.duration.as_secs_f32()).min(1.0);
    curve_progress(a.curve, t)
}

/// A widget that existed, framed, before this batch, and the current
/// transaction, if `id` may animate now.
fn may_animate(shared: &Shared, id: WidgetId) -> Option<(Duration, AnimationCurve)> {
    let t = shared.transactions.borrow();
    let current = t.current?;
    (!t.created.contains(&id.0)).then_some(current)
}

/// `SetFrame`: animate it when a transaction applies, else stop any frame
/// animation and apply it at once (the caller then calls `apply_frame`).
/// Returns whether it was handled.
pub(super) fn set_frame(shared: &Rc<Shared>, id: WidgetId, frame: Rect) -> bool {
    let current = may_animate(shared, id);
    let framed = shared
        .state
        .borrow()
        .content
        .widgets
        .get(&id.0)
        .is_some_and(|w| w.framed);
    let (Some((duration, curve)), true) = (current, framed) else {
        stop(shared, id, Channel::Frame);
        return false;
    };
    let now = Instant::now();
    let from = {
        let t = shared.transactions.borrow();
        on_screen(&t, &shared.state.borrow(), id.0, Channel::Frame, now)
    };
    let Some(Value::Frame(from)) = from else {
        return false;
    };
    if from == frame {
        stop(shared, id, Channel::Frame);
        return false;
    }
    // The layout's frame is final now; the window follows it on screen.
    apply_frame(shared, id, frame);
    if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
        w.presented = Some(from);
    }
    shared.transactions.borrow_mut().animations.insert(
        (id.0, Channel::Frame),
        Animation {
            from: Value::Frame(from),
            to: Value::Frame(frame),
            last: None,
            start: now,
            duration,
            curve,
        },
    );
    true
}

/// `SetProp`: animate an animatable prop when a transaction applies.
/// Returns whether it was handled; otherwise the caller applies it (and a
/// running animation of its channel has stopped).
pub(super) fn set_prop(shared: &Rc<Shared>, id: WidgetId, prop: &Prop) -> bool {
    let Some(channel) = channel_of(prop) else {
        return false;
    };
    let Some((duration, curve)) = may_animate(shared, id) else {
        stop(shared, id, channel);
        return false;
    };
    let now = Instant::now();
    let (from, to) = {
        let t = shared.transactions.borrow();
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return false;
        };
        let palette = Palette::of(&st, w.window);
        (
            on_screen(&t, &st, id.0, channel, now),
            value_of_prop(prop, palette),
        )
    };
    let (Some(from), Some(to)) = (from, to) else {
        stop(shared, id, channel);
        return false;
    };
    if from == to {
        stop(shared, id, channel);
        return false;
    }
    shared.transactions.borrow_mut().animations.insert(
        (id.0, channel),
        Animation {
            from,
            to,
            last: Some(prop.clone()),
            start: now,
            duration,
            curve,
        },
    );
    true
}

/// Stop `channel`'s animation of `id` where it is (the caller applies the
/// new value).
fn stop(shared: &Shared, id: WidgetId, channel: Channel) {
    let removed = shared
        .transactions
        .borrow_mut()
        .animations
        .remove(&(id.0, channel));
    if removed.is_some() && channel == Channel::Frame {
        if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
            w.presented = None;
        }
    }
}

/// The animation timer fired: show every animation's next step.
pub(super) fn tick(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        return;
    }
    let now = Instant::now();
    let steps: Vec<(u64, Channel, Value, Option<Prop>, bool)> = {
        let t = shared.transactions.borrow();
        t.animations
            .iter()
            .map(|(&(id, channel), a)| {
                // Finished on elapsed time, never on the curve's value: a
                // curve can fall a rounding short of 1.0 at its end (ease-in
                // gives 0.99999994), which would leave it running for ever.
                // A finished channel applies its exact final state.
                let done = now.saturating_duration_since(a.start) >= a.duration;
                let value = interpolate(a.from, a.to, progress(a, now));
                (id, channel, value, a.last.clone(), done)
            })
            .collect()
    };
    for (id, channel, value, last, done) in steps {
        let widget = WidgetId(id);
        match (channel, value) {
            (Channel::Frame, Value::Frame(frame)) => {
                let mut st = shared.state.borrow_mut();
                if let Some(w) = st.content.widgets.get_mut(&id) {
                    w.presented = (!done).then_some(frame);
                    let parent = w.parent;
                    if !st.content.pending_frames.contains(&widget) {
                        st.content.pending_frames.push(widget);
                    }
                    // What it overlaps, and what it covers, change.
                    super::order::touch(&mut st, parent);
                    super::behind::changed(&mut st, Some(widget));
                }
            }
            _ => {
                let prop = if done {
                    last
                } else {
                    prop_for(channel, value, last.as_ref())
                };
                if let Some(prop) = prop {
                    if shared.state.borrow().content.widgets.contains_key(&id) {
                        // A step changes the look of what snapshots show, as
                        // a batch's change does.
                        super::behind::changed(&mut shared.state.borrow_mut(), Some(widget));
                        apply_prop(shared, widget, prop);
                    }
                }
            }
        }
        if done {
            shared
                .transactions
                .borrow_mut()
                .animations
                .remove(&(id, channel));
        }
    }
    flush_frames(shared);
    super::order::stack_overlaps(shared);
    super::clipping::cut_editors(shared);
    super::behind::refresh(shared);
    super::images::refresh_changed(shared);
    // Last, as after a batch: a focus ring shows the snapshot behind it.
    super::list_focus::update(shared);
    let stop_timer = {
        let mut t = shared.transactions.borrow_mut();
        let stop = t.timer && t.animations.is_empty();
        if stop {
            t.timer = false;
        }
        stop
    };
    if stop_timer {
        let hwnd = shared.state.borrow().shell.broadcast_hwnd;
        // SAFETY: killing the session's own timer.
        unsafe {
            let _ = KillTimer(Some(hwnd), ANIMATION_TIMER);
        }
    }
}

/// The ground widget `id`'s frame animation covers: the union of where
/// it starts and where it ends, `None` when its frame is not animating.
pub(super) fn frame_sweep(shared: &Shared, id: WidgetId) -> Option<Rect> {
    let t = shared.transactions.try_borrow().ok()?;
    let a = t.animations.get(&(id.0, Channel::Frame))?;
    let (Value::Frame(from), Value::Frame(to)) = (a.from, a.to) else {
        return None;
    };
    let (left, top) = (from.x.min(to.x), from.y.min(to.y));
    let right = (from.x + from.width).max(to.x + to.width);
    let bottom = (from.y + from.height).max(to.y + to.height);
    Some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

/// For tests: the channels still animating, and whether the timer runs.
#[cfg(test)]
pub(super) fn animating(shared: &Shared) -> (usize, bool) {
    let t = shared.transactions.borrow();
    (t.animations.len(), t.timer)
}

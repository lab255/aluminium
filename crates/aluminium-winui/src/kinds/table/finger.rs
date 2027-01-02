//! A finger on the table. Until it has gone some way it may still tap, and the
//! `ScrollViewer` does not have it: that would take each finger from the start, and of
//! several that came while the app was busy only one would be told of. Then
//!
//! - one that came down on the rows is the `ScrollViewer`'s, which has all that WinUI
//!   does with it ([`UIElement::TryStartDirectManipulation`]);
//! - one on a control in a cell, which lies over the `ScrollViewer` and not in it, is
//!   followed here. The control loses it, so that it is not pressed;
//! - one on a slider stays the slider's.
//!
//! What is followed here stays at the end of the rows: what the table is in does not
//! go on with it.

use std::cell::Cell;

use windows_core::Interface;

use super::windows_only::Table;
use crate::bindings::*;
use crate::xaml::Result;

/// How far it goes before it is no tap, in points: 2.7 mm, as of Windows' own views.
/// No program can ask for it.
const FAR: f32 = 10.0;
/// What the last of its way is measured over, and the swing that it leaves, in
/// microseconds.
const LAST: u64 = 100_000;
const SWING: f32 = 250_000.0;
/// Slower than this, in points for each microsecond, it leaves none.
const SLOW: f32 = 0.0001;

/// A finger at a time, as Windows tells of it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Touch {
    pub id: u32,
    pub at: (f32, f32),
    pub time: u64,
}

/// Whose it is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Whose {
    /// It has not gone far.
    Nobodys,
    /// The `ScrollViewer` has it, or the control.
    Theirs,
    /// The rows follow it, and the control may still have it too.
    Ours { taken: bool },
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u32,
    from: (f32, f32),
    on_control: bool,
    whose: Whose,
    /// Where it was last, and some time before that.
    last: Touch,
    before: Touch,
    is_up: bool,
}

/// The last finger on a table.
#[derive(Default)]
pub(super) struct Fingers(Cell<Option<Finger>>);

impl Table {
    /// A finger came down, on a control in a cell or not. `stays`: that uses its way
    /// itself.
    pub(crate) fn finger_down(&self, touch: Touch, on_control: bool, stays: bool) {
        self.fingers.0.set(Some(Finger {
            id: touch.id,
            from: touch.at,
            on_control,
            whose: if stays { Whose::Theirs } else { Whose::Nobodys },
            last: touch,
            before: touch,
            is_up: false,
        }));
    }

    /// It is at `touch` now. XAML's `pointer` of it, if it is XAML that says so.
    pub(crate) fn finger_moved(&self, touch: Touch, pointer: Option<&Pointer>) -> Result<()> {
        let is_it = |finger: &Finger| finger.id == touch.id && !finger.is_up;
        let Some(mut finger) = self.fingers.0.get().filter(is_it) else {
            return Ok(());
        };
        let (x, y) = (touch.at.0 - finger.from.0, touch.at.1 - finger.from.1);
        if finger.whose == Whose::Nobodys && x.abs().max(y.abs()) >= FAR {
            // Only XAML's own event can hand it on.
            if !finger.on_control && pointer.is_none() {
                return Ok(());
            }
            let started = match pointer.filter(|_| !finger.on_control) {
                Some(pointer) => UIElement::TryStartDirectManipulation(pointer).unwrap_or(false),
                None => false,
            };
            finger.whose = match started || !self.scroll.goes(x.abs() > y.abs())? {
                true => Whose::Theirs,
                false => Whose::Ours { taken: false },
            };
            (finger.last, finger.before) = (touch, touch);
            self.fingers.0.set(Some(finger));
            if finger.whose != Whose::Theirs {
                if let Some(host) = self.host.get() {
                    (host.end_presses)();
                }
            }
        }
        let Whose::Ours { taken } = finger.whose else {
            return Ok(());
        };
        if let Some(pointer) = pointer.filter(|_| !taken) {
            let panel = self.panel.cast::<IUIElement>()?;
            let taken = panel.CapturePointer(pointer)?;
            finger.whose = Whose::Ours { taken };
        }
        let (x, y) = (touch.at.0 - finger.last.at.0, touch.at.1 - finger.last.at.1);
        if touch.time.saturating_sub(finger.before.time) > LAST {
            finger.before = finger.last;
        }
        finger.last = touch;
        self.fingers.0.set(Some(finger));
        self.scroll.pull((-x).into(), (-y).into())
    }

    /// It went up, or something else has it. The rows go on by its swing.
    pub(crate) fn finger_up(&self, lost: bool) {
        let Some(mut finger) = self.fingers.0.get().filter(|finger| !finger.is_up) else {
            return;
        };
        finger.is_up = true;
        self.fingers.0.set(Some(finger));
        if lost || !matches!(finger.whose, Whose::Ours { .. }) {
            return;
        }
        let (now, before) = (finger.last, finger.before);
        let took = now.time.saturating_sub(before.time).max(1) as f32;
        let speed = |now: f32, before: f32| {
            let speed = (now - before) / took;
            if speed.abs() < SLOW {
                0.0
            } else {
                speed
            }
        };
        let way = |speed: f32| f64::from(-speed * SWING);
        let (x, y) = (speed(now.at.0, before.at.0), speed(now.at.1, before.at.1));
        if (x, y) != (0.0, 0.0) {
            let _ = self.scroll.swing(way(x), way(y));
        }
    }

    /// Whether the last finger scrolled the rows, so that its end is no tap.
    pub(super) fn finger_scrolled(&self) -> bool {
        let finger = self.fingers.0.get();
        finger.is_some_and(|finger| matches!(finger.whose, Whose::Ours { .. }))
    }
}

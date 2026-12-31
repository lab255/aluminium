//! `Slider`: WinUI's own, but the steps are the core's. WinUI counts its steps
//! from zero, not from the minimum, and differs where the last one is shorter
//! or where the app set a value between two. So the control knows of no
//! steps: it says where the pointer is, and what that means is worked out
//! here, once. The arrow keys never reach it.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{Event, Prop, WidgetId};
use windows_core::Interface;

use super::{arrow, grid, shown, taken, Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::Result;

pub struct Track {
    id: WidgetId,
    slider: Slider,
    /// The value both sides know, as the core has it.
    known: Cell<f64>,
    /// The one the core has heard of, or has set.
    told: Cell<f64>,
    range: Cell<(f64, f64)>,
    step: Cell<f64>,
    /// We write now: what XAML says of it is nothing the user did.
    writing: Cell<bool>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Track>> {
    let slider: Slider = tell.control()?;
    // WinUI's bubble over the thumb shows the bare number, which an app
    // cannot word; no other backend has one.
    slider.cast::<ISlider>()?.SetIsThumbToolTipEnabled(false)?;
    let kind = Rc::new(Track {
        id,
        slider: slider.clone(),
        known: Cell::new(0.0),
        told: Cell::new(0.0),
        range: Cell::new((0.0, 1.0)),
        step: Cell::new(0.0),
        writing: Cell::new(false),
    });
    kind.show()?;
    let mut events = Vec::new();
    let (me, told) = (Rc::downgrade(&kind), tell.clone());
    events.push(slider.cast::<IRangeBase>()?.ValueChanged(handler!(
        move |args: RangeBaseValueChangedEventArgs| {
            if let (Some(me), Ok(value)) = (me.upgrade(), args.NewValue()) {
                if let Some(event) = me.report(value) {
                    told(event);
                }
            }
        }
    ))?);
    let ui = slider.cast::<IUIElement>()?;
    let me = Rc::downgrade(&kind);
    // Before the control has it. The step belongs to this one key press: what
    // else changes the value while the key is held is no step.
    events.push(ui.PreviewKeyDown(handler!(move |args: KeyRoutedEventArgs| {
        if let Some(me) = me.upgrade() {
            // A key XAML cannot tell us of stays the control's.
            if let Ok(Some(event)) = me.key(args) {
                tell(event);
            }
        }
    }))?);
    Ok(Made { events, kind })
}

impl Control for Track {
    fn element(&self) -> Result<UIElement> {
        self.slider.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Value(value) => {
                self.known.set(value);
                self.told.set(value);
            }
            Prop::Range { min, max } => self.range.set((min, max)),
            Prop::Step(step) => self.step.set(step),
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => return Ok(None),
            other => return Ok(Some(other)),
        }
        self.show()?;
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            value: Some(self.slider.cast::<IRangeBase>()?.Value()?),
            ..Read::default()
        })
    }

    fn told(&self, event: &Event) {
        if let Event::ValueChanged { value, .. } = event {
            self.told.set(*value);
        }
    }

    fn put_back(&self) -> Result<()> {
        self.known.set(self.told.get());
        self.show()
    }
}

impl Track {
    /// Range, step and value, whatever changed: XAML forces each into the
    /// others as it takes them, and the value has to come last.
    fn show(&self) -> Result<()> {
        let (min, max, value) = shown(self.range.get(), self.known.get());
        let length = max - min;
        let step = self.step.get();
        // What another program is told of the steps.
        let (small, large) = if step.is_finite() && step > 0.0 {
            (step, (length / 10.0 / step).round().max(1.0) * step)
        } else {
            (length / 100.0, length / 10.0)
        };
        let base = self.slider.cast::<IRangeBase>()?;
        let was = self.writing.replace(true);
        let done = (|| {
            base.SetMinimum(min)?;
            base.SetMaximum(max)?;
            self.slider
                .cast::<ISlider>()?
                .SetStepFrequency(grid(length))?;
            base.SetSmallChange(small)?;
            base.SetLargeChange(large)?;
            base.SetValue(value)
        })();
        self.writing.set(was);
        done
    }

    /// An arrow moves by one of the core's steps, or by a hundredth.
    fn key(&self, args: &KeyRoutedEventArgs) -> Result<Option<Event>> {
        let up = match args.Key()? {
            VirtualKey::Right | VirtualKey::Up => true,
            VirtualKey::Left | VirtualKey::Down => false,
            _ => return Ok(None),
        };
        args.SetHandled(true)?;
        // As the control does: the focus is the keyboard's from now on.
        let ui = self.slider.cast::<IUIElement>()?;
        if ui.FocusState()? != FocusState::Keyboard {
            ui.Focus(FocusState::Keyboard)?;
        }
        // From where the thumb is: the app's value may be outside of the range.
        let (_, _, from) = shown(self.range.get(), self.known.get());
        let to = arrow(from, self.range.get(), self.step.get(), up);
        if to == from {
            return Ok(None);
        }
        self.write(to)?;
        Ok(self.news(to))
    }

    fn write(&self, value: f64) -> Result<()> {
        let was = self.writing.replace(true);
        let done = (self.slider.cast::<IRangeBase>()).and_then(|base| base.SetValue(value));
        self.writing.set(was);
        done
    }

    /// The user has it at `value`: news, or not.
    fn news(&self, value: f64) -> Option<Event> {
        let id = self.id;
        (self.known.replace(value) != value).then_some(Event::ValueChanged { id, value })
    }

    /// The control says it is at `value` now.
    fn report(&self, value: f64) -> Option<Event> {
        if self.writing.get() {
            return None;
        }
        let to = taken(value, self.range.get(), self.step.get());
        if to != value {
            // It stays at `value` if XAML refuses, and the core has ours.
            let _ = self.write(to);
        }
        self.news(to)
    }
}

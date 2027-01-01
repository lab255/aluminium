//! `ProgressBar`: WinUI's own.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::Prop;
use windows_core::Interface;

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::xaml::Result;

pub struct Progress {
    bar: ProgressBar,
    // As the core gave them, in whatever order: XAML forces the value into
    // the range it has at that moment.
    value: Cell<f64>,
    range: Cell<(f64, f64)>,
}

/// It tells the core nothing.
pub fn make(tell: &Tell) -> Result<Made<Progress>> {
    let kind = Rc::new(Progress {
        bar: tell.control()?,
        value: Cell::new(0.0),
        range: Cell::new((0.0, 1.0)),
    });
    kind.show()?;
    Ok(Made {
        events: Vec::new(),
        kind,
    })
}

impl Control for Progress {
    fn element(&self) -> Result<UIElement> {
        self.bar.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            // Kept while the bar only shows that something runs.
            Prop::Value(value) => self.value.set(value),
            Prop::Range { min, max } => self.range.set((min, max)),
            Prop::Indeterminate(on) => {
                self.bar.SetIsIndeterminate(on)?;
                return Ok(None);
            }
            other => return Ok(Some(other)),
        }
        self.show()?;
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            value: Some(self.bar.cast::<IRangeBase>()?.Value()?),
            indeterminate: Some(self.bar.IsIndeterminate()?),
            ..Read::default()
        })
    }
}

impl Progress {
    fn show(&self) -> Result<()> {
        let bar = self.bar.cast::<IRangeBase>()?;
        let (min, max, value) = super::shown(self.range.get(), self.value.get());
        // Each of these moves the others to keep the order: the value last.
        bar.SetMinimum(min)?;
        bar.SetMaximum(max)?;
        bar.SetValue(value)
    }
}

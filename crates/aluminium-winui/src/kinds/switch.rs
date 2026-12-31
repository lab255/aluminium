//! `Switch`: WinUI's `ToggleSwitch`, without its words.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{Event, Prop, WidgetId};
use windows_core::Interface;

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::{boxed, Result};

pub struct Switch {
    id: WidgetId,
    switch: ToggleSwitch,
    /// The value both sides know.
    known: Cell<bool>,
    /// The one the core has heard of, or has set.
    told: Cell<bool>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Switch>> {
    let switch: ToggleSwitch = tell.control()?;
    // Its own least width is 154, and it says "On" and "Off" beside itself.
    switch.cast::<IFrameworkElement>()?.SetMinWidth(0.0)?;
    let own = switch.cast::<IToggleSwitch>()?;
    own.SetOnContent(&boxed(""))?;
    own.SetOffContent(&boxed(""))?;
    let kind = Rc::new(Switch {
        id,
        switch,
        known: Cell::new(false),
        told: Cell::new(false),
    });
    let me = Rc::downgrade(&kind);
    let toggled = own.Toggled(handler!(move || {
        if let Some(event) = me.upgrade().and_then(|me| me.report()) {
            tell(event);
        }
    }))?;
    Ok(Made {
        events: vec![toggled],
        kind,
    })
}

impl Control for Switch {
    fn element(&self) -> Result<UIElement> {
        self.switch.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Checked(on) => {
                self.told.set(on);
                self.show(on)?;
            }
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            checked: Some(self.switch.cast::<IToggleSwitch>()?.IsOn()?),
            ..Read::default()
        })
    }

    fn told(&self, event: &Event) {
        if let Event::Toggled { value, .. } = event {
            self.told.set(*value);
        }
    }

    fn put_back(&self) -> Result<()> {
        self.show(self.told.get())
    }
}

impl Switch {
    fn show(&self, on: bool) -> Result<()> {
        // Known before XAML says it back, from inside the setter.
        if self.known.replace(on) != on {
            self.switch.cast::<IToggleSwitch>()?.SetIsOn(on)?;
        }
        Ok(())
    }

    /// The control says that it changed.
    fn report(&self) -> Option<Event> {
        let value = self.switch.cast::<IToggleSwitch>().ok()?.IsOn().ok()?;
        (self.known.replace(value) != value).then_some(Event::Toggled { id: self.id, value })
    }
}

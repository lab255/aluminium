//! `Checkbox`: WinUI's `CheckBox`.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{Event, Prop, WidgetId};
use windows_core::Interface;

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::{boxed, Result};

pub struct Checkbox {
    id: WidgetId,
    check: CheckBox,
    /// The value both sides know.
    known: Cell<bool>,
    /// The one the core has heard of, or has set.
    told: Cell<bool>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Checkbox>> {
    let check: CheckBox = tell.control()?;
    // Its own least width is 120, whatever the text.
    check.cast::<IFrameworkElement>()?.SetMinWidth(0.0)?;
    let toggle = check.cast::<IToggleButton>()?;
    let kind = Rc::new(Checkbox {
        id,
        check,
        known: Cell::new(false),
        told: Cell::new(false),
    });
    let mut events = Vec::new();
    // Not `Click`, which a toggle by UI Automation does not raise.
    for value in [true, false] {
        let (me, tell) = (Rc::downgrade(&kind), tell.clone());
        let told = move || {
            if let Some(event) = me.upgrade().and_then(|me| me.report(value)) {
                tell(event);
            }
        };
        events.push(if value {
            toggle.Checked(handler!(move || told()))?
        } else {
            toggle.Unchecked(handler!(move || told()))?
        });
    }
    Ok(Made { events, kind })
}

impl Control for Checkbox {
    fn element(&self) -> Result<UIElement> {
        self.check.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Text(text) => self
                .check
                .cast::<IContentControl>()?
                .SetContent(&boxed(&text))?,
            Prop::FontSize(size) => self.check.cast::<IControl>()?.SetFontSize(size.into())?,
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
        let content = self.check.cast::<IContentControl>()?.Content()?;
        Ok(Read {
            text: Some(
                content
                    .cast::<windows_reference::IReference<windows_core::HSTRING>>()?
                    .Value()?
                    .to_string_lossy(),
            ),
            checked: Some(self.check.cast::<IToggleButton>()?.IsChecked()?),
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

impl Checkbox {
    fn show(&self, on: bool) -> Result<()> {
        // Known before XAML says it back, from inside the setter.
        if self.known.replace(on) != on {
            self.check.cast::<IToggleButton>()?.SetIsChecked(Some(on))?;
        }
        Ok(())
    }

    /// The control says it is `value` now.
    fn report(&self, value: bool) -> Option<Event> {
        (self.known.replace(value) != value).then_some(Event::Toggled { id: self.id, value })
    }
}

//! `Select`: WinUI's `ComboBox`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{Event, Prop, WidgetId};
use windows_core::Interface;

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::{boxed, Result};

pub struct Select {
    id: WidgetId,
    list: ComboBox,
    items: RefCell<Vec<String>>,
    /// The choice both sides know. With no items it is 0, and the control
    /// shows none.
    known: Cell<usize>,
    /// The one the core has heard of, or has set.
    told: Cell<usize>,
    /// We close the list: a choice made by that is nobody's.
    closing: Cell<bool>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Select>> {
    let list: ComboBox = tell.control()?;
    let kind = Rc::new(Select {
        id,
        list,
        items: RefCell::default(),
        known: Cell::new(0),
        told: Cell::new(0),
        closing: Cell::new(false),
    });
    let me = Rc::downgrade(&kind);
    let changed = kind
        .list
        .cast::<ISelector>()?
        .SelectionChanged(handler!(move || {
            if let Some(event) = me.upgrade().and_then(|me| me.report()) {
                tell(event);
            }
        }))?;
    Ok(Made {
        events: vec![changed],
        kind,
    })
}

impl Control for Select {
    fn element(&self) -> Result<UIElement> {
        self.list.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Items(items) => {
                if *self.items.borrow() == items {
                    return Ok(None);
                }
                self.close()?;
                for choice in [&self.known, &self.told] {
                    choice.set(super::in_range(choice.get(), items.len()));
                }
                self.items.replace(items.clone());
                let list = self.list.cast::<IItemsControl>()?.Items()?;
                // XAML has no choice in between, which is nobody's choice.
                list.Clear()?;
                for item in &items {
                    list.Append(&boxed(item))?;
                }
                self.show()?;
            }
            Prop::Selected(index) => {
                let index = super::in_range(index, self.items.borrow().len());
                self.known.set(index);
                self.told.set(index);
                self.show()?;
            }
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            selected: usize::try_from(self.list.cast::<ISelector>()?.SelectedIndex()?).ok(),
            ..Read::default()
        })
    }

    /// (WinUI closes the list of one that is hidden by itself, so for that no
    /// case needs it. For the rest: `content_probe open`.)
    fn cancel(&self, _hidden: bool) {
        let _ = self.close();
    }

    fn is_open(&self) -> bool {
        let list = self.list.cast::<IComboBox>();
        list.is_ok_and(|list| list.IsDropDownOpen().unwrap_or(false))
    }

    fn told(&self, event: &Event) {
        if let Event::SelectionChanged { index, .. } = event {
            self.told.set(*index);
        }
    }

    fn put_back(&self) -> Result<()> {
        self.known.set(self.told.get());
        self.show()
    }
}

impl Select {
    /// Close the list. One of its rows has the focus, and when the rows go XAML
    /// would give that to the first control of the window. It closes later
    /// than it says, so the control takes the focus itself.
    fn close(&self) -> Result<()> {
        let list = self.list.cast::<IComboBox>()?;
        if list.IsDropDownOpen()? {
            self.closing.set(true);
            let closed = list.SetIsDropDownOpen(false);
            self.closing.set(false);
            closed?;
            self.list
                .cast::<IUIElement>()?
                .Focus(FocusState::Programmatic)?;
        }
        Ok(())
    }

    fn show(&self) -> Result<()> {
        let index = if self.items.borrow().is_empty() {
            -1
        } else {
            self.known.get() as i32
        };
        let list = self.list.cast::<ISelector>()?;
        if list.SelectedIndex()? != index {
            list.SetSelectedIndex(index)?;
        }
        Ok(())
    }

    /// The control says that its choice changed. It is asked, not the event:
    /// that may speak of a choice we have replaced since.
    fn report(&self) -> Option<Event> {
        if self.closing.get() {
            return None;
        }
        let index = self.list.cast::<ISelector>().ok()?.SelectedIndex().ok()?;
        let index = usize::try_from(index).ok()?;
        (self.known.replace(index) != index)
            .then_some(Event::SelectionChanged { id: self.id, index })
    }
}

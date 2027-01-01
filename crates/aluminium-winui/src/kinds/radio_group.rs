//! `RadioGroup`: WinUI's `RadioButtons`, which brings the arrow keys, one Tab
//! stop and the places in the set.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{Event, Prop, WidgetId};
use windows_core::Interface;

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::{boxed, Result};

/// The control has a margin of 8 under its header, also without a header.
const WITHOUT_MARGIN: &str = "<RadioButtons \
    xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' \
    xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'><RadioButtons.Resources>\
    <Thickness x:Key='RadioButtonsTopHeaderMargin'>0</Thickness>\
    </RadioButtons.Resources></RadioButtons>";

pub struct RadioGroup {
    id: WidgetId,
    tell: Tell,
    group: RadioButtons,
    items: RefCell<Vec<String>>,
    rows: RefCell<Vec<Row>>,
    font: Cell<Option<f32>>,
    /// The choice both sides know. With no items it is 0, and the control
    /// shows none.
    known: Cell<usize>,
    /// The one the core has heard of, or has set.
    told: Cell<usize>,
    /// The rows change: a choice XAML makes meanwhile is nobody's.
    filling: Cell<bool>,
}

/// A row, and whether it is still one: another program may keep it.
type Row = (RadioButton, Rc<Cell<bool>>);

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<RadioGroup>> {
    let group: RadioButtons = XamlReader::Load(WITHOUT_MARGIN)?.cast()?;
    let kind = Rc::new(RadioGroup {
        id,
        tell: tell.clone(),
        group,
        items: RefCell::default(),
        rows: RefCell::default(),
        font: Cell::new(None),
        known: Cell::new(0),
        told: Cell::new(0),
        filling: Cell::new(false),
    });
    let me = Rc::downgrade(&kind);
    let changed = kind
        .group
        .cast::<IRadioButtons>()?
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

impl Control for RadioGroup {
    fn element(&self) -> Result<UIElement> {
        self.group.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Items(items) => {
                if *self.items.borrow() == items {
                    return Ok(None);
                }
                for choice in [&self.known, &self.told] {
                    choice.set(super::in_range(choice.get(), items.len()));
                }
                self.items.replace(items.clone());
                self.filling.set(true);
                let filled = self.refill(&items);
                self.filling.set(false);
                filled?;
            }
            Prop::Selected(index) => {
                let index = super::in_range(index, self.items.borrow().len());
                self.known.set(index);
                self.told.set(index);
                self.show()?;
            }
            Prop::FontSize(size) => {
                self.font.set(Some(size));
                let rows = self.rows.borrow().clone();
                for (row, _) in rows {
                    row.cast::<IControl>()?.SetFontSize(size.into())?;
                }
            }
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            selected: usize::try_from(self.group.cast::<IRadioButtons>()?.SelectedIndex()?).ok(),
            ..Read::default()
        })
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

impl RadioGroup {
    fn row(&self, text: &str) -> Result<Row> {
        let there = Rc::new(Cell::new(true));
        let row: RadioButton = self.tell.part(there.clone())?;
        // Its own least width is 120.
        row.cast::<IFrameworkElement>()?.SetMinWidth(0.0)?;
        row.cast::<IContentControl>()?.SetContent(&boxed(text))?;
        if let Some(size) = self.font.get() {
            row.cast::<IControl>()?.SetFontSize(size.into())?;
        }
        Ok((row, there))
    }

    /// The rows stay as far as they go, and only their texts change: a row
    /// that went would take the focus with it, to the window's first control.
    fn refill(&self, items: &[String]) -> Result<()> {
        let mut rows = self.rows.borrow().clone();
        let list = self.group.cast::<IRadioButtons>()?.Items()?;
        for ((row, _), text) in rows.iter().zip(items) {
            row.cast::<IContentControl>()?.SetContent(&boxed(text))?;
        }
        for text in items.iter().skip(rows.len()) {
            let row = self.row(text)?;
            list.Append(&row.0.cast::<windows_core::IInspectable>()?)?;
            rows.push(row);
        }
        let gone = rows.split_off(items.len());
        let mut focused = false;
        for (row, there) in &gone {
            there.set(false);
            focused |= row.cast::<IUIElement>()?.FocusState()? != FocusState::Unfocused;
        }
        for _ in &gone {
            list.RemoveAtEnd()?;
        }
        let chosen = rows.get(self.known.get()).cloned();
        self.rows.replace(rows);
        self.show()?;
        if let (true, Some((row, _))) = (focused, chosen) {
            // The group gives the focus of a row that went to its first one,
            // in its next layout: so that comes now, and ours after it.
            let group = self.group.cast::<IUIElement>()?;
            group.UpdateLayout()?;
            row.cast::<IUIElement>()?.Focus(FocusState::Programmatic)?;
            self.show()?;
        }
        Ok(())
    }

    fn show(&self) -> Result<()> {
        let index = if self.items.borrow().is_empty() {
            -1
        } else {
            self.known.get() as i32
        };
        let group = self.group.cast::<IRadioButtons>()?;
        if group.SelectedIndex()? != index {
            group.SetSelectedIndex(index)?;
        }
        Ok(())
    }

    /// The control says that its choice changed. It is asked, not the event:
    /// that may speak of a choice we have replaced since.
    fn report(&self) -> Option<Event> {
        if self.filling.get() {
            return None;
        }
        let index = self
            .group
            .cast::<IRadioButtons>()
            .ok()?
            .SelectedIndex()
            .ok()?;
        let index = usize::try_from(index).ok()?;
        (self.known.replace(index) != index)
            .then_some(Event::SelectionChanged { id: self.id, index })
    }
}

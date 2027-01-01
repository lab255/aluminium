//! The wheel while a menu of the window is open: it does nothing, as on Win32,
//! where the menu takes all of the mouse.
//!
//! The pointer's events reach the controls also under an open menu. A
//! control does what the wheel is for once it hears of it itself, and what is
//! inside it hears first: so the outermost part of its template takes the
//! turn there, and that of each `ScrollViewer` inside.

use std::cell::RefCell;

use aluminium_core::protocol::WidgetKind;
use windows_core::{EventRevoker, Interface};

use crate::bindings::*;
use crate::handler;
use crate::kinds::Tell;
use crate::xaml::Result;

/// Whether the wheel does something over a `kind`.
fn turns(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Scroll
            | WidgetKind::TextInput
            | WidgetKind::TextArea
            | WidgetKind::SecureInput
            | WidgetKind::NumberInput
            | WidgetKind::Select
            | WidgetKind::DatePicker
            | WidgetKind::LogView
            | WidgetKind::Table
            | WidgetKind::CellGrid
    )
}

/// Keep the wheel from `element`, a widget of `kind`, while a menu is open.
pub(super) fn keep_still(
    kind: WidgetKind,
    element: &UIElement,
    tell: Tell,
) -> Result<Option<EventRevoker>> {
    if !turns(kind) {
        return Ok(None);
    }
    let parts = RefCell::new(Vec::new());
    let widget = element.downgrade()?;
    // Its template is there by then, also where it was hidden at first.
    let entered = element
        .cast::<IUIElement>()?
        .PointerEntered(handler!(move || {
            let Some(widget) = widget.upgrade().filter(|_| parts.borrow().is_empty()) else {
                return;
            };
            let found = || -> Result<Vec<EventRevoker>> {
                let (object, mut found) = (widget.cast()?, Vec::new());
                if widget.cast::<IControl>().is_ok() {
                    hold(&object, &tell, &mut found)?;
                }
                views(&object, &tell, &mut found)?;
                Ok(found)
            };
            let found = found().expect("the parts that the wheel turns");
            parts.replace(found);
        }))?;
    Ok(Some(entered))
}

/// Hold the outermost part of `control`, if it has one yet.
fn hold(control: &DependencyObject, tell: &Tell, held: &mut Vec<EventRevoker>) -> Result<()> {
    if VisualTreeHelper::GetChildrenCount(control)? == 0 {
        return Ok(());
    }
    let inside = VisualTreeHelper::GetChild(control, 0)?.cast::<IUIElement>()?;
    let tell = tell.clone();
    held.push(
        inside.PointerWheelChanged(handler!(move |args: PointerRoutedEventArgs| {
            if !tell.is_pointer_free() {
                let _ = args.SetHandled(true);
            }
        }))?,
    );
    Ok(())
}

/// Each `ScrollViewer` in `element`. What is in one is held with it.
fn views(element: &DependencyObject, tell: &Tell, held: &mut Vec<EventRevoker>) -> Result<()> {
    if element.cast::<ScrollViewer>().is_ok() {
        return hold(element, tell, held);
    }
    for i in 0..VisualTreeHelper::GetChildrenCount(element)? {
        views(&VisualTreeHelper::GetChild(element, i)?, tell, held)?;
    }
    Ok(())
}

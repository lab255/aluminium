//! The wheel while a menu of the window is open: it does nothing, as on Win32,
//! where the menu takes all of the mouse.
//!
//! The pointer's events reach the controls also under an open menu. A
//! control does what the wheel is for once it hears of it itself, and what is
//! inside it hears first: so the outermost part of its template takes the
//! turn there, and that of each `ScrollViewer` inside.

use std::cell::{Cell, RefCell};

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

/// A part that takes the turn.
struct Held {
    part: IUIElement,
    _turn: EventRevoker,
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
    let held = RefCell::new(Vec::<Held>::new());
    let warned = Cell::new(false);
    let widget = element.downgrade()?;
    // Its template is there by then, also where it was hidden at first. It can be
    // another one each time.
    let entered = element
        .cast::<IUIElement>()?
        .PointerEntered(handler!(move || {
            let Some(widget) = widget.upgrade() else {
                return;
            };
            let now = || -> Result<Option<Vec<Held>>> {
                let parts = parts_of(&widget)?;
                let same = {
                    let held = held.borrow();
                    let mut both = held.iter().zip(&parts);
                    held.len() == parts.len() && both.all(|(held, part)| held.part == *part)
                };
                match same {
                    true => Ok(None),
                    false => (parts.into_iter().map(|part| hold(part, &tell)))
                        .collect::<Result<_>>()
                        .map(Some),
                }
            };
            match now() {
                Ok(None) => {}
                Ok(Some(now)) => _ = held.replace(now),
                // The next time it is tried again.
                Err(why) => {
                    held.take();
                    if !warned.replace(true) {
                        eprintln!("aluminium-winui: the wheel under a menu, {kind:?}: {why}");
                    }
                }
            }
        }))?;
    Ok(Some(entered))
}

fn hold(part: IUIElement, tell: &Tell) -> Result<Held> {
    let tell = tell.clone();
    let turn = part.PointerWheelChanged(handler!(move |args: PointerRoutedEventArgs| {
        if !tell.is_pointer_free() {
            let _ = args.SetHandled(true);
        }
    }))?;
    Ok(Held { part, _turn: turn })
}

/// The outermost part inside `widget`, if it is a control, and inside each
/// `ScrollViewer` in it.
fn parts_of(widget: &UIElement) -> Result<Vec<IUIElement>> {
    let (object, mut parts) = (widget.cast()?, Vec::new());
    if widget.cast::<IControl>().is_ok() {
        parts.extend(inside(&object)?);
    }
    views(&object, &mut parts)?;
    Ok(parts)
}

/// None before its template is there.
fn inside(control: &DependencyObject) -> Result<Option<IUIElement>> {
    match VisualTreeHelper::GetChildrenCount(control)? {
        0 => Ok(None),
        _ => VisualTreeHelper::GetChild(control, 0)?.cast().map(Some),
    }
}

/// What is in a `ScrollViewer` is held with it.
fn views(element: &DependencyObject, parts: &mut Vec<IUIElement>) -> Result<()> {
    if element.cast::<ScrollViewer>().is_ok() {
        parts.extend(inside(element)?);
        return Ok(());
    }
    for i in 0..VisualTreeHelper::GetChildrenCount(element)? {
        views(&VisualTreeHelper::GetChild(element, i)?, parts)?;
    }
    Ok(())
}

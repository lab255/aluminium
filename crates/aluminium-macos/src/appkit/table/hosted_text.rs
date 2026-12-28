//! The colour of text hosted in a selected row while its table draws the
//! selection grey for a reason the core does not hear of.
//!
//! The core colours a hosted label for the fill of its row: white on the
//! accent while the table has the focus. AppKit also draws the selection
//! grey while the window is not the key one, which moves no focus
//! (`focus.rs`), and white on that grey is unreadable. So in a row drawn
//! grey, a label in one of the look's colours for the accent takes the
//! same text's colour for the grey fill, and gets its own back with the
//! accent.

use objc2::rc::Retained;
use objc2::{DefinedClass, Message};
use objc2_app_kit::{NSColor, NSTextField, NSView};

use super::super::color::ns_color;
use super::view::{AluCellView, AluRowView, AluTableView, HostLayer};

/// A label drawn in another colour than the core gave it.
pub(super) struct Recolored {
    field: Retained<NSTextField>,
    given: Retained<NSColor>,
    drawn: Retained<NSColor>,
}

/// `row` is selected, or drawn with the accent, or neither, since: its
/// hosted labels follow.
pub(super) fn follow_row(row: &AluRowView) {
    // SAFETY: a plain getter on a live view.
    let table = unsafe { row.superview() };
    let Some(table) = table.and_then(|v| v.downcast::<AluTableView>().ok()) else {
        return;
    };
    if table.ivars().hosts.borrow().is_empty() {
        return;
    }
    let id = row
        .subviews()
        .iter()
        .find_map(|v| v.downcast_ref::<AluCellView>().and_then(|c| c.shows().0));
    let hosts: Vec<Retained<NSView>> = {
        let hosts = table.ivars().hosts.borrow();
        let of_row = hosts.iter().filter(|(key, _)| Some(key.row) == id);
        of_row.map(|(_, h)| h.clone().into_super()).collect()
    };
    for host in hosts {
        labels(&host, &mut |field| follow(&table, row, field));
    }
}

/// The core gave `field` a colour: if it is hosted in a row drawn grey, it
/// may need the other one.
pub(in super::super) fn colored(field: &NSTextField) {
    // SAFETY: plain getters on live views.
    let mut at: Option<Retained<NSView>> = unsafe { field.superview() };
    let mut below: Option<Retained<NSView>> = None;
    while let Some(view) = at {
        if view.downcast_ref::<HostLayer>().is_some() {
            // SAFETY: as above.
            let table = unsafe { view.superview() };
            let table = table.and_then(|v| v.downcast::<AluTableView>().ok());
            if let Some((table, host)) = table.zip(below) {
                if let Some(row) = super::row_view_of_host(&table, &host) {
                    follow(&table, &row, field);
                }
            }
            return;
        }
        // SAFETY: as above.
        at = unsafe { view.superview() };
        below = Some(view);
    }
}

fn labels(view: &NSView, f: &mut dyn FnMut(&NSTextField)) {
    match view.downcast_ref::<NSTextField>() {
        Some(field) if !field.isEditable() => f(field),
        Some(_) => {}
        None => view.subviews().iter().for_each(|v| labels(&v, f)),
    }
}

fn follow(table: &AluTableView, row: &AluRowView, field: &NSTextField) {
    let (look, recolored) = (&table.ivars().look, &table.ivars().recolored);
    let known = {
        let mut all = recolored.borrow_mut();
        // Labels unmounted since.
        all.retain(|r| r.field.window().is_some());
        let known = all.iter().position(|r| std::ptr::eq(&*r.field, field));
        known.map(|i| all.swap_remove(i))
    };
    // Its row no longer selected, the core gives it another colour.
    let (Some(look), true) = (look.borrow().clone(), row.isSelected()) else {
        return;
    };
    let Some(now) = field.textColor() else { return };
    if row.isEmphasized() {
        if let Some(r) = known.filter(|r| r.drawn == now) {
            field.setTextColor(Some(&r.given));
        }
        return;
    }
    let (accent, grey) = (look.selected, look.selected_unfocused);
    let pairs = [(accent.detail, grey.detail), (accent.title, grey.title)];
    let grey = pairs
        .iter()
        .find(|(accent, _)| ns_color(*accent) == now)
        .map(|(_, grey)| ns_color(*grey));
    match (grey, known) {
        (Some(drawn), _) => {
            field.setTextColor(Some(&drawn));
            recolored.borrow_mut().push(Recolored {
                field: field.retain(),
                given: now,
                drawn,
            });
        }
        // Grey already.
        (None, Some(r)) if r.drawn == now => recolored.borrow_mut().push(r),
        _ => {}
    }
}

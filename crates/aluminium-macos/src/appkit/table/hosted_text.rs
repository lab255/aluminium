//! The colour of text hosted in a selected row while its table draws the
//! selection grey for a reason the core does not hear of.
//!
//! The core colours a hosted label for the fill of its row: white on the
//! accent while the table has the focus. AppKit also draws the selection
//! grey while the window is not the key one, which moves no focus
//! (`focus.rs`), and white on that grey is unreadable. So in a row drawn
//! grey, a label the kit draws as one of the row's own texts
//! (`UiCore::row_text`) takes that text's colour for the grey fill, and gets
//! its own back with the accent. A label of the app's keeps its colour.

use objc2::rc::{Retained, Weak};
use objc2::DefinedClass;
use objc2_app_kit::{NSColor, NSTextField, NSView};

use aluminium_core::protocol::WidgetId;
use aluminium_core::rows::RowText;

use super::super::color::ns_color;
use super::view::{AluCellView, AluRowView, AluTableView, HostLayer};

/// A label drawn in another colour than the core gave it, and that one.
pub(super) struct Recolored {
    field: Weak<NSTextField>,
    given: Retained<NSColor>,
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

/// The core gave `field` a colour, its own from now on: if it is hosted in a
/// row drawn grey, it may need the other one.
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
                take(&table, field);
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

/// The colour the core gave `field`, if it is drawn in another.
fn take(table: &AluTableView, field: &NSTextField) -> Option<Retained<NSColor>> {
    let mut all = table.ivars().recolored.borrow_mut();
    // Labels gone since. One that is only out of the window comes back.
    all.retain(|r| r.field.load().is_some());
    let is = |r: &Recolored| r.field.load().is_some_and(|f| std::ptr::eq(&*f, field));
    let at = all.iter().position(is)?;
    Some(all.swap_remove(at).given)
}

fn follow(table: &AluTableView, row: &AluRowView, field: &NSTextField) {
    let own = take(table, field);
    let grey = (row.isSelected() && !row.isEmphasized())
        .then(|| grey_of(table, field))
        .flatten();
    let Some(grey) = grey else {
        if let Some(own) = own {
            field.setTextColor(Some(&own));
        }
        return;
    };
    let given = own.or_else(|| field.textColor());
    let given = given.unwrap_or_else(NSColor::labelColor);
    field.setTextColor(Some(&grey));
    let field = Weak::new(field);
    let recolored = Recolored { field, given };
    table.ivars().recolored.borrow_mut().push(recolored);
}

/// The colour on the grey selection of a `field` that is one of its row's
/// own texts.
fn grey_of(table: &AluTableView, field: &NSTextField) -> Option<Retained<NSColor>> {
    // A label's tag is its widget (`text::create_label`).
    let id = WidgetId(u64::try_from(field.tag()).ok()?);
    let text = table.ivars().shared.upgrade()?.core.row_text(id)?;
    let look = table.ivars().look.borrow().clone()?;
    match text {
        RowText::Title => Some(ns_color(look.selected_unfocused.title)),
        RowText::Detail => Some(ns_color(look.selected_unfocused.detail)),
        _ => None,
    }
}

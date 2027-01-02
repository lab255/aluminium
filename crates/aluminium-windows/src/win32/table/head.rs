//! The keyboard in the header of a drawn table: a stop of its own before the rows, where
//! there is an order to ask for (`docs/design/WAVE6.md`, 3.5). Left and Right go from
//! title to title, and Space or Return click one. Tab goes on to the rows. The focus is
//! the table's all the while.

use std::rc::Rc;

use aluminium_core::protocol::{ColumnId, Event, Key, Modifiers, WidgetId};

use super::input::{self, Scroll};
use super::{invalidate_header, read, table_of, uia, with, Table};
use crate::table_rules::{first_title, header_takes_keys, title_shown_at};
use crate::win32::Win32Content;

use windows::Win32::Foundation::HWND;

/// The title of `t` that the keys go to while the table has the focus.
pub(super) fn title(t: &Table) -> Option<usize> {
    let column = t.on_title?;
    // The app may have taken it away.
    header_takes_keys(&t.state).then(|| {
        let at = t.state.column_at(column);
        at.unwrap_or_else(|| first_title(&t.state))
    })
}

fn column(t: &Table, index: usize) -> Option<ColumnId> {
    Some(t.state.model.as_ref()?.columns.get(index)?.id)
}

/// The keys go to title `to`, which shows then, or to the rows.
pub(super) fn go(shared: &Rc<Win32Content>, id: WidgetId, to: Option<usize>) {
    let told = with(shared, id, |t| {
        t.on_title = to.and_then(|to| column(t, to));
        t.cues = true;
        t.state.dirty = true;
        t.focused
    });
    if let Some(to) = to {
        let sideways = read(shared, id, |t| title_shown_at(&t.state, to));
        if let Some(sideways) = sideways {
            input::scroll(shared, id, Scroll::Sideways(sideways));
        }
    }
    invalidate_header(shared, id);
    if told == Some(true) {
        uia::focus_moved(shared, id);
    }
}

/// The keys go to the rows, if they went to the header.
pub(super) fn leave(shared: &Rc<Win32Content>, id: WidgetId) {
    if read(shared, id, title).flatten().is_some() {
        go(shared, id, None);
    }
}

/// The title that the keyboard begins with, if the header takes it.
fn first(shared: &Win32Content, id: WidgetId) -> Option<usize> {
    read(shared, id, |t| {
        header_takes_keys(&t.state).then(|| first_title(&t.state))
    })
    .flatten()
}

/// Tab is about to bring the focus to window `hwnd`, which may be a table's: to its
/// header first, or `backwards` to its rows.
pub(in super::super) fn entering(shared: &Rc<Win32Content>, hwnd: HWND, backwards: bool) {
    if let Some(id) = table_of(shared, hwnd) {
        let to = first(shared, id).filter(|_| !backwards);
        go(shared, id, to);
    }
}

/// Tab goes from the header to the rows, or `backwards` from them to it, in the table
/// whose window `focus` is. `false`: it leaves the table, or this is none.
pub(in super::super) fn steps(shared: &Rc<Win32Content>, focus: HWND, backwards: bool) -> bool {
    let Some(id) = table_of(shared, focus) else {
        return false;
    };
    let on_title = read(shared, id, title).flatten().is_some();
    let to = first(shared, id).filter(|_| backwards);
    // From the rows on, and from the header back, it leaves.
    let stays = on_title != backwards && (on_title || to.is_some());
    if stays {
        go(shared, id, to);
    }
    stays
}

/// A key, if the header has the keyboard: whether it is used. `None`: it is the rows'.
pub(super) fn key(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    key: Key,
    modifiers: Modifiers,
) -> Option<bool> {
    let (at, last, sorts) = read(shared, id, |t| {
        let at = title(t)?;
        let columns = &t.state.model.as_ref()?.columns;
        let sorts = columns.get(at).filter(|c| c.sortable).map(|c| c.id);
        Some((at, columns.len().saturating_sub(1), sorts))
    })
    .flatten()?;
    if !modifiers.is_empty() {
        return Some(false);
    }
    match (key, sorts) {
        (Key::ArrowLeft, _) => go(shared, id, Some(at.saturating_sub(1))),
        (Key::ArrowRight, _) => go(shared, id, Some((at + 1).min(last))),
        (Key::Space | Key::Enter, Some(column)) => {
            let event = Event::SortRequested { id, column };
            shared.shell.deliver_now(event);
            invalidate_header(shared, id);
        }
        _ => return Some(false),
    }
    Some(true)
}

//! Modality for alerts and file panels.
//!
//! GTK confines a modal window's grab to its window group, and every window
//! starts in the application's default group: a modal dialog there blocks
//! every window in it.
//!
//! * **Sheets.** A window with sheets up moves into a group of its own,
//!   with its sheet dialogs, so they block only that window. Its sheets
//!   share the one group for as long as any is up: the window rejoins the
//!   default group when the last ends, never while another still blocks it.
//! * **App-modal over sheets.** A window in a sheet group is outside an
//!   app-modal dialog's grab. While any app-modal dialog is up, every
//!   sheet group's windows (owners and sheets) are made insensitive, so an
//!   app-modal dialog blocks the whole application, sheets included.
//!   Each window's sensitivity before it was blocked is kept and given
//!   back when the block ends: a window the app (or another block) had
//!   already made insensitive stays insensitive.
//! * **In-window dialogs.** libadwaita's dialogs are drawn inside their
//!   window, which they block themselves, and take no grab: an app-modal
//!   one makes every other window insensitive the same way (its own
//!   window is left alone; it would make the dialog insensitive too).
//!
//! All of this stops the pointer and the keyboard. What assistive
//! technology does reaches a control directly: see `refuse`, which asks
//! [`Sheets::blocks`].

use super::Shared;
use gtk4::prelude::*;

/// Every window's sheet group, and what app-modal dialogs block.
#[derive(Default)]
pub(crate) struct Sheets {
    groups: Vec<SheetGroup>,
    /// App-modal dialogs up.
    app_modal: usize,
    /// The windows showing an app-modal in-window dialog, once per dialog.
    in_window: Vec<gtk4::Window>,
    /// The windows showing an in-window dialog that blocks only them, once
    /// per dialog.
    inside: Vec<gtk4::Window>,
    /// The windows blocked for them, each with its sensitivity before the
    /// block, which is what unblocking gives back.
    blocked: Vec<(gtk4::Window, bool)>,
}

/// A window with sheets up, its group and the sheets' dialog windows.
struct SheetGroup {
    owner: gtk4::Window,
    group: gtk4::WindowGroup,
    /// Sheets up on `owner`.
    sheets: usize,
    panels: Vec<gtk4::Window>,
}

impl Sheets {
    /// Whether a dialog blocks `window`, or the whole app.
    pub(crate) fn blocks(&self, window: Option<&gtk4::Window>) -> bool {
        let sheet = |g: &SheetGroup| Some(&g.owner) == window;
        self.app_modal > 0
            || !self.in_window.is_empty()
            || self.groups.iter().any(sheet)
            || self.inside.iter().any(|owner| Some(owner) == window)
    }

    /// Whether a dialog blocks anything.
    pub(crate) fn any(&self) -> bool {
        self.blocks(None) || !self.groups.is_empty() || !self.inside.is_empty()
    }
}

/// Whether `window` is in `group` now (a destroyed window has left it).
fn member(group: &gtk4::WindowGroup, window: &gtk4::Window) -> bool {
    window.has_group() && &window.group() == group
}

/// A sheet goes up on `owner`: it moves into its sheet group (made with the
/// first sheet). Pair with [`end`].
pub(crate) fn begin(shared: &Shared, owner: &gtk4::Window) {
    {
        let mut sheets = shared.sheets.borrow_mut();
        match sheets.groups.iter_mut().find(|g| &g.owner == owner) {
            Some(group) => group.sheets += 1,
            None => {
                let group = gtk4::WindowGroup::new();
                group.add_window(owner);
                sheets.groups.push(SheetGroup {
                    owner: owner.clone(),
                    group,
                    sheets: 1,
                    panels: Vec::new(),
                });
            }
        }
    }
    sync(shared);
}

/// A sheet's dialog window: it joins its owner's group, so its grab
/// blocks the owner.
pub(crate) fn add_panel(shared: &Shared, owner: &gtk4::Window, panel: &gtk4::Window) {
    {
        let mut sheets = shared.sheets.borrow_mut();
        let Some(group) = sheets.groups.iter_mut().find(|g| &g.owner == owner) else {
            return;
        };
        // GTK puts a dialog in its transient parent's group itself (and
        // takes it out when it goes); only a dialog it left out is added.
        if !member(&group.group, panel) {
            group.group.add_window(panel);
        }
        group.panels.push(panel.clone());
    }
    sync(shared);
}

/// A sheet on `owner` ended: the owner leaves the group when it was the
/// last sheet up, never before.
pub(crate) fn end(shared: &Shared, owner: &gtk4::Window, panels: &[gtk4::Window]) {
    {
        let mut sheets = shared.sheets.borrow_mut();
        let Some(index) = sheets.groups.iter().position(|g| &g.owner == owner) else {
            return;
        };
        // A dialog leaves the group as GTK put it there: when it stops
        // being transient for the owner (it is destroyed, or taken down).
        // Removing it here would make GTK remove it again then.
        let group = &mut sheets.groups[index];
        group.panels.retain(|p| !panels.contains(p));
        group.sheets -= 1;
        if group.sheets == 0 {
            let group = sheets.groups.remove(index);
            if member(&group.group, &group.owner) {
                group.group.remove_window(&group.owner);
            }
        }
    }
    sync(shared);
}

/// An app-modal dialog goes up. Pair with [`end_modal`].
pub(crate) fn begin_modal(shared: &Shared) {
    shared.sheets.borrow_mut().app_modal += 1;
    sync(shared);
}

/// An app-modal dialog ended.
pub(crate) fn end_modal(shared: &Shared) {
    {
        let mut sheets = shared.sheets.borrow_mut();
        sheets.app_modal = sheets.app_modal.saturating_sub(1);
    }
    sync(shared);
}

/// An app-modal dialog drawn inside `owner` goes up. Pair with
/// [`end_modal_in`].
#[cfg(feature = "libadwaita")]
pub(crate) fn begin_modal_in(shared: &Shared, owner: &gtk4::Window) {
    shared.sheets.borrow_mut().in_window.push(owner.clone());
    sync(shared);
}

/// An app-modal dialog drawn inside `owner` ended.
#[cfg(feature = "libadwaita")]
pub(crate) fn end_modal_in(shared: &Shared, owner: &gtk4::Window) {
    {
        let mut sheets = shared.sheets.borrow_mut();
        if let Some(index) = sheets.in_window.iter().position(|w| w == owner) {
            sheets.in_window.remove(index);
        }
    }
    sync(shared);
}

/// A dialog drawn inside `owner`, which it blocks, goes up. Pair with
/// [`end_in`].
#[cfg(feature = "libadwaita")]
pub(crate) fn begin_in(shared: &Shared, owner: &gtk4::Window) {
    shared.sheets.borrow_mut().inside.push(owner.clone());
    sync(shared);
}

/// A dialog drawn inside `owner` ended.
#[cfg(feature = "libadwaita")]
pub(crate) fn end_in(shared: &Shared, owner: &gtk4::Window) {
    {
        let mut sheets = shared.sheets.borrow_mut();
        if let Some(index) = sheets.inside.iter().position(|w| w == owner) {
            sheets.inside.remove(index);
        }
    }
    sync(shared);
}

/// Windows were presented: an app-modal dialog drawn inside a window
/// blocks those too (a timer or a worker may open one while it is up).
pub(crate) fn windows_presented(shared: &Shared) {
    sync(shared);
}

/// Make exactly the sheet groups' windows insensitive while an app-modal
/// dialog is up (and, while an in-window one is, every other window), and
/// give back what it no longer blocks.
fn sync(shared: &Shared) {
    let (unblock, block) = {
        let mut sheets = shared.sheets.borrow_mut();
        let mut wanted: Vec<gtk4::Window> = if sheets.app_modal > 0 || !sheets.in_window.is_empty()
        {
            sheets
                .groups
                .iter()
                .flat_map(|g| g.panels.iter().chain([&g.owner]).cloned())
                .collect()
        } else {
            Vec::new()
        };
        if !sheets.in_window.is_empty() {
            let others = gtk4::Window::list_toplevels()
                .into_iter()
                .filter_map(|w| w.downcast::<gtk4::Window>().ok())
                .filter(|w| w.is_visible() && !wanted.contains(w));
            wanted.extend(others.collect::<Vec<_>>());
            wanted.retain(|w| !sheets.in_window.contains(w));
        }
        let (kept, unblock): (Vec<_>, Vec<_>) = std::mem::take(&mut sheets.blocked)
            .into_iter()
            .partition(|(w, _)| wanted.contains(w));
        let block: Vec<gtk4::Window> = wanted
            .into_iter()
            .filter(|w| !kept.iter().any(|(k, _)| k == w))
            .collect();
        sheets.blocked = kept;
        // The sensitivity each newly blocked window had, read before any is
        // changed.
        sheets
            .blocked
            .extend(block.iter().map(|w| (w.clone(), w.is_sensitive())));
        (unblock, block)
    };
    for (window, was_sensitive) in unblock {
        window.set_sensitive(was_sensitive);
    }
    for window in block {
        window.set_sensitive(false);
    }
    super::refuse::sync(shared);
}

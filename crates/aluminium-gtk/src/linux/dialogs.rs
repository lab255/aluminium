//! Native file panels: `GtkFileDialog` (GTK 4.10), which uses the desktop's
//! file chooser portal when there is one and GTK's own chooser otherwise.
//!
//! An open panel honours `multiple` (`open_multiple`) and `directories`
//! (`select_folder`, `select_multiple_folders`; the extension filter is
//! ignored then); a save panel ignores both. Every panel is modal and
//! transient for its window: a `Modal` panel blocks every window, sheets
//! included; a `Sheet` blocks only its window, until every sheet on it has
//! ended (see `sheets`; a portal chooser is another process, which the
//! portal parents). A panel completes with `FileDialogFinished`: every
//! chosen path, or none for a cancel.

use super::{dispatch, Shared};
use aluminium_core::protocol::{
    DialogPresentation, Event, FileDialogKind, FileDialogOptions, FileDialogResult, WindowId,
};
use gtk4::gio;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// A panel on screen: the window it belongs to and the handle that takes
/// it down.
pub(super) struct PendingDialog {
    pub window: WindowId,
    pub cancellable: gio::Cancellable,
}

/// A `ShowFileDialog` waiting for its batch to finish applying.
pub(super) struct DialogRequest {
    pub id: u64,
    pub window: WindowId,
    pub kind: FileDialogKind,
    pub options: FileDialogOptions,
}

/// Present one panel. Its single `FileDialogFinished` arrives later from
/// the main loop; cancellation, a closed parent window and any portal error
/// all complete with `path: None`.
pub(super) fn present(shared: &Rc<Shared>, request: DialogRequest) {
    let DialogRequest {
        id,
        window,
        kind,
        options,
    } = request;
    let parent = shared
        .state
        .borrow()
        .windows
        .get(&window)
        .map(|entry| entry.window.clone());
    let Some(parent) = parent else {
        // The window closed before its batch finished: nothing to attach
        // the panel to. Completing as cancelled keeps "exactly one event".
        dispatch(
            shared,
            Event::FileDialogFinished(FileDialogResult::cancelled(id)),
        );
        return;
    };

    let multiple = options.multiple && kind == FileDialogKind::Open;
    let scripted = shared
        .dialog_script
        .borrow_mut()
        .as_mut()
        .map(|script| script.pop_front().flatten());
    if let Some(response) = scripted {
        respond_later(shared, id, window, response, multiple);
        return;
    }

    let dialog = gtk4::FileDialog::new();
    dialog.set_modal(true);
    if !options.title.is_empty() {
        dialog.set_title(&options.title);
    }
    let extensions: Vec<&str> = options
        .allowed_extensions
        .iter()
        .map(|ext| ext.trim_start_matches('.'))
        .filter(|ext| !ext.is_empty())
        .collect();
    if !extensions.is_empty() && !(options.directories && kind == FileDialogKind::Open) {
        let filter = gtk4::FileFilter::new();
        for ext in &extensions {
            filter.add_suffix(ext);
        }
        filter.set_name(Some(
            &extensions
                .iter()
                .map(|ext| format!("*.{ext}"))
                .collect::<Vec<_>>()
                .join(", "),
        ));
        let filters = gio::ListStore::new::<gtk4::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        dialog.set_default_filter(Some(&filter));
    }

    // A sheet blocks only its window; a `Modal` panel, every window.
    let sheet = (options.presentation == DialogPresentation::Sheet)
        .then(|| parent.clone().upcast::<gtk4::Window>());
    match &sheet {
        Some(owner) => super::sheets::begin(shared, owner),
        None => super::sheets::begin_modal(shared),
    }
    // GTK's own chooser's windows, once it made them.
    let panels: Rc<RefCell<Vec<gtk4::Window>>> = Rc::default();
    let end_modality = {
        let sheet = sheet.clone();
        let panels = panels.clone();
        move |shared: &Shared| match &sheet {
            Some(owner) => super::sheets::end(shared, owner, &panels.borrow()),
            None => super::sheets::end_modal(shared),
        }
    };
    let before: Vec<gtk4::Window> = toplevels();
    let cancellable = gio::Cancellable::new();
    shared.state.borrow_mut().dialogs.insert(
        id,
        PendingDialog {
            window,
            cancellable: cancellable.clone(),
        },
    );
    let weak = Rc::downgrade(shared);
    let ending = end_modality.clone();
    let complete = move |paths: Vec<std::path::PathBuf>| {
        let Some(shared) = weak.upgrade() else {
            return;
        };
        ending(&shared);
        if shared.state.borrow_mut().dialogs.remove(&id).is_none() {
            // Already completed: its window closed, or the backend shut
            // down, and the panel was cancelled and completed then.
            super::alerts::pump_all(&shared);
            return;
        }
        dispatch(
            &shared,
            Event::FileDialogFinished(FileDialogResult::new(id, paths)),
        );
        // `NonBlocking` alerts waited for it.
        super::alerts::pump_all(&shared);
    };
    let one = |result: Result<gio::File, gtk4::glib::Error>| {
        result
            .ok()
            .and_then(|file| file.path())
            .into_iter()
            .collect::<Vec<_>>()
    };
    let many = |result: Result<gio::ListModel, gtk4::glib::Error>| {
        result
            .ok()
            .map(|files| {
                (0..files.n_items())
                    .filter_map(|i| files.item(i)?.downcast::<gio::File>().ok()?.path())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    match kind {
        FileDialogKind::Save => {
            if let Some(name) = &options.default_filename {
                dialog.set_initial_name(Some(name));
            }
            dialog.save(Some(&parent), Some(&cancellable), move |r| complete(one(r)));
        }
        FileDialogKind::Open => match (options.directories, options.multiple) {
            (true, true) => {
                dialog.select_multiple_folders(Some(&parent), Some(&cancellable), move |r| {
                    complete(many(r))
                })
            }
            (true, false) => {
                dialog.select_folder(Some(&parent), Some(&cancellable), move |r| complete(one(r)))
            }
            (false, true) => dialog.open_multiple(Some(&parent), Some(&cancellable), move |r| {
                complete(many(r))
            }),
            (false, false) => {
                dialog.open(Some(&parent), Some(&cancellable), move |r| complete(one(r)))
            }
        },
        other => {
            end_modality(shared);
            // A panel kind this backend does not know: complete it as
            // cancelled rather than guess.
            aluminium_core::unhandled!("gtk", "FileDialogKind", &other);
            shared.state.borrow_mut().dialogs.remove(&id);
            dispatch(
                shared,
                Event::FileDialogFinished(FileDialogResult::cancelled(id)),
            );
        }
    }
    // GTK's own chooser (no portal) is a window of this process.
    if let Some(owner) = &sheet {
        for panel in toplevels().into_iter().filter(|w| !before.contains(w)) {
            super::sheets::add_panel(shared, owner, &panel);
            panels.borrow_mut().push(panel);
        }
    }
}

/// Every toplevel GTK window.
fn toplevels() -> Vec<gtk4::Window> {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .collect()
}

/// Take down the panels belonging to `window` (closing) and return their
/// ids. Each still owes the core its single completion: the caller sends
/// a cancelled `FileDialogFinished` once the batch is applied. GTK's
/// own completion for a cancelled panel arrives later and is ignored,
/// because the entry is gone.
pub(super) fn cancel_for_window(shared: &Shared, window: WindowId) -> Vec<u64> {
    let cancelled: Vec<(u64, gio::Cancellable)> = {
        let mut state = shared.state.borrow_mut();
        let ids: Vec<u64> = state
            .dialogs
            .iter()
            .filter(|(_, dialog)| dialog.window == window)
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .filter_map(|id| Some((id, state.dialogs.remove(&id)?.cancellable)))
            .collect()
    };
    let mut ids = Vec::with_capacity(cancelled.len());
    for (id, cancellable) in cancelled {
        cancellable.cancel();
        ids.push(id);
    }
    ids.sort_unstable();
    ids
}

/// Under the test driver's script: complete panel `id` from the main loop,
/// as a real panel would, with the scripted response (`None`, or no armed
/// response, cancels). Closing its window first cancels it as usual.
fn respond_later(
    shared: &Rc<Shared>,
    id: u64,
    window: WindowId,
    response: Option<Vec<std::path::PathBuf>>,
    multiple: bool,
) {
    let cancellable = gio::Cancellable::new();
    shared.state.borrow_mut().dialogs.insert(
        id,
        PendingDialog {
            window,
            cancellable: cancellable.clone(),
        },
    );
    let weak = Rc::downgrade(shared);
    gtk4::glib::idle_add_local_once(move || {
        let Some(shared) = weak.upgrade() else {
            return;
        };
        if shared.state.borrow_mut().dialogs.remove(&id).is_none() {
            return;
        }
        // At most one path unless the panel allows several.
        let mut paths = if cancellable.is_cancelled() {
            Vec::new()
        } else {
            response.unwrap_or_default()
        };
        if !multiple {
            paths.truncate(1);
        }
        dispatch(
            &shared,
            Event::FileDialogFinished(FileDialogResult::new(id, paths)),
        );
    });
}

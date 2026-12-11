//! Native file panels: `GtkFileDialog` (GTK 4.10), which uses the desktop's
//! file chooser portal when there is one and GTK's own chooser otherwise.

use super::{dispatch, Shared};
use aluminium_core::protocol::{Event, FileDialogKind, FileDialogOptions, WindowId};
use gtk4::gio;
use gtk4::prelude::*;
use std::rc::Rc;

/// A `ShowFileDialog` waiting for its batch to finish applying.
pub(super) struct DialogRequest {
    pub id: u64,
    pub window: WindowId,
    pub kind: FileDialogKind,
    pub options: FileDialogOptions,
}

/// Present one panel. Its single `FileDialogCompleted` arrives later from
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
        dispatch(shared, Event::FileDialogCompleted { id, path: None });
        return;
    };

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
    if !extensions.is_empty() {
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

    let cancellable = gio::Cancellable::new();
    shared
        .state
        .borrow_mut()
        .dialogs
        .insert(id, cancellable.clone());
    let weak = Rc::downgrade(shared);
    let complete = move |result: Result<gio::File, gtk4::glib::Error>| {
        let Some(shared) = weak.upgrade() else {
            return;
        };
        if shared.state.borrow_mut().dialogs.remove(&id).is_none() {
            // Already completed (the backend shut down meanwhile).
            return;
        }
        let path = result.ok().and_then(|file| file.path());
        dispatch(&shared, Event::FileDialogCompleted { id, path });
    };
    match kind {
        FileDialogKind::Save => {
            if let Some(name) = &options.default_filename {
                dialog.set_initial_name(Some(name));
            }
            dialog.save(Some(&parent), Some(&cancellable), complete);
        }
        FileDialogKind::Open => dialog.open(Some(&parent), Some(&cancellable), complete),
        other => {
            // A panel kind this backend does not know: complete it as
            // cancelled rather than guess.
            aluminium_core::unhandled!("gtk", "FileDialogKind", &other);
            shared.state.borrow_mut().dialogs.remove(&id);
            dispatch(shared, Event::FileDialogCompleted { id, path: None });
        }
    }
}

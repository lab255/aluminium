//! `SetClipboardText` on `GdkClipboard` and `OpenUrl` through
//! `GtkUriLauncher` (the OpenURI portal inside a sandbox, `gio`'s default
//! handler outside one).
//!
//! **The boundary.** Under [`GtkTestDriver`](super::GtkTestDriver) both are
//! stubbed where they leave the process: clipboard text is kept in the
//! driver's own slot (a test never replaces the user's clipboard) and URLs
//! are recorded, never opened. The production paths differ from the
//! driver's only in that last call: [`write_clipboard`] and [`launch`].

use super::Shared;
use gtk4::gdk;
use gtk4::prelude::*;

/// Where clipboard writes and opened URLs go.
#[derive(Default)]
pub(crate) struct Services {
    /// `Some` under the test driver: nothing leaves the process.
    pub(crate) stub: Option<Stub>,
    /// Under the test driver (kept when a test asks for the real
    /// services): web views log what their pages receive.
    pub(crate) under_test: bool,
}

/// What the test driver keeps instead of the system's clipboard and
/// browser.
#[derive(Default)]
pub(crate) struct Stub {
    pub(crate) clipboard: Option<String>,
    pub(crate) opened: Vec<String>,
}

/// `Mutation::SetClipboardText`.
pub(super) fn set_clipboard_text(shared: &Shared, text: String) {
    if let Some(stub) = shared.services.borrow_mut().stub.as_mut() {
        stub.clipboard = Some(text);
        return;
    }
    match gdk::Display::default() {
        Some(display) => write_clipboard(&display, &text),
        None => eprintln!("aluminium-gtk: SetClipboardText with no display; nothing copied"),
    }
}

/// Replace `display`'s clipboard contents with `text`. GDK owns the
/// selection for as long as the process runs (X11) or until another client
/// takes it (Wayland), as every GTK app's copy does.
pub(crate) fn write_clipboard(display: &gdk::Display, text: &str) {
    display.clipboard().set_text(text);
}

/// `Mutation::OpenUrl`.
pub(super) fn open_url(shared: &Shared, url: String) {
    if let Some(stub) = shared.services.borrow_mut().stub.as_mut() {
        stub.opened.push(url);
        return;
    }
    // The active window, if any, parents the portal's app chooser.
    let parent = shared
        .state
        .borrow()
        .windows
        .values()
        .find(|w| w.window.is_active())
        .map(|w| w.window.clone());
    launch(&url, parent.as_ref());
}

/// Open `url` with the user's handler for its scheme. Nothing is reported
/// back to the core; a failure (no handler, a refused portal request) is
/// logged.
pub(crate) fn launch(url: &str, parent: Option<&gtk4::ApplicationWindow>) {
    let shown = url.to_owned();
    gtk4::UriLauncher::new(url).launch(parent, None::<&gtk4::gio::Cancellable>, move |result| {
        if let Err(error) = result {
            eprintln!("aluminium-gtk: could not open {shown:?}: {error}");
        }
    });
}

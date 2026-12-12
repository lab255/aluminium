//! Native open and save panels.

use std::path::PathBuf;
use std::ptr::NonNull;

use aluminium_core::protocol::{FileDialogKind, FileDialogOptions, WindowId};
use block2::StackBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSModalPanelRunLoopMode, NSModalResponseOK, NSOpenPanel, NSSavePanel,
};
use objc2_foundation::{NSArray, NSRunLoop, NSString, NSTimer};

use super::app::Shared;

impl Shared {
    pub(super) fn show_file_dialog(
        &self,
        window: WindowId,
        kind: FileDialogKind,
        options: FileDialogOptions,
    ) -> Option<PathBuf> {
        let (mtm, armed) = {
            let mut st = self.state.borrow_mut();
            if !st.windows.contains_key(&window) {
                return None;
            }
            // The test driver answers every panel; one it has no answer
            // for is cancelled rather than left to block the test.
            let armed = st.file_dialog_responses.as_mut().map(|responses| {
                responses.pop_front().unwrap_or_else(|| {
                    if cfg!(debug_assertions) {
                        eprintln!(
                            "aluminium-macos test driver: a file panel opened with no \
                                 response armed (respond_to_next_file_dialog); cancelling it"
                        );
                    }
                    None
                })
            });
            (st.mtm, armed)
        };
        match kind {
            FileDialogKind::Open => {
                let panel = NSOpenPanel::openPanel(mtm);
                configure_file_panel(&panel, &options);
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(false);
                panel.setAllowsMultipleSelection(false);
                modal_panel_path(&panel, armed)
            }
            FileDialogKind::Save => {
                let panel = NSSavePanel::savePanel(mtm);
                configure_file_panel(&panel, &options);
                if let Some(filename) = options.default_filename.as_deref() {
                    panel.setNameFieldStringValue(&NSString::from_str(filename));
                }
                modal_panel_path(&panel, armed)
            }
            other => {
                aluminium_core::unhandled!("appkit", "FileDialogKind", &other);
                None
            }
        }
    }
}

#[allow(deprecated)]
fn configure_file_panel(panel: &NSSavePanel, options: &FileDialogOptions) {
    if !options.title.is_empty() {
        panel.setTitle(Some(&NSString::from_str(&options.title)));
    }
    if !options.allowed_extensions.is_empty() {
        let extensions: Vec<Retained<NSString>> = options
            .allowed_extensions
            .iter()
            .map(|extension| NSString::from_str(extension.trim_start_matches('.')))
            .collect();
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&extensions)));
    }
}

/// Run the panel modally and read the chosen path. With an `armed`
/// response (the test driver's), a timer answers the panel from inside its
/// modal session: `cancel:` for `None`, as the Cancel button does; for
/// `Some(paths)`, the modal session ends with OK and the first path is the
/// result, since a panel's selection cannot be set programmatically.
fn modal_panel_path(panel: &NSSavePanel, armed: Option<Option<Vec<PathBuf>>>) -> Option<PathBuf> {
    let answer = armed
        .as_ref()
        .map(|response| answer_modal_panel(response.is_some()));
    let response = panel.runModal();
    if let Some(timer) = answer {
        timer.invalidate();
    }
    if response != NSModalResponseOK {
        return None;
    }
    if let Some(Some(paths)) = armed {
        return paths.into_iter().next();
    }
    panel
        .URL()
        .and_then(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
}

/// A timer in the modal panel run-loop mode, so it fires inside
/// `runModal`, that answers the modal panel once it is up: with OK
/// (`stopModalWithCode:`) or Cancel (the panel's `cancel:` action). It
/// repeats until the panel is up; the caller invalidates it afterwards.
fn answer_modal_panel(ok: bool) -> Retained<NSTimer> {
    let answer = StackBlock::new(move |timer: NonNull<NSTimer>| {
        let mtm = MainThreadMarker::new().expect("timers fire on the main thread");
        let app = NSApplication::sharedApplication(mtm);
        let Some(panel) = app.modalWindow() else {
            return;
        };
        // SAFETY: the timer is alive while its block runs.
        unsafe { timer.as_ref() }.invalidate();
        if ok {
            app.stopModalWithCode(NSModalResponseOK);
        } else {
            // SAFETY: NSSavePanel (and NSOpenPanel) implement `cancel:`,
            // the action of their Cancel button.
            unsafe {
                let _: () = msg_send![&*panel, cancel: Option::<&AnyObject>::None];
            }
        }
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &answer) };
    // SAFETY: the mode is an immutable NSString constant exported by
    // AppKit, and the timer is valid.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSModalPanelRunLoopMode) };
    timer
}

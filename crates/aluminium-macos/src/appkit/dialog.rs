//! Native open and save panels.

use std::path::PathBuf;

use aluminium_core::protocol::{FileDialogKind, FileDialogOptions, WindowId};
use objc2::rc::Retained;
use objc2_app_kit::{NSModalResponseOK, NSOpenPanel, NSSavePanel};
use objc2_foundation::{NSArray, NSString};

use super::app::Shared;

impl Shared {
    pub(super) fn show_file_dialog(
        &self,
        window: WindowId,
        kind: FileDialogKind,
        options: FileDialogOptions,
    ) -> Option<PathBuf> {
        let mtm = {
            let st = self.state.borrow();
            if !st.windows.contains_key(&window) {
                return None;
            }
            st.mtm
        };
        match kind {
            FileDialogKind::Open => {
                let panel = NSOpenPanel::openPanel(mtm);
                configure_file_panel(&panel, &options);
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(false);
                panel.setAllowsMultipleSelection(false);
                modal_panel_path(&panel)
            }
            FileDialogKind::Save => {
                let panel = NSSavePanel::savePanel(mtm);
                configure_file_panel(&panel, &options);
                if let Some(filename) = options.default_filename.as_deref() {
                    panel.setNameFieldStringValue(&NSString::from_str(filename));
                }
                modal_panel_path(&panel)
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

fn modal_panel_path(panel: &NSSavePanel) -> Option<PathBuf> {
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel
        .URL()
        .and_then(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
}

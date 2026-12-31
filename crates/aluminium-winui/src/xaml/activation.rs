//! Finding WinUI's classes with nothing installed or registered.
//!
//! Windows takes a class's file from the activation context: the program's
//! own manifest, or one made from a manifest file at run time. The second is
//! for a process whose program is not ours (Node, Bun).

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::ApplicationInstallationAndServicing::{
    ActivateActCtx, CreateActCtxW, DeactivateActCtx, ReleaseActCtx, ACTCTXW,
};
use windows::Win32::System::LibraryLoader::SetDllDirectoryW;

/// Where the runtime's files are, for its own code and for `loadFrom` in
/// the manifest that `winui-sdk stage` writes. Ends in a backslash.
const BASE: &str = "MICROSOFT_WINDOWSAPPRUNTIME_BASE_DIRECTORY";

/// The runtime in a folder, for as long as this lives, on the thread that
/// made it and those it starts.
#[derive(Debug)]
pub struct RuntimeFolder {
    folder: PathBuf,
    context: HANDLE,
    cookie: usize,
}

impl RuntimeFolder {
    /// Use the runtime in `folder`, which `winui-sdk stage` made.
    pub fn activate(folder: &Path) -> windows::core::Result<Self> {
        let folder = std::path::absolute(folder).map_err(|error| {
            let code = error.raw_os_error().unwrap_or(87); // a wrong parameter
            windows::core::Error::from_hresult(HRESULT::from_win32(code as u32))
        })?;
        let mut base = folder.clone().into_os_string();
        base.push("\\");
        std::env::set_var(BASE, base);
        // For what the runtime's files load by name.
        // SAFETY: the string outlives the call.
        unsafe { SetDllDirectoryW(&windows::core::HSTRING::from(folder.as_os_str()))? };
        let manifest: Vec<u16> = folder
            .join("runtime.manifest")
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let context = ACTCTXW {
            cbSize: size_of::<ACTCTXW>() as u32,
            lpSource: PCWSTR(manifest.as_ptr()),
            ..Default::default()
        };
        let mut cookie = 0;
        // SAFETY: the string outlives the call; the context is released
        // only after it was deactivated (`drop`).
        unsafe {
            let context = CreateActCtxW(&context)?;
            if let Err(error) = ActivateActCtx(Some(context), &mut cookie) {
                ReleaseActCtx(context);
                return Err(error);
            }
            Ok(Self {
                folder,
                context,
                cookie,
            })
        }
    }

    /// The file for `Runtime::of_thread`.
    pub fn resources(&self) -> PathBuf {
        self.folder.join("resources.pri")
    }
}

impl Drop for RuntimeFolder {
    fn drop(&mut self) {
        // SAFETY: activated by `activate`, on this thread (the handle keeps
        // the type off others).
        unsafe {
            let _ = DeactivateActCtx(0, self.cookie);
            ReleaseActCtx(self.context);
        }
    }
}

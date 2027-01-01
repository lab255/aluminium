//! WinUI in a process whose program is not ours: Node or Bun, which load this
//! as part of a library.
//!
//! The program's manifest names none of WinUI's classes, and its folder has
//! none of WinUI's files. So [`prepare`] makes an activation context from the
//! manifest in the runtime's folder, loads every DLL there by its full path
//! before anything asks for one by name, and says where `resources.pri` is.
//! No variable, search path or file of the process or of Windows changes.
//!
//! WinUI starts once in a process and stays up between its apps: [`prepare`]
//! before the first, [`run`] for each, [`end`] as the last thing the process
//! does. Left up, WinUI ends the process itself, with an exit code of its own.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use aluminium_core::runtime::UiCore;
use aluminium_core::{AluError, Backend, Capabilities};
use aluminium_windows::WindowsBackend;
use aluminium_winui_setup::{check_folder, Arch};

use crate::xaml::{activation::RuntimeFolder, app, host::Runtime};
use crate::WinUiBackend;

/// How long the end of WinUI may take. It is milliseconds.
const LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
enum State {
    #[default]
    None,
    /// Up, from this folder.
    Up(PathBuf),
    Ended,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::None) };
}

fn error(what: impl std::fmt::Display) -> AluError {
    AluError::Backend(what.to_string())
}

fn activate(folder: &Path) -> Result<RuntimeFolder, AluError> {
    RuntimeFolder::in_host(folder).map_err(|e| error(format_args!("{}: {e}", folder.display())))
}

/// Whether `folder` has the whole runtime that this library is made for, and
/// if not, what is wrong with it. Loads nothing.
pub fn check(folder: &Path) -> Result<(), String> {
    let arch = Arch::current().ok_or("there is no WinUI for this processor")?;
    check_folder(folder, arch).map_err(|wrong| wrong.reason())
}

/// Bring WinUI up on this thread, from `folder`, for the apps to come. The
/// second time it does nothing.
///
/// # Errors
///
/// The runtime is not whole, or does not start; or this thread has one from
/// another folder, or has ended it.
pub fn prepare(folder: &Path) -> Result<(), AluError> {
    let folder = std::path::absolute(folder).map_err(error)?;
    STATE.with_borrow_mut(|state| {
        match state {
            State::None => {}
            State::Up(there) if *there == folder => return Ok(()),
            State::Up(there) => {
                return Err(error(format_args!(
                    "WinUI is in use from {}, and a process has one",
                    there.display()
                )))
            }
            State::Ended => return Err(error("WinUI has ended in this process")),
        }
        check(&folder).map_err(error)?;
        let active = activate(&folder)?;
        app::prepare(Some(&active.resources()))?;
        *state = State::Up(folder);
        Ok(())
    })
}

/// What the backend will declare to the core, known before it runs.
pub fn capabilities() -> Capabilities {
    crate::content::declared(WindowsBackend::capabilities())
}

/// Run `core` in WinUI until it quits. After [`prepare`], on its thread.
pub fn run(core: UiCore) -> Result<(), AluError> {
    let folder = STATE.with_borrow(|state| match state {
        State::Up(folder) => Ok(folder.clone()),
        _ => Err(error("WinUI is not prepared on this thread")),
    })?;
    let _active = activate(&folder)?;
    WinUiBackend::new().in_shell().keep_runtime().run(core)
}

/// End WinUI: the last thing of this process, which ends with `exit_code`. On
/// the thread of [`prepare`]; elsewhere, or if WinUI never was up, it does
/// nothing.
///
/// It does not wait for ever. WinUI's end runs on this thread and nothing can
/// stop it there, so after five seconds the process is ended from another one,
/// with a line on stderr and the same exit code.
///
/// # Errors
///
/// An app still runs on this thread, or WinUI refuses.
pub fn end(exit_code: i32) -> Result<(), AluError> {
    let folder = STATE.with_borrow_mut(|state| match std::mem::take(state) {
        State::Up(folder) => {
            *state = State::Ended;
            Some(folder)
        }
        other => {
            *state = other;
            None
        }
    });
    let Some(folder) = folder else {
        return Ok(());
    };
    let give_up = move || {
        // From a thread of its own: whoever reads stderr may be gone or slow.
        std::thread::spawn(|| eprintln!("aluminium: WinUI did not end in time; the process does"));
        std::thread::sleep(Duration::from_millis(200));
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: our own process, whose end this is.
        unsafe {
            let _ = TerminateProcess(GetCurrentProcess(), exit_code as u32);
        }
    };
    crate::limit::within(LIMIT, give_up, || {
        let _active = activate(&folder)?;
        Runtime::end().map_err(error)
    })
}

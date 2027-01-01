//! A first proof of a WinUI 3 backend for Aluminium: real WinUI controls,
//! driven by Aluminium's core, in the backend's own window and message loop.
//!
//! It shows labels, buttons, text fields, checkboxes, lists, menus and
//! alerts. Everything else ends the program with an error that names what it
//! met: this is no backend to ship an app with. See `README.md`.

#![deny(unsafe_op_in_unsafe_fn)]

use std::marker::PhantomData;
use std::rc::Rc;

use aluminium_core::backend::Backend;
use aluminium_core::runtime::UiCore;
use aluminium_core::AluError;

#[cfg(target_os = "windows")]
#[doc(hidden)]
#[allow(warnings, clippy::all)]
#[rustfmt::skip] // as the tool wrote it
pub mod bindings;
#[cfg(target_os = "windows")]
mod content;
#[cfg(target_os = "windows")]
pub mod in_host;
#[doc(hidden)]
pub mod kinds;
#[cfg(any(target_os = "windows", test))]
mod limit;
#[cfg(target_os = "windows")]
pub mod xaml;

/// The widgets in the shell's windows, driven for tests: the test kit's
/// conformance scenarios run on it.
#[cfg(target_os = "windows")]
#[doc(hidden)]
pub use content::driver::WinUiTestDriver;

/// The WinUI backend: `App::run_with(WinUiBackend::new())`.
///
/// WinUI and the thread's dispatcher queue end with the app, and that has to be
/// before the program ends. So leave the app with a quit, not with
/// `std::process::exit`, or the program's exit code may be another.
///
/// Several can be prepared on a thread: WinUI ends with the last of them. A
/// backend stays on its thread, as what it holds there does:
///
/// ```compile_fail,E0277
/// fn sent<T: Send>(_: T) {}
/// sent(aluminium_winui::WinUiBackend::new());
/// ```
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct WinUiBackend {
    /// WinUI is up on this thread, for this backend.
    #[cfg(target_os = "windows")]
    runtime: Option<Rc<xaml::host::Runtime>>,
    #[cfg(target_os = "windows")]
    keep: bool,
    /// In the windows of `aluminium-windows`, not in the proof's.
    #[cfg(target_os = "windows")]
    in_shell: bool,
    #[cfg(target_os = "windows")]
    with_tables: bool,
    /// On every system, so that a program that builds on one does on all.
    _of_its_thread: PhantomData<Rc<()>>,
}

impl WinUiBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// The backend, with WinUI already up on this thread: call it before
    /// anything of the app runs, and take another backend when it fails.
    /// A failure leaves no WinUI and no queue on the thread.
    #[cfg(target_os = "windows")]
    pub fn prepare() -> Result<Self, AluError> {
        Ok(Self {
            runtime: Some(xaml::app::prepare(None)?),
            ..Self::default()
        })
    }

    /// The widgets in the windows of `aluminium-windows`, with its menus,
    /// toolbars and dialogs: what becomes the backend. It has the first kinds
    /// only (`content/`); the proof's own windows go when it has them all.
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    pub fn in_shell(mut self) -> Self {
        #[cfg(target_os = "windows")]
        {
            self.in_shell = true;
        }
        self
    }

    /// Show native tables and lists too, which this backend does not say that it
    /// has before all of their contract is there: for its own tests.
    #[doc(hidden)]
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    pub fn with_tables(mut self) -> Self {
        #[cfg(target_os = "windows")]
        {
            self.with_tables = true;
        }
        self
    }

    /// Keep WinUI and the queue on the thread when the app ends, for another
    /// app on it. The program then calls `xaml::host::Runtime::end` as the
    /// last thing the thread does with either.
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    pub fn keep_runtime(mut self) -> Self {
        #[cfg(target_os = "windows")]
        {
            self.keep = true;
        }
        self
    }
}

#[cfg(target_os = "windows")]
impl Drop for WinUiBackend {
    fn drop(&mut self) {
        // Another backend of this thread may use it still, and an app of it be
        // on the stack here. The last one ends it.
        if self.runtime.take().is_some() && !self.keep && !xaml::host::Runtime::is_used() {
            if let Err(error) = xaml::host::Runtime::end() {
                eprintln!("aluminium-winui: the end of WinUI: {error}");
            }
        }
    }
}

impl Backend for WinUiBackend {
    #[cfg(target_os = "windows")]
    fn run(mut self, core: UiCore) -> Result<(), AluError> {
        if self.runtime.is_none() {
            self.runtime = Some(xaml::app::prepare(None)?);
        }
        match self.in_shell {
            true => content::run(core, self.with_tables),
            false => xaml::app::run(core),
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn run(self, _core: UiCore) -> Result<(), AluError> {
        Err(AluError::Backend("WinUI runs on Windows only".into()))
    }
}

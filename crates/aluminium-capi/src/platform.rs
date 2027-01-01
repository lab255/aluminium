//! Running a prepared [`UiCore`] on a backend.
//!
//! A host prepares the core itself (its app-event sink, its first ops)
//! before any backend sees it, so it cannot go through
//! `aluminium::AppExt::run`, which builds the core from an `App`. These do
//! the same platform selection for a core.

use aluminium_core::headless::{headless_capabilities, HeadlessBackend};
use aluminium_core::{AluError, Backend, Capabilities, UiCore};
use std::cell::RefCell;
use std::collections::HashMap;

/// Run `core` on the platform's native backend until it quits, or on the
/// headless backend when `ALUMINIUM_HEADLESS` is set (as
/// `aluminium::AppExt::run` does for an `App`).
pub fn run(core: UiCore) -> Result<(), AluError> {
    if std::env::var_os("ALUMINIUM_HEADLESS").is_some() {
        return run_headless(core);
    }
    #[cfg(target_os = "macos")]
    {
        aluminium_macos::MacosBackend::new().run(core)
    }
    #[cfg(target_os = "linux")]
    {
        aluminium_gtk::GtkBackend::new().run(core)
    }
    #[cfg(target_os = "windows")]
    {
        aluminium_windows::WindowsBackend::new().run(core)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = core;
        Err(AluError::Backend(
            "no native backend for this platform; set ALUMINIUM_HEADLESS=1".into(),
        ))
    }
}

/// Run `core` on the headless backend: build and validate the first batch,
/// then return.
pub fn run_headless(core: UiCore) -> Result<(), AluError> {
    HeadlessBackend.run(core)
}

/// What the backend [`run`] picks will support, known before it starts: a
/// worker-model host builds its first frame before the run. What a backend
/// finds out only when it starts is what the core then has
/// ([`UiCore::capabilities`]).
pub fn capabilities() -> Capabilities {
    if std::env::var_os("ALUMINIUM_HEADLESS").is_some() {
        return headless_capabilities();
    }
    #[cfg(target_os = "macos")]
    return aluminium_macos::MacosBackend::capabilities();
    #[cfg(target_os = "linux")]
    return aluminium_gtk::GtkBackend::capabilities();
    #[cfg(target_os = "windows")]
    return aluminium_windows::WindowsBackend::capabilities();
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    Capabilities::default()
}

/// `capabilities` as JSON, by the names the core gives them.
pub fn capabilities_json(capabilities: &Capabilities) -> String {
    serde_json::to_string(capabilities).expect("Capabilities serialises")
}

/// WinUI in a host that is not ours, if this build has it (the Cargo feature
/// `winui`, on Windows): `prepare` once, `run` for each app, `end` last.
pub mod winui {
    #[cfg(all(target_os = "windows", feature = "winui"))]
    pub use aluminium_winui::in_host::{capabilities, check, end, prepare, run};
    #[cfg(all(target_os = "windows", feature = "winui"))]
    pub use fill::stage;

    /// `winui stage` of `alu-node` and `alu-bun`.
    #[cfg(all(target_os = "windows", feature = "winui"))]
    mod fill {
        use aluminium_winui_setup::{version, Arch, Languages, Setup};
        use serde::Deserialize;
        use std::path::PathBuf;

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Options {
            folder: PathBuf,
            /// Node's name for it.
            arch: String,
            /// All, if it does not say.
            languages: Option<Vec<String>>,
            accept_microsoft_licence: bool,
        }

        /// Fill a folder with the runtime, fetched from nuget.org if this
        /// computer has not got it. Progress goes to stderr, and what the
        /// folder has then to stdout.
        pub fn stage(options_json: &str) -> Result<(), String> {
            let options: Options = serde_json::from_str(options_json).map_err(|e| e.to_string())?;
            let arch = Arch::named(&options.arch)
                .ok_or_else(|| format!("no WinUI runtime for {}: x64 or arm64", options.arch))?;
            let mut setup = Setup::new().for_host().show_progress();
            if options.accept_microsoft_licence {
                setup = setup.accept_microsoft_licence();
            }
            if let Some(languages) = options.languages {
                setup = setup.languages(Languages::Only(languages));
            }
            let staged = setup
                .stage(&options.folder, arch)
                .map_err(|e| e.to_string())?;
            for note in &staged.notes {
                eprintln!("note: {note}");
            }
            println!(
                "{}: Windows App SDK {}, {}, {} files, {} bytes. Ship that folder whole with your app",
                staged.folder.display(),
                version(),
                arch.name(),
                staged.paths.len(),
                staged.bytes
            );
            Ok(())
        }
    }

    #[cfg(not(all(target_os = "windows", feature = "winui")))]
    pub use absent::*;

    #[cfg(not(all(target_os = "windows", feature = "winui")))]
    mod absent {
        use aluminium_core::{AluError, Capabilities, UiCore};
        use std::path::Path;

        const WHY: &str = if cfg!(target_os = "windows") {
            "this build of the library has no WinUI"
        } else {
            "WinUI runs on Windows only"
        };

        pub fn check(_folder: &Path) -> Result<(), String> {
            Err(WHY.into())
        }

        pub fn prepare(_folder: &Path) -> Result<(), AluError> {
            Err(AluError::Backend(WHY.into()))
        }

        pub fn stage(_options_json: &str) -> Result<(), String> {
            Err(WHY.into())
        }

        pub fn capabilities() -> Capabilities {
            Capabilities::default()
        }

        pub fn run(_core: UiCore) -> Result<(), AluError> {
            Err(AluError::Backend(WHY.into()))
        }

        pub fn end(_exit_code: i32) -> Result<(), AluError> {
            Ok(())
        }
    }
}

type Started = Box<dyn FnOnce(Capabilities)>;

thread_local! {
    /// The cores of [`when_started`], and who asked, by watch.
    static WATCHED: RefCell<HashMap<u64, (UiCore, Started)>> = RefCell::default();
}

/// Ends its [`when_started`] when dropped. It keeps the core: drop it once
/// the run has returned.
pub struct CapabilityWatch(u64);

impl Drop for CapabilityWatch {
    fn drop(&mut self) {
        let watched = WATCHED.with(|w| w.borrow_mut().remove(&self.0));
        drop(watched);
    }
}

/// Call `f` on the UI thread with what the backend declared, in the first
/// drain of `core`'s run: it may differ from what [`capabilities`] said.
pub fn when_started(core: &UiCore, f: impl FnOnce(Capabilities) + 'static) -> CapabilityWatch {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    WATCHED.with(|w| w.borrow_mut().insert(id, (core.clone(), Box::new(f))));
    let _ = core.handle().run_on_ui(move || {
        let watched = WATCHED.with(|w| w.borrow_mut().remove(&id));
        if let Some((core, f)) = watched {
            f(core.capabilities());
        }
    });
    CapabilityWatch(id)
}

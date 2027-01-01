//! Microsoft's WinUI 3 runtime beside a Windows program, so that its users
//! install nothing: fetched by the app's own build from nuget.org, at one
//! exact version. Nothing of Microsoft's is in this crate.
//!
//! In an app's `build.rs`:
//!
//! ```no_run
//! # #[cfg(feature = "stage")]
//! aluminium_winui_setup::Setup::new()
//!     .accept_microsoft_licence() // read docs/WINUI.md first
//!     .manifest("app.manifest") // the app's own, if it has one
//!     .run();
//! ```
//!
//! An app that does not call this gets nothing of WinUI: no download, no
//! file, no change to its manifest. On targets other than Windows the call
//! does nothing.
//!
//! In the program, before WinUI starts, [`check()`] says whether the runtime
//! is there.
//!
//! `docs/WINUI.md` has the whole of it: what an app grows by, what its
//! developer owes under Microsoft's licence, and what is not tested.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

mod check;
mod pin;

#[cfg(feature = "stage")]
mod deliver;
#[cfg(feature = "stage")]
mod fetch;
#[cfg(feature = "stage")]
mod manifest;
#[cfg(feature = "stage")]
mod pe;
#[cfg(feature = "stage")]
mod progress;
#[cfg(all(test, feature = "stage"))]
mod reference;
#[cfg(test)]
mod scratch;
#[cfg(feature = "stage")]
mod setup;
#[cfg(feature = "stage")]
mod stage;
#[cfg(feature = "stage")]
mod work;

pub use check::{check, check_folder, Unusable};
#[cfg(feature = "stage")]
pub use pin::{packages, Package};
pub use pin::{version, Arch};
#[cfg(feature = "stage")]
pub use setup::{Error, Languages, Result, Setup};
#[cfg(feature = "stage")]
pub use stage::Staged;

//! # aluminium-js
//!
//! TypeScript/JavaScript app runtime for
//! [Aluminium](https://github.com/eliotlim/aluminium): oxc-based TypeScript
//! type-stripping plus a QuickJS host that bridges JavaScript apps onto the
//! aluminium-core reactive runtime.
//!
//! * [`transpile_source`] / [`transpile_path`] — strip TS types to plain
//!   JavaScript, reporting errors with `file:line:col`.
//! * [`build_app`] — execute an entry script (its `run(...)` calls, made
//!   through the built-in `aluminium` module, declare windows) and return an
//!   [`aluminium_core::App`] ready to run on any backend. The `alu` CLI
//!   pairs this with the platform backend, or the headless backend for CI.
//! * [`load_app`] — the same, plus the [`ErrorLog`] that every uncaught
//!   JavaScript error is recorded in, so a runner can fail loudly.
//!
//! Scripts get `console` and the timer functions (`setTimeout`,
//! `setInterval` and their `clear*` pairs, backed by core timers), and
//! stack traces in reported errors are source-mapped to the TypeScript.
//!
//! The bridge keeps signals on the Rust side: the JS `signal()` wraps a real
//! `aluminium_core` signal holding a JSON-encoded value, so reads inside
//! effects, dynamic props, and `Dyn` builders participate in core
//! dependency tracking with no extra wiring. JS closures are held as
//! persistent QuickJS references and invoked from core effects and event
//! handlers, entirely on the main thread.

mod descriptor;
mod engine;
mod sourcemap;
mod transpile;

#[doc(hidden)]
pub use engine::thread_timer_usage;
pub use engine::{build_app, load_app, ErrorLog, ScriptApp, ScriptRuntime};
pub use transpile::{transpile_path, transpile_source};

//! # aluminium-js
//!
//! TypeScript/JavaScript app runtime for
//! [Aluminium](https://github.com/eliotlim/aluminium): oxc-based TypeScript
//! type-stripping plus a QuickJS host for the `aluminium` JavaScript
//! package.
//!
//! * [`transpile_source`] / [`transpile_path`] — strip TS types to plain
//!   JavaScript, reporting errors with `file:line:col`.
//! * [`build_app`] — execute an entry script (its `run(...)` calls, made
//!   through the built-in `aluminium` module, declare windows) and return a
//!   [`ScriptCore`] ready to run on any backend. The `alu` CLI pairs this
//!   with the platform backend, or the headless backend for CI.
//! * [`load_app`] — the same, plus the [`ErrorLog`] that every uncaught
//!   JavaScript error is recorded in, so a runner can fail loudly.
//!
//! Scripts get `console` and the timer functions (`setTimeout`,
//! `setInterval` and their `clear*` pairs, backed by core timers), and
//! stack traces in reported errors are source-mapped to the TypeScript.
//!
//! The views, the reconciler and the signals are JavaScript
//! (`packages/aluminium-ts`), shared with the Node and Bun hosts. They talk
//! to the core through the tree-ops seam (`docs/BINDINGS.md`): op batches
//! out, app-event batches back, as JSON, decoded by `aluminium-capi`, the
//! same code its C ABI uses. State stays in JavaScript: a signal holding an
//! object hands back that same object, and reads never cross into Rust.

mod engine;
mod sourcemap;
mod transpile;

#[doc(hidden)]
pub use engine::thread_timer_usage;
pub use engine::{build_app, load_app, ErrorLog, ScriptApp, ScriptCore, ScriptRuntime, ScriptUi};
pub use transpile::{transpile_path, transpile_source};

//! Runtime tests that need crate-private state (the reactive runtime's
//! per-call state, the build context) or a core driven directly.

mod background;
mod controlled;
mod emit_order;
mod handle;
mod ime;
mod keyed_typing;
mod metrics;
mod panic_safety;
mod quit;
mod rereview;
mod review;
mod scale;
mod select;
mod shell_ops;
mod theme_at;
mod windows;

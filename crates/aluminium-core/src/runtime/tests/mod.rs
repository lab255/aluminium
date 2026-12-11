//! Runtime tests that need crate-private state (the reactive runtime's
//! per-call state, the build context) or a core driven directly.

mod handle;
mod panic_safety;
mod scale;
mod select;
mod windows;

//! The terminal cell grid's core (`WAVE6.md` §6).
//!
//! W6-A2 lands [`patch`]: the viewport a backend holds and the applier of
//! the core's patches, which the headless reference and the native
//! backends' tests use. W6-D adds the screen, the history, the diff and
//! the handle beside it.

pub mod boxes;
pub mod diff;
pub mod keys;
pub mod patch;
pub mod screen;
pub mod selection;
pub mod text;

pub use boxes::{box_glyph, BoxCell, BoxPart, Quarter};
pub use text::{CellText, TextLine};

#[cfg(test)]
mod diff_tests;

//! Layout primitives: views that own spacing and alignment, paint nothing
//! and mean nothing (`DESIGN_SYSTEM.md` §6.3). Their numbers are theme
//! tokens, so the same code gets each platform's spacing under
//! `Theme::system()` and a kit's under a kit.
//!
//! | Primitive | What it does | Defaults |
//! |---|---|---|
//! | [`VStack`], [`HStack`] | A column or row with semantic spacing. | Gap [`Space::Control`](crate::theme::Space::Control). |
//! | [`Inset`] | Padding by a space. | [`Space::Md`](crate::theme::Space::Md) on every edge. |
//! | [`Page`] | The content root of a window or pane. | Fills, margin [`Space::WindowMargin`](crate::theme::Space::WindowMargin). |
//!
//! `Column` and `Row` keep their raw-flexbox defaults (no gap, no
//! padding), so nothing existing moves.

mod inset;
mod page;
mod stack;

#[cfg(test)]
mod tests;

pub use inset::{Inset, InsetProps};
pub use page::{Page, PageProps};
pub use stack::{HStack, StackProps, VStack};

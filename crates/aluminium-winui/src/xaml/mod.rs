//! WinUI on Windows.

pub mod activation;
pub(crate) mod app;
pub(crate) mod cast;
pub mod compose;
pub(crate) mod composing;
pub(crate) mod cursor;
mod dialog;
pub(crate) mod fade;
pub(crate) mod fonts;
pub mod host;
pub(crate) mod keep_out;
pub mod local;
mod menus;
pub(crate) mod others;
pub(crate) mod panel;
mod strip;
mod table;
pub(crate) mod text;
pub(crate) mod usable;
mod widgets;

#[doc(hidden)]
pub use others::lost_for_others;
#[doc(hidden)]
pub use usable::peers;

/// A WinRT result, of the `windows-core` the bindings are made for.
pub type Result<T> = windows_core::Result<T>;

/// Text as the object XAML shows as text.
pub(crate) fn boxed(text: &str) -> windows_core::IInspectable {
    windows_reference::IReference::from(text).into()
}

//! WinUI on Windows.

pub mod activation;
pub(crate) mod app;
pub mod compose;
mod dialog;
pub mod host;
pub mod local;
mod menus;
mod strip;
mod table;
pub(crate) mod text;
pub(crate) mod usable;
mod widgets;

/// A WinRT result, of the `windows-core` the bindings are made for.
pub type Result<T> = windows_core::Result<T>;

/// Text as the object XAML shows as text.
pub(crate) fn boxed(text: &str) -> windows_core::IInspectable {
    windows_reference::IReference::from(text).into()
}

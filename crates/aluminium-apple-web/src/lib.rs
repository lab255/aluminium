//! Internal to Aluminium: the WebKit code its macOS and iOS backends share.
//!
//! WebKit's classes are the same on both systems, so what a web view does
//! with them is written once, here, without AppKit or UIKit:
//!
//! * `WebView`: a view's state and its delegate: navigations held until the
//!   core decides them, messages, failures and restarts;
//! * `decide_navigation`, `reload`, `post_message`: the core's commands;
//! * `ScriptDialog`: a page's `alert`, `confirm` or `prompt`, without its look;
//! * `page_text`: a page's text, which need not be valid Unicode;
//! * `WKWebView`: the class itself, declared here for iOS.
//!
//! A backend keeps each `WebView` in its widget table and is its `Host`.
//! It also sets the view's UI delegate, since how a page's requests there
//! (dialogs, a file panel) look is the platform's; `new_window`,
//! `ScriptDialog` and `PageOrigin` are the parts of it that are shared.
//!
//! With the `web-inspector` feature, a build with debug assertions lets
//! Safari's Web Inspector attach to its web views.
//!
//! On other systems the crate is empty.
#![cfg(any(target_os = "macos", target_os = "ios"))]

mod dialog;
mod failure;
mod navigation;
mod text;
mod web_kit;
mod web_view;

pub use dialog::{PageOrigin, ScriptDialog};
use failure::load_failure;
pub use text::page_text;
pub use web_kit::{new_web_view, WKWebView};
pub use web_view::downloads::{
    answer_download, cancel_all_downloads, cancel_download, file_error, DownloadTarget, FileError,
};
pub use web_view::{
    decide_navigation, download_navigation, new_window, post_message, reload, script_result,
    set_calm, when_answered, CommitOrigin, Host, WebView,
};

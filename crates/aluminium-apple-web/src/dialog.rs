//! A page's `alert`, `confirm` and `prompt`: what both backends show of one,
//! when a page may open another, and WebKit's completion block, which must
//! be called exactly once.
//!
//! The backend's UI delegate makes a [`ScriptDialog`] of each request and the
//! backend shows it its own way. However the dialog goes, the page gets an
//! answer: one that is dropped unanswered was cancelled.

use std::cell::Cell;
use std::ptr;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::protocol::WidgetId;
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_foundation::NSString;
use objc2_web_kit::WKFrameInfo;

use crate::web_view::with_web;
use crate::{page_text, CommitOrigin, Host};

/// The most characters of a page's text a dialog shows.
const LIMIT: usize = 2048;

/// The dialog of a row that first offers to stop them, and how many quick
/// cancellations stop them without asking.
const MANY: u8 = 3;

/// A dialog its page left this soon gave nobody the time to stop the row.
const QUICK: Duration = Duration::from_secs(3);

/// The dialogs a web view's pages opened since the app last asked for a page.
/// A page cannot begin a new row by going elsewhere: only the app does.
#[derive(Default)]
pub(crate) struct ScriptDialogs {
    count: Cell<u8>,
    quick_cancellations: Cell<u8>,
    muted: Cell<bool>,
}

/// What the page called, with WebKit's completion block.
enum Request {
    Alert(RcBlock<dyn Fn()>),
    Confirm(RcBlock<dyn Fn(Bool)>),
    Prompt {
        default: Retained<NSString>,
        reply: RcBlock<dyn Fn(*mut NSString)>,
    },
}

/// One `alert`, `confirm` or `prompt`, waiting for its answer.
pub struct ScriptDialog {
    origin: String,
    message: String,
    /// The row it belongs to, even once the app has begun another.
    dialogs: Rc<ScriptDialogs>,
    request: Request,
    answered: Cell<bool>,
    shown: Cell<Option<Instant>>,
}

impl ScriptDialog {
    /// `runJavaScriptAlertPanelWithMessage:`.
    pub fn alert(
        host: &Weak<dyn Host>,
        id: WidgetId,
        frame: &WKFrameInfo,
        message: &NSString,
        reply: &DynBlock<dyn Fn()>,
    ) -> Self {
        Self::new(host, id, frame, message, Request::Alert(reply.copy()))
    }

    /// `runJavaScriptConfirmPanelWithMessage:`.
    pub fn confirm(
        host: &Weak<dyn Host>,
        id: WidgetId,
        frame: &WKFrameInfo,
        message: &NSString,
        reply: &DynBlock<dyn Fn(Bool)>,
    ) -> Self {
        Self::new(host, id, frame, message, Request::Confirm(reply.copy()))
    }

    /// `runJavaScriptTextInputPanelWithPrompt:`.
    pub fn prompt(
        host: &Weak<dyn Host>,
        id: WidgetId,
        frame: &WKFrameInfo,
        message: &NSString,
        default: Option<&NSString>,
        reply: &DynBlock<dyn Fn(*mut NSString)>,
    ) -> Self {
        let request = Request::Prompt {
            default: default.map_or_else(NSString::new, Retained::from),
            reply: reply.copy(),
        };
        Self::new(host, id, frame, message, request)
    }

    fn new(
        host: &Weak<dyn Host>,
        id: WidgetId,
        frame: &WKFrameInfo,
        message: &NSString,
        request: Request,
    ) -> Self {
        let dialogs = host
            .upgrade()
            .and_then(|host| with_web(&*host, id, |web| web.dialogs.clone()));
        Self {
            origin: origin_label(frame),
            message: page_text(message),
            // No row: the view is gone, and the backend has no place for it.
            dialogs: dialogs.unwrap_or_default(),
            request,
            answered: Cell::new(false),
            shown: Cell::new(None),
        }
    }

    /// Count the dialog, once the backend has a place for it. False if the
    /// user has stopped the page's dialogs: drop this one.
    #[must_use]
    pub fn admit(&self) -> bool {
        if self.dialogs.muted.get() {
            return false;
        }
        let count = &self.dialogs.count;
        count.set(count.get().saturating_add(1));
        true
    }

    /// Who asks: the title of the dialog ([`origin_label`]).
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The page's message, with a last line that says how much of a very long
    /// one is left out, and whether any is.
    pub fn message(&self) -> (String, bool) {
        let (mut message, omitted) = shown_text(&self.message, false);
        if omitted > 0 {
            message.push_str(&format!("\n… {omitted} more characters not shown"));
        }
        (message, omitted > 0)
    }

    /// Whether the dialog can be cancelled: `alert` has one answer only.
    pub fn cancellable(&self) -> bool {
        !matches!(self.request, Request::Alert(_))
    }

    /// The text a `prompt` starts with. With a second value it is only the
    /// beginning of the page's, so it must not be edited: that value says so.
    pub fn default_text(&self) -> Option<(String, Option<String>)> {
        let Request::Prompt { default, .. } = &self.request else {
            return None;
        };
        let (text, omitted) = shown_text(&page_text(default), true);
        let read_only = (omitted > 0)
            .then(|| format!("Default is read-only. {omitted} more characters not shown."));
        Some((text, read_only))
    }

    /// What to call the offer to stop the page's dialogs, once there were
    /// enough of them to make it.
    pub fn mute_offer(&self) -> Option<&'static str> {
        (self.dialogs.count.get() >= MANY).then_some("Prevent this page from showing more dialogs")
    }

    /// The user took the offer.
    pub fn mute(&self) {
        self.dialogs.muted.set(true);
    }

    /// The dialog is on screen from now on. Time spent waiting for another
    /// one to go does not count.
    pub fn set_shown(&self) {
        self.shown.set(Some(Instant::now()));
    }

    /// The user's answer; `text` is what a `prompt`'s field holds. A default
    /// nobody edited goes back as the page gave it, not as it was shown. Does
    /// nothing if the dialog has been answered.
    pub fn answer(&self, accepted: bool, text: Option<&NSString>) {
        if self.answered.replace(true) {
            return;
        }
        match &self.request {
            Request::Alert(reply) => reply.call(()),
            Request::Confirm(reply) => reply.call((Bool::new(accepted),)),
            Request::Prompt { default, reply } => {
                let text = text.filter(|_| accepted).map(|text| {
                    let (shown, omitted) = shown_text(&page_text(default), true);
                    if omitted > 0 || page_text(text) == shown {
                        default
                    } else {
                        text
                    }
                });
                reply.call((text.map_or(ptr::null_mut(), |text| ptr::from_ref(text).cast_mut()),));
            }
        }
    }

    /// Answer as if cancelled.
    pub fn cancel(&self) {
        self.answer(false, None);
    }

    /// Cancel the dialog because its view shows another page
    /// ([`Host::page_committed`]). A page that keeps doing this to its own
    /// dialogs, before the user can take the offer to stop them, is stopped.
    pub fn page_left(&self, origin: CommitOrigin) {
        let quick = self.shown.get().is_some_and(|at| at.elapsed() <= QUICK);
        if origin == CommitOrigin::Page && quick {
            let count = &self.dialogs.quick_cancellations;
            count.set(count.get().saturating_add(1));
            if count.get() >= MANY {
                self.mute();
            }
        }
        self.cancel();
    }
}

impl Drop for ScriptDialog {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The scheme, host and port of the page in `frame`. Port 0 is the scheme's.
pub(crate) fn frame_origin(frame: &WKFrameInfo) -> (String, String, isize) {
    // SAFETY: plain property reads on the main thread, while WebKit's
    // callback keeps the frame.
    unsafe {
        let origin = frame.securityOrigin();
        (
            page_text(&origin.protocol()),
            page_text(&origin.host()),
            origin.port(),
        )
    }
}

/// What to call the page in `frame` when it asks the user something. The
/// frame's own origin, so an embedded page cannot speak for the one around
/// it.
pub fn origin_label(frame: &WKFrameInfo) -> String {
    let (scheme, host, port) = frame_origin(frame);
    match (host.as_str(), scheme.as_str(), port) {
        ("", "file", _) => "Local file".to_owned(),
        ("", ..) => "Web page".to_owned(),
        (_, _, 0) => format!("{scheme}://{host}"),
        _ => format!("{scheme}://{host}:{port}"),
    }
}

/// `text` as a dialog shows it, and how many characters it leaves out: no
/// formatting that spills into the rest of the dialog, no other control
/// characters, and at most [`LIMIT`] characters.
fn shown_text(text: &str, single_line: bool) -> (String, usize) {
    let mut result = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => (),
            '\r' | '\n' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                if c == '\r' {
                    chars.next_if_eq(&'\n');
                }
                result.push(if single_line { '⏎' } else { '\n' });
            }
            c if c.is_control() => result.push(' '),
            c => result.push(c),
        }
    }
    let omitted = if let Some((end, _)) = result.char_indices().nth(LIMIT) {
        let count = result[end..].chars().count();
        result.truncate(end);
        count
    } else {
        0
    };
    (result, omitted)
}

//! A page's `alert`, `confirm` and `prompt`: what both backends show of one,
//! when a page may open another, and WebKit's completion block, which must
//! be called exactly once.
//!
//! The backend's UI delegate makes a [`ScriptDialog`] of each request and the
//! backend shows it its own way. However the dialog goes, the page gets an
//! answer: one that is dropped unanswered was cancelled.

use std::cell::Cell;
use std::net::Ipv4Addr;
use std::ptr;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::protocol::WidgetId;
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_foundation::{NSCharacterSet, NSString};
use objc2_web_kit::WKFrameInfo;

use crate::web_view::with_web;
use crate::{page_text, CommitOrigin, Host};

/// The most characters of a page's text a dialog shows.
const LIMIT: usize = 2048;

/// The most marks a dialog draws on one character of a page's text, with those
/// that are part of it, as the accent of `é` is. Any number can be stacked,
/// and would cover the lines around it, such as the one that says who asks:
/// five on a capital reach the title of a macOS alert. A few syllables, such
/// as some Burmese ones, have five and lose one.
const MARKS: usize = 4;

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
    origin: PageOrigin,
    message: String,
    /// The row it belongs to, even once the app has begun another.
    dialogs: Rc<ScriptDialogs>,
    /// The app had asked for another page already.
    late: bool,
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
        let web = host
            .upgrade()
            .and_then(|host| with_web(&*host, id, |web| (web.dialogs.clone(), web.is_leaving())));
        // No row: the view is gone, and the backend has no place for it.
        let (dialogs, late) = web.unwrap_or_default();
        Self {
            origin: PageOrigin::of(frame),
            message: page_text(message),
            dialogs,
            late,
            request,
            answered: Cell::new(false),
            shown: Cell::new(None),
        }
    }

    /// Count the dialog, once the backend has a place for it. False if the
    /// user has stopped the page's dialogs, or the app has asked for another
    /// page: drop this one.
    #[must_use]
    pub fn admit(&self) -> bool {
        if self.late || self.dialogs.muted.get() {
            return false;
        }
        let count = &self.dialogs.count;
        count.set(count.get().saturating_add(1));
        true
    }

    /// Who asks: the title of the dialog.
    pub fn origin(&self) -> &PageOrigin {
        &self.origin
    }

    /// The page's message, with a last line that says how much of a very long
    /// one is left out, and whether any is.
    pub fn message(&self) -> (String, bool) {
        self.message_on(usize::MAX)
    }

    /// [`ScriptDialog::message`] with at most `most` of the page's own lines.
    pub fn message_on(&self, most: usize) -> (String, bool) {
        let (mut message, omitted) = shown_text(&self.message, false);
        let omitted = omitted + cut_lines(&mut message, most);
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

/// What to call the page in a frame when it asks the user something. The
/// frame's own origin, so an embedded page cannot speak for the one around
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageOrigin {
    scheme: String,
    host: String,
    port: String,
}

impl PageOrigin {
    pub fn of(frame: &WKFrameInfo) -> Self {
        let (scheme, host, port) = frame_origin(frame);
        Self::new(&scheme, host, port)
    }

    fn new(scheme: &str, host: String, port: isize) -> Self {
        let scheme = match (host.as_str(), scheme) {
            ("", "file") => "Local file".to_owned(),
            ("", _) => "Web page".to_owned(),
            _ => format!("{scheme}://"),
        };
        let port = match port {
            _ if host.is_empty() => String::new(),
            0 => String::new(),
            port => format!(":{port}"),
        };
        Self { scheme, host, port }
    }

    /// The origin on at most `most` lines, each of which `fits` says has the
    /// space. The lines are broken here, before a dot where that is possible:
    /// AppKit would add hyphens, which look like the host's own, or would not
    /// break them at all.
    ///
    /// The page chooses its host's name and can make it as long as it likes,
    /// but who it belongs to is at the end: a host that takes more lines loses
    /// whole labels at its beginning, with "…" in their place. Part of a label
    /// would read like another name. The last three labels stay, on however
    /// many lines, and so does an IP address.
    pub fn lines(&self, most: usize, fits: impl Fn(&str) -> bool) -> String {
        let Self { scheme, host, port } = self;
        let on_lines = |cut: &str, host: &str| {
            // From the end, so that the last line, which is the last to go
            // out of sight, has as much of the owner's name as it can.
            let mut lines = vec![port.clone()];
            let mut rest = host;
            while !rest.is_empty() {
                // A separator begins its line, which shows that something is
                // before it.
                let start = rest.rfind(['.', ':']).unwrap_or(0);
                prepend(&mut lines, &rest[start..], &fits);
                rest = &rest[..start];
            }
            prepend(&mut lines, &format!("{scheme}{cut}"), &fits);
            lines.reverse();
            lines
        };
        let mut lines = on_lines("", host);
        if !host.contains(':') && host.parse::<Ipv4Addr>().is_err() {
            // A host can end in a dot, which ends no label of its own.
            let dots: Vec<_> = host.trim_end_matches('.').match_indices('.').collect();
            for (dot, _) in dots.iter().take((dots.len() + 1).saturating_sub(KEPT)) {
                if lines.len() <= most {
                    break;
                }
                lines = on_lines("…", &host[*dot..]);
            }
        }
        lines.join("\n")
    }
}

/// How many labels of a host always stay: one more than a public suffix such
/// as `co.uk` has.
const KEPT: usize = 3;

/// Put `part` before the last of `lines`, which go upwards, or on a line of its
/// own, or, if it is longer than one, on as many as it takes.
fn prepend(lines: &mut Vec<String>, part: &str, fits: &impl Fn(&str) -> bool) {
    let line = lines.last_mut().expect("a line");
    let longer = format!("{part}{line}");
    if fits(&longer) {
        *line = longer;
        return;
    }
    if fits(part) {
        lines.push(part.to_owned());
        return;
    }
    for c in part.chars().rev() {
        let line = lines.last_mut().expect("a line");
        let longer = format!("{c}{line}");
        if line.is_empty() || fits(&longer) {
            *line = longer;
        } else {
            lines.push(c.into());
        }
    }
}

/// `text` as a dialog shows it, and how many characters it leaves out: no
/// formatting that spills into the rest of the dialog, no other control
/// characters, no pile of marks ([`MARKS`]), and at most [`LIMIT`] characters.
/// The marks left out are not counted.
fn shown_text(text: &str, single_line: bool) -> (String, usize) {
    let mut result = String::new();
    let (marks, invisible) = (
        NSCharacterSet::nonBaseCharacterSet(),
        NSCharacterSet::controlCharacterSet(),
    );
    // The last character that is neither, and how many marks it has.
    let (mut base, mut stacked) = (None, 0);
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
            c if marks.longCharacterIsMember(c.into()) => {
                if let Some(base) = base.take() {
                    stacked = own_marks(base, &marks);
                }
                stacked += 1;
                if stacked <= MARKS {
                    result.push(c);
                }
                continue;
            }
            // A joiner between two marks does not end the pile.
            c if invisible.longCharacterIsMember(c.into()) => {
                result.push(c);
                continue;
            }
            c => result.push(c),
        }
        (base, stacked) = (Some(c), 0);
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

/// Leave the first `most` lines of `text`; how many characters go, with the
/// line breaks.
fn cut_lines(text: &mut String, most: usize) -> usize {
    let Some((end, _)) = text.match_indices('\n').nth(most.saturating_sub(1)) else {
        return 0;
    };
    let omitted = text[end..].chars().count();
    text.truncate(end);
    omitted
}

/// The marks that are part of `c`.
fn own_marks(c: char, marks: &NSCharacterSet) -> usize {
    if c.is_ascii() {
        return 0;
    }
    let parts =
        NSString::from_str(c.encode_utf8(&mut [0; 4])).decomposedStringWithCanonicalMapping();
    let parts = parts.to_string();
    let own = parts
        .chars()
        .filter(|&c| marks.longCharacterIsMember(c.into()));
    own.count()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On lines of `width` characters.
    fn shown(host: &str, port: isize, most: usize, width: usize) -> String {
        PageOrigin::new("https", host.into(), port)
            .lines(most, |line| line.chars().count() <= width)
    }

    #[test]
    fn a_host_is_shown_whole_on_several_lines() {
        assert_eq!(shown("a.test", 0, 4, 40), "https://a.test");
        assert_eq!(shown("a.test", 8443, 4, 40), "https://a.test:8443");
        assert_eq!(
            shown("evil-firstbank.example", 8443, 4, 24),
            "https://evil-firstbank\n.example:8443"
        );
        assert_eq!(
            shown("evil-firstbank.example", 0, 4, 16),
            "https://\nevil-firstbank\n.example"
        );
        // The end of a label longer than a line is never on its own.
        assert_eq!(
            shown("the-evil-firstbank.test.", 0, 4, 12),
            "https://\nthe-evil-fir\nstbank.test."
        );
        assert_eq!(shown("", 0, 4, 1), "W\ne\nb\n \np\na\ng\ne");
    }

    #[test]
    fn a_long_host_loses_whole_labels_only() {
        let long = format!("accounts.bank.example.{}.evil.test", "x".repeat(50));
        let end = format!(".{}\n.evil.test", "x".repeat(50));
        assert_eq!(
            shown(&long, 0, 3, 51),
            format!("https://accounts.bank.example\n{end}")
        );
        assert_eq!(shown(&long, 0, 2, 51), format!("https://…\n{end}"));
        assert_eq!(shown(&long, 8443, 0, 51), format!("https://…\n{end}:8443"));
        // Never the last three, however few lines there are.
        let least = |host: &str| shown(host, 50000, 0, 100);
        assert_eq!(least("a.b.evil.co.uk"), "https://….evil.co.uk:50000");
        assert_eq!(least("a.b.evil.test."), "https://….b.evil.test.:50000");
        assert_eq!(
            least("bank.example.xn--mybnk-xqa.test.example"),
            "https://….xn--mybnk-xqa.test.example:50000"
        );
        for whole in [
            "evilabank.example",
            "login-mybank.example",
            "evil-firstbank.example",
            "www.evilabank.example",
            "xn--mybnk-xqa.example",
            "192.168.100.200",
            "[2001:db8::9abc:def0:1111:2222]",
        ] {
            assert_eq!(least(whole), format!("https://{whole}:50000"));
            let narrow = shown(whole, 50000, 0, 12);
            assert_eq!(narrow.replace('\n', ""), format!("https://{whole}:50000"));
        }
    }

    #[test]
    fn a_message_of_many_lines_is_cut() {
        let cut = |text: &str, most| {
            let mut text = text.to_owned();
            let omitted = cut_lines(&mut text, most);
            (text, omitted)
        };
        assert_eq!(cut("a\nb\nc", 3), ("a\nb\nc".into(), 0));
        assert_eq!(cut("a\nb\nc", 2), ("a\nb".into(), 2));
        assert_eq!(cut("a\nb\nc", usize::MAX), ("a\nb\nc".into(), 0));
        assert_eq!(cut(&"\n".repeat(9), 4), ("\n".repeat(3), 6));
    }

    #[test]
    fn marks_do_not_pile_up() {
        let piled = |mark: &str| shown_text(&format!("a{}b\u{301}", mark.repeat(500)), false);
        let most = "\u{300}".repeat(MARKS);
        assert_eq!(piled("\u{300}"), (format!("a{most}b\u{301}"), 0));
        // Enclosing marks, and joiners between them.
        assert_eq!(piled("\u{20dd}").0.matches('\u{20dd}').count(), MARKS);
        assert_eq!(piled("\u{300}\u{200d}").0.matches('\u{300}').count(), MARKS);
        let pairs = piled("\u{300}\u{34f}").0;
        assert_eq!(pairs.matches('\u{300}').count(), MARKS.div_ceil(2));
        // Those that are part of the character count, and no more than that
        // is added to it.
        assert_eq!(piled("").0, "ab\u{301}");
        let two = shown_text(&format!("\u{1fa}{}", "\u{301}".repeat(500)), false).0;
        assert_eq!(two, format!("\u{1fa}{}", "\u{301}".repeat(MARKS - 2)));
        // As people write.
        for text in ["Tiê\u{301}ng Việt", "นี่คือน้ำ", "שָׁלוֹם", "हिन्दी", "👩‍👩‍👧‍👦 🏴󠁧󠁢󠁥󠁮󠁧󠁿 ❤️"]
        {
            assert_eq!(shown_text(text, false).0, text);
        }
    }
}

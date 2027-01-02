//! Web views and log views (WS-1 Phase D, for the Appliance consumer).

use super::{
    Column, Element, ElementBuilder, ElementKind, IntoReactive, Scroll, Text, View, ViewNode,
};
use crate::protocol::{NavigationRequest, Prop, WebKeys, WebViewFailure};
use crate::reactive::signal;
use crate::runtime::{held, FocusHandle};
#[allow(unused_imports)]
use crate::style::{Align, Dim, Style};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Web view

/// Talks to a mounted [`WebView`]'s page: give it to
/// [`WebView::handle`], then [`post_message`](Self::post_message).
#[derive(Clone, Default)]
pub struct WebViewHandle(FocusHandle);

impl WebViewHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Send `message` to the page's script (`window.aluminium.onmessage`
    /// on every backend; see "Web view" in the contract). Returns `false`,
    /// sending nothing, while the web view is not mounted.
    ///
    /// Each view queues up to 1,024 messages or 16 MiB of UTF-8 text during
    /// ordinary loading and sign-in, even if the page never finishes loading.
    /// If the newest message would exceed either limit, the backend drops it
    /// and logs once. This method still returns `true`. A smaller message can
    /// fit later, so gaps are possible. Before sending large data, wait for
    /// a "ready" message from the page after it loads.
    ///
    /// Called while a scope is built
    /// ([`ThemeScope::new_with`](crate::ThemeScope::new_with)), it is sent at the
    /// scope's turn, after the views in front of it are mounted. Then `true`
    /// only means that it was taken: if there is no web view by then, it is
    /// dropped.
    pub fn post_message(&self, message: impl Into<String>) -> bool {
        let message = message.into();
        self.0
            .emit(move |id| crate::protocol::Mutation::PostWebMessage { id, message })
    }

    /// Load the page again: the one shown, or the one that failed to load
    /// or lost its process. The app's own load, as its URL is: never put
    /// to [`WebView::on_navigation`]. Returns `false`, doing nothing, while the web
    /// view is not mounted and on a backend without
    /// [`Capabilities::web_view_failures`](crate::Capabilities::web_view_failures).
    /// While a scope is built, `true` only means that it was taken, as for
    /// [`post_message`](Self::post_message).
    pub fn reload(&self) -> bool {
        self.0.emit_if(
            |caps| caps.web_view_failures,
            |id| crate::protocol::Mutation::ReloadWebView { id },
        )
    }
}

/// An embedded web page (WKWebView, WebKitGTK, WebView2). The app sets the
/// URL; navigations the page starts (links, forms, redirects, new-window
/// requests) ask [`on_navigation`](Self::on_navigation), and without one,
/// navigation in place is allowed and new windows are denied.
///
/// On a backend without
/// [`Capabilities::web_view`](crate::Capabilities::web_view) it shows the
/// URL as text instead (with a warning in debug builds).
pub struct WebView {
    el: Box<Element>,
    fallback: Option<Rc<dyn Fn() -> String>>,
}

impl WebView {
    /// A web view showing `url`. Takes a string, a closure or a signal: a
    /// new URL loads in place.
    pub fn new(url: impl IntoReactive<String>) -> Self {
        let url = url.into_reactive();
        if !super::chrome::supports(|c| c.web_view, "web_view", "a web view") {
            let read: Rc<dyn Fn() -> String> = match url {
                super::Reactive::Static(u) => Rc::new(move || u.clone()),
                super::Reactive::Dynamic(f) => f,
            };
            return Self {
                el: Box::new(Element::new(ElementKind::Column)),
                fallback: Some(read),
            };
        }
        let mut el = Box::new(Element::new(ElementKind::WebView));
        el.style.fills = crate::style::Fills::Rest;
        el.push_reactive(url, Prop::Url);
        Self { el, fallback: None }
    }

    /// Choose a download destination. Check the request's origin and trust
    /// before saving automatically. Without a handler the user is asked.
    pub fn on_download(mut self, f: impl Fn(crate::DownloadRequest) + 'static) -> Self {
        super::chrome::supports(|c| c.web_downloads, "web_downloads", "web downloads");
        self.download_config().handler = Some(Rc::new(f));
        self
    }
    /// Hear of downloads that the page asked for and that will not come:
    /// more at once than [`download_limits`](Self::download_limits) allows,
    /// or never started by the web engine (before macOS 27 it starts only
    /// the last that a page begins in one turn). They are collected: at most
    /// one call for each reason every 100 ms, with their count and the last
    /// one's address, to offer that file again. What the engine did not
    /// start is known about two seconds after it was asked for; rarely, it
    /// starts such a file later still, and [`on_download`](Self::on_download)
    /// hears of it.
    ///
    /// Without a handler each report is a line on stderr, and the user is
    /// told nothing. Closing or removing the view, or quitting, ends the
    /// reports still to come.
    pub fn on_downloads_missed(mut self, f: impl Fn(crate::DownloadsMissed) + 'static) -> Self {
        super::chrome::supports(|c| c.web_downloads, "web_downloads", "web downloads");
        self.download_config().missed = Some(Rc::new(f));
        self
    }
    pub fn download_limits(mut self, limits: crate::DownloadLimits) -> Self {
        self.download_config().limits = limits;
        self
    }
    pub fn download_strings(mut self, strings: crate::DownloadStrings) -> Self {
        self.download_config().strings = strings;
        self
    }
    pub(crate) fn download_config(&mut self) -> &mut crate::runtime::downloads::Settings {
        Rc::make_mut(self.el.handlers.web.get_or_insert_with(Default::default))
    }

    /// Decide each navigation the page starts: `true` allows it. Runs in
    /// the event's batch; the core answers the backend at once. The app's
    /// own loads (its URL, [`WebViewHandle::reload`]) and the toolkit's
    /// restarts after the page's process ended are not asked about.
    pub fn on_navigation<A: Into<crate::NavigationAnswer>>(
        mut self,
        f: impl Fn(&NavigationRequest) -> A + 'static,
    ) -> Self {
        self.download_config().navigation = Some(Rc::new(move |n| f(n).into()));
        self
    }

    /// Run `f` with the URL after each navigation completes.
    ///
    /// Keep the displayed address separate from the URL passed to
    /// [`WebView::new`]. Writing a changed address back to that input
    /// starts an app load and resets download panel counts and refusals.
    /// Each new web view starts with its own counts and decisions. To
    /// keep them, let approved new-window requests load in the current view.
    pub fn on_navigated(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_navigated = Some(Rc::new(f));
        self
    }

    /// Run `f` with the page's title when it changes.
    pub fn on_title_changed(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_title_changed = Some(Rc::new(f));
        self
    }

    /// Run `f` when a page cannot be loaded, or the process showing it
    /// ended and [`max_restarts`](Self::max_restarts) is used up: show
    /// something in the web view's place, or try again with
    /// [`WebViewHandle::reload`]. A navigation the app refused, or another
    /// one replaced, is no failure, and neither is a page the server
    /// answered with an HTTP error.
    ///
    /// Needs [`Capabilities::web_view_failures`](crate::Capabilities::web_view_failures);
    /// without it the core warns once and `f` never runs.
    pub fn on_load_failed(mut self, f: impl Fn(WebViewFailure) + 'static) -> Self {
        super::chrome::supports(
            |c| c.web_view_failures,
            "web_view_failures",
            "hearing of a web view's failures",
        );
        self.el.handlers.on_load_failed = Some(Rc::new(f));
        self
    }

    /// How many times in a row the web view starts its page again after
    /// the process showing it ended (a crash, or the system short of
    /// memory): 3 by default. After that, or at once with `0`, it stays
    /// blank and [`on_load_failed`](Self::on_load_failed) runs. The count
    /// begins again only after a page has loaded and stayed up a minute
    /// (a restart whose page never loads does not), with a new URL and
    /// with [`WebViewHandle::reload`]. A restart is never put to
    /// [`on_navigation`](Self::on_navigation).
    pub fn max_restarts(mut self, restarts: u32) -> Self {
        if super::chrome::supports(
            |c| c.web_view_failures,
            "web_view_failures",
            "a web view's restarts",
        ) {
            self.el.props.retain(|p| !matches!(p, Prop::MaxRestarts(_)));
            self.el.push_static_prop(Prop::MaxRestarts(restarts));
        }
        self
    }

    /// Who gets a key first that is pressed in the page: the app
    /// ([`WebKeys::AppFirst`], the default), so that its shortcuts work there,
    /// or the page ([`WebKeys::PageFirst`]), for one that is an app itself. What
    /// one types or edits with is the page's either way, and F6, which leaves
    /// the page, is not.
    ///
    /// What a page that is first does to the app's shortcuts while it has the
    /// focus:
    ///
    /// * **Windows:** all of them stop working there, also those that the page has
    ///   no use for: the shortcuts of menus and buttons, a `Cancel` button's
    ///   Escape, the standard Ctrl+W and Ctrl+Q, and Alt and the letters of the
    ///   menu bar. WebView2 does not say whether a page used a key. F10 reaches
    ///   the menu bar if the page leaves it unused, but not in the WinUI preview.
    ///   Once F6 has led out of the page all of them work again.
    /// * **macOS and Linux:** those stop working that the page uses, which is to
    ///   say cancels (`preventDefault`) or edits with. The app gets the others
    ///   after the page.
    ///
    /// Needs [`Capabilities::web_view_keys`](crate::Capabilities::web_view_keys),
    /// which iPad does not have; without it the core warns once and the platform
    /// decides.
    pub fn keys(mut self, keys: WebKeys) -> Self {
        // To ask for the default is to ask for nothing.
        let asked = keys != WebKeys::default();
        if !asked || super::chrome::supports(|c| c.web_view_keys, "web_view_keys", "a page's keys")
        {
            self.el.props.retain(|p| !matches!(p, Prop::WebKeys(_)));
            if asked {
                self.el.push_static_prop(Prop::WebKeys(keys));
            }
        }
        self
    }

    /// Run `f` with each message the page's script posts to the host
    /// (`window.aluminium.postMessage(text)`).
    pub fn on_message(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_message = Some(Rc::new(f));
        self
    }

    /// Bind `handle` to this web view, to post messages to its page.
    pub fn handle(mut self, handle: &WebViewHandle) -> Self {
        self.el.interaction.focus_handle = Some(handle.0.clone());
        self
    }
}
element_builder!(WebView);
style_methods!(WebView);

impl From<WebView> for View {
    fn from(web: WebView) -> View {
        match web.fallback {
            Some(url) => {
                let mut column = Column::new().child(Text::dynamic(move || url()).wrap());
                column.el_mut().style = web.el.style;
                column.into()
            }
            None => View {
                place: None,
                node: ViewNode::Element(web.el),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Log view

mod log_sender;
pub use log_sender::LogSender;

struct LogState {
    focus: FocusHandle,
    /// Where the log's [`LogSender`]s deliver. The mounted widget owns it
    /// too, through `focus`.
    receiver: Rc<log_sender::Receiver>,
}

impl Default for LogState {
    fn default() -> Self {
        let focus = FocusHandle::new();
        let receiver = log_sender::Receiver::new();
        focus.set_observer(receiver.clone());
        LogState { focus, receiver }
    }
}

/// Appends to a [`LogView`] on the UI thread. Cheap to clone; keep one
/// where the output is produced. For output produced on other threads,
/// make a [`LogSender`] with [`sender`](Self::sender).
#[derive(Clone, Default)]
pub struct LogHandle(Rc<LogState>);

impl LogHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// A [`LogSender`] for this log, to append from any thread. Works
    /// before the log's view is built and after it is gone (see there for
    /// what happens to the text). All of a log's senders share one queue.
    pub fn sender(&self) -> LogSender {
        self.0.receiver.sender()
    }

    /// Empty the log, and drop text its senders queued that has not been
    /// appended yet. While a scope is built, it waits as
    /// [`append`](Self::append) does.
    pub fn clear(&self) {
        if held::early() {
            let log = self.clone();
            return held::hold(move || log.clear());
        }
        self.0.receiver.discard();
        self.0.receiver.clear_shown(&self.0.focus);
    }

    /// Append `text` (include the `\n`s). Only the new text is sent, so a
    /// log of any length costs the same per append. Text appended before
    /// the view is built, or after its window closed, is kept (up to the
    /// last view's line cap) and shown by the next view built. While a scope
    /// is built ([`ThemeScope::new_with`](crate::ThemeScope::new_with)), it waits
    /// for the scope's turn, after the views in front of it are mounted.
    pub fn append(&self, text: impl Into<String>) {
        if held::early() {
            let (log, text) = (self.clone(), text.into());
            return held::hold(move || log.append(text));
        }
        let receiver = &self.0.receiver;
        if let Err(text) = receiver.show(&self.0.focus, text.into()) {
            receiver.keep(&text);
        }
    }
}

/// Drop the oldest lines of `text` beyond `max` (0: no cap). Returns
/// whether it dropped any.
fn trim_to_lines(text: &mut String, max: u32) -> bool {
    let max = max as usize;
    if max == 0 {
        return false;
    }
    let lines = text.split_inclusive('\n').count();
    if lines > max {
        let cut: usize = text
            .split_inclusive('\n')
            .take(lines - max)
            .map(str::len)
            .sum();
        text.drain(..cut);
    }
    lines > max
}

/// Read-only, monospaced, append-only text: build output, a server log.
/// Text arrives through its [`LogHandle`] with `AppendText`, never by
/// resending the whole text, and an optional line cap drops the oldest
/// lines. With [`follow_tail`](Self::follow_tail) the newest line stays in
/// view unless the user scrolls up.
///
/// Long lines wrap unless [`wrap(false)`](Self::wrap) keeps each on one
/// line and scrolls sideways.
///
/// Output produced on another thread (a child process's pipe, a PTY, a
/// build) goes through a [`LogSender`]: make it on the UI thread with
/// [`LogHandle::sender`] and move it to the worker. Its lines are
/// appended in the order it sent them, batched, a bounded amount per turn
/// of the UI's event loop. Once the view is destroyed, what it sends is
/// dropped.
///
/// The sender does not stop the worker. End what feeds the log where its
/// owner ends, with [`on_cleanup`](crate::on_cleanup): here the window's
/// content, so closing the window or quitting kills the child, which
/// closes its pipe and ends the thread. A worker that only checks
/// [`LogSender::is_alive`] between lines would outlive the window for as
/// long as the child prints nothing.
///
/// ```no_run
/// use aluminium_core::prelude::*;
/// use std::io::{BufRead, BufReader};
/// use std::process::{Command, Stdio};
///
/// fn console() -> Window {
///     Window::new("Console", || {
///         let log = LogHandle::new();
///         let sender = log.sender();
///         let mut child = Command::new("tail")
///             .args(["-f", "server.log"])
///             .stdout(Stdio::piped())
///             .spawn()
///             .expect("tail");
///         let out = child.stdout.take().expect("piped");
///         std::thread::spawn(move || {
///             // Ends when the child does: its pipe closes.
///             for line in BufReader::new(out).lines().map_while(Result::ok) {
///                 sender.append_line(line);
///             }
///         });
///         on_cleanup(move || {
///             let _ = child.kill();
///             let _ = child.wait(); // reap it
///         });
///         LogView::new(&log).max_lines(5_000).wrap(false).into()
///     })
/// }
/// ```
///
/// If the child should outlive the view (a console the user can close and
/// reopen), keep it and the [`LogHandle`] in the app's own state, and kill
/// it from there.
///
/// On a backend without
/// [`Capabilities::log_view`](crate::Capabilities::log_view) it is composed
/// from a scrolling monospaced label, which resends its text on each
/// append.
pub struct LogView {
    el: Box<Element>,
    handle: LogHandle,
    max_lines: u32,
    follow_tail: bool,
    wrap: bool,
    native: bool,
}

impl LogView {
    /// A log view fed by `handle`.
    pub fn new(handle: &LogHandle) -> Self {
        let native = super::chrome::supports(|c| c.log_view, "log_view", "a log view");
        let mut el = Box::new(Element::new(ElementKind::LogView));
        el.style.fills = crate::style::Fills::Rest;
        el.interaction.focus_handle = Some(handle.0.focus.clone());
        Self {
            el,
            handle: handle.clone(),
            max_lines: 0,
            follow_tail: true,
            wrap: true,
            native,
        }
    }

    /// Keep at most `lines` lines, dropping the oldest (0: no cap).
    pub fn max_lines(mut self, lines: u32) -> Self {
        self.max_lines = lines;
        self
    }

    /// Keep the newest line in view as text arrives (the default).
    pub fn follow_tail(mut self, follow: bool) -> Self {
        self.follow_tail = follow;
        self
    }

    /// Wrap long lines at the view's width (`true`, the default), or keep
    /// each line on one line and scroll sideways (`false`), as a terminal
    /// or a build log usually wants. Decided when the view is built.
    ///
    /// The composed fallback (no `Capabilities::log_view`) does not wrap
    /// either, but it only scrolls vertically, so it clips long lines.
    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }
}
element_builder!(LogView);
style_methods!(LogView);

impl From<LogView> for View {
    fn from(log: LogView) -> View {
        let LogView {
            mut el,
            handle,
            max_lines,
            follow_tail,
            wrap,
            native,
        } = log;
        let mut initial = handle.0.receiver.take_kept();
        trim_to_lines(&mut initial, max_lines);
        handle.0.receiver.built(max_lines, &initial);
        if !native {
            let text = signal(initial);
            handle.0.receiver.set_fallback(text, max_lines);
            let label =
                Text::dynamic(move || text.get()).font_family(crate::protocol::FontFamily::Mono);
            let mut scroll = Scroll::new(if wrap { label.wrap() } else { label });
            scroll.el_mut().style = el.style;
            // Bound for the senders, which follow the mounted widget.
            scroll.el_mut().interaction.focus_handle = el.interaction.focus_handle;
            return scroll.into();
        }
        el.push_static_prop(Prop::Text(initial));
        el.push_static_prop(Prop::MaxLines(max_lines));
        el.push_static_prop(Prop::FollowTail(follow_tail));
        el.push_static_prop(Prop::Wrap(wrap));
        View {
            place: None,
            node: ViewNode::Element(el),
        }
    }
}

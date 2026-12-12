//! Web views and log views (WS-1 Phase D, for the Appliance consumer).

use super::{
    Column, Element, ElementBuilder, ElementKind, IntoReactive, Scroll, Text, View, ViewNode,
};
use crate::protocol::{NavigationRequest, Prop};
use crate::reactive::{signal, Signal};
use crate::runtime::FocusHandle;
#[allow(unused_imports)]
use crate::style::{Align, Dim, Style};
use std::cell::RefCell;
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
    pub fn post_message(&self, message: impl Into<String>) -> bool {
        let message = message.into();
        self.0
            .emit(|id| crate::protocol::Mutation::PostWebMessage { id, message })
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
    el: Element,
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
                el: Element::new(ElementKind::Column),
                fallback: Some(read),
            };
        }
        let mut el = Element::new(ElementKind::WebView);
        el.style.flex_grow = 1.0;
        el.push_reactive(url, Prop::Url);
        Self { el, fallback: None }
    }

    /// Decide each navigation the page starts: `true` allows it. Runs in
    /// the event's batch; the core answers the backend at once.
    pub fn on_navigation(mut self, f: impl Fn(&NavigationRequest) -> bool + 'static) -> Self {
        self.el.handlers.on_navigation = Some(Rc::new(f));
        self
    }

    /// Run `f` with the URL after each navigation completes.
    pub fn on_navigated(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_navigated = Some(Rc::new(f));
        self
    }

    /// Run `f` with the page's title when it changes.
    pub fn on_title_changed(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_title_changed = Some(Rc::new(f));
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
                node: ViewNode::Element(Box::new(web.el)),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Log view

#[derive(Default)]
struct LogState {
    focus: FocusHandle,
    /// Text appended before the log view was built.
    pending: RefCell<String>,
    /// The composed fallback's text, on a backend without log views.
    fallback: RefCell<Option<(Signal<String>, u32)>>,
    /// The line cap of the last view built, applied to `pending` too, so a
    /// handle that outlives its view does not grow without bound.
    cap: std::cell::Cell<u32>,
}

/// Appends to a [`LogView`]. Cheap to clone; keep one where the output is
/// produced.
#[derive(Clone, Default)]
pub struct LogHandle(Rc<LogState>);

impl LogHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append `text` (include the `\n`s). Only the new text is sent, so a
    /// log of any length costs the same per append. Text appended before
    /// the view is built, or after its window closed, is kept (up to the
    /// last view's line cap) and shown by the next view built.
    pub fn append(&self, text: impl Into<String>) {
        let text = text.into();
        let fallback = *self.0.fallback.borrow();
        if let Some((sig, max)) = fallback {
            let shown = sig.try_update(|all| {
                all.push_str(&text);
                trim_to_lines(all, max);
            });
            if shown.is_ok() {
                return;
            }
            // The fallback view's window closed: keep the text instead.
            *self.0.fallback.borrow_mut() = None;
        }
        if !self
            .0
            .focus
            .emit(|id| crate::protocol::Mutation::AppendText {
                id,
                text: text.clone(),
            })
        {
            let mut pending = self.0.pending.borrow_mut();
            pending.push_str(&text);
            trim_to_lines(&mut pending, self.0.cap.get());
        }
    }
}

/// Drop the oldest lines of `text` beyond `max` (0: no cap).
fn trim_to_lines(text: &mut String, max: u32) {
    let max = max as usize;
    if max == 0 {
        return;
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
}

/// Read-only, monospaced, append-only text: build output, a server log.
/// Text arrives through its [`LogHandle`] with `AppendText`, never by
/// resending the whole text, and an optional line cap drops the oldest
/// lines. With [`follow_tail`](Self::follow_tail) the newest line stays in
/// view unless the user scrolls up.
///
/// On a backend without
/// [`Capabilities::log_view`](crate::Capabilities::log_view) it is composed
/// from a scrolling monospaced label, which resends its text on each
/// append.
pub struct LogView {
    el: Element,
    handle: LogHandle,
    max_lines: u32,
    follow_tail: bool,
    native: bool,
}

impl LogView {
    /// A log view fed by `handle`.
    pub fn new(handle: &LogHandle) -> Self {
        let native = super::chrome::supports(|c| c.log_view, "log_view", "a log view");
        let mut el = Element::new(ElementKind::LogView);
        el.style.flex_grow = 1.0;
        el.interaction.focus_handle = Some(handle.0.focus.clone());
        Self {
            el,
            handle: handle.clone(),
            max_lines: 0,
            follow_tail: true,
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
            native,
        } = log;
        let mut initial = std::mem::take(&mut *handle.0.pending.borrow_mut());
        trim_to_lines(&mut initial, max_lines);
        handle.0.cap.set(max_lines);
        if !native {
            let text = signal(initial);
            *handle.0.fallback.borrow_mut() = Some((text, max_lines));
            let mut scroll = Scroll::new(
                Text::dynamic(move || text.get())
                    .font_family(crate::protocol::FontFamily::Mono)
                    .wrap(),
            );
            scroll.el_mut().style = el.style;
            return scroll.into();
        }
        el.push_static_prop(Prop::Text(initial));
        el.push_static_prop(Prop::MaxLines(max_lines));
        el.push_static_prop(Prop::FollowTail(follow_tail));
        View {
            node: ViewNode::Element(Box::new(el)),
        }
    }
}

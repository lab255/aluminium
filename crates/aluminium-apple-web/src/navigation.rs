//! The navigations of a web view: which the backend started itself, and
//! which wait for the core's decision.

use std::collections::{HashMap, VecDeque};

use aluminium_core::protocol::{NavigationKind, NavigationRequest, WidgetId};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::Message;
use objc2_foundation::{NSURLRequest, NSURL};
use objc2_web_kit::{WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationType};

use crate::{page_text, WKWebView};

/// WebKit's decision handler for a navigation. It must be called once.
pub type DecisionHandler = RcBlock<dyn Fn(WKNavigationActionPolicy)>;

/// A navigation WebKit asks about. WebKit requires an answer to each:
/// [`allow`](Self::allow), [`cancel`](Self::cancel), or, through
/// [`Navigations::ask`], the core's.
///
/// An answer can make WebKit call the delegate at once, so give it holding no
/// borrow of the backend's state.
#[must_use = "WebKit waits for the answer"]
pub struct NavigationAsk {
    /// `None` for `window.open`, which WebKit asks about synchronously and
    /// which is always refused to WebKit.
    handler: Option<DecisionHandler>,
    pub(crate) action: Retained<WKNavigationAction>,
    new_window: bool,
    subframe: bool,
    navigation_type: WKNavigationType,
    request: Retained<NSURLRequest>,
}

impl NavigationAsk {
    /// WebKit asks about a navigation (`handler` set) or a new window
    /// (`window.open`, no handler).
    pub fn new(action: &WKNavigationAction, handler: Option<DecisionHandler>) -> Self {
        // SAFETY: plain property reads; the action is a main-thread object.
        let (target_main, request, navigation_type) = unsafe {
            (
                action.targetFrame().map(|f| f.isMainFrame()),
                action.request(),
                action.navigationType(),
            )
        };
        Self {
            // No target frame: the page wants a new window.
            new_window: handler.is_none() || target_main.is_none(),
            subframe: target_main == Some(false) && handler.is_some(),
            handler,
            action: action.retain(),
            navigation_type,
            request,
        }
    }

    /// The navigation of an iframe, which loads without asking.
    pub fn is_subframe(&self) -> bool {
        self.subframe
    }

    pub fn download(self) {
        self.answer(WKNavigationActionPolicy::Download);
    }

    pub fn allow(self) {
        self.answer(WKNavigationActionPolicy::Allow);
    }

    pub fn cancel(self) {
        self.answer(WKNavigationActionPolicy::Cancel);
    }

    fn answer(self, policy: WKNavigationActionPolicy) {
        if let Some(handler) = self.handler {
            handler.call((policy,));
        }
    }

    fn url(&self) -> String {
        self.request
            .URL()
            .map(|u| url_string(&u))
            .unwrap_or_default()
    }

    fn kind(&self, provisional: bool) -> NavigationKind {
        match self.navigation_type {
            WKNavigationType::LinkActivated => NavigationKind::LinkActivated,
            WKNavigationType::FormSubmitted | WKNavigationType::FormResubmitted => {
                NavigationKind::FormSubmitted
            }
            WKNavigationType::BackForward => NavigationKind::BackForward,
            WKNavigationType::Reload => NavigationKind::Reload,
            _ if provisional => NavigationKind::Redirect,
            _ => NavigationKind::Other,
        }
    }
}

/// One web view's navigations.
#[derive(Default)]
pub struct Navigations {
    /// Waiting for the core's decision, by id.
    held: HashMap<u64, NavigationAsk>,
    last: u64,
    /// URLs of main-frame loads this backend started (the app's `Url`s,
    /// and new-window requests the core allowed), oldest first.
    expected: VecDeque<String>,
    refused: u32,
}

impl Navigations {
    /// The backend is about to load `url` itself. The navigation to it loads
    /// without asking; it also retires the older ones, which a newer load
    /// superseded.
    pub fn expect(&mut self, url: &NSURL) {
        self.expected.push_back(url_string(url));
    }

    /// None of the loads expected will come.
    pub fn expect_none(&mut self) {
        self.expected.clear();
    }

    /// Hold `ask` for the core and return the question to send it, or, for a
    /// load the backend started, return `ask` to [allow](NavigationAsk::allow).
    /// `provisional`: a main-frame navigation has started and not committed.
    pub fn ask(
        &mut self,
        id: WidgetId,
        ask: NavigationAsk,
        provisional: bool,
    ) -> Result<NavigationRequest, NavigationAsk> {
        let url = ask.url();
        if !ask.new_window {
            if let Some(index) = self.expected.iter().position(|u| same_url(u, &url)) {
                self.expected.drain(..=index);
                return Err(ask);
            }
        }
        self.last += 1;
        let request = NavigationRequest::new(id, self.last, url)
            .kind(ask.kind(provisional))
            .new_window(ask.new_window);
        self.held.insert(self.last, ask);
        Ok(request)
    }

    /// Take back a navigation the core did not decide.
    pub fn take(&mut self, navigation: u64) -> Option<NavigationAsk> {
        self.held.remove(&navigation)
    }

    /// The core's decision; `None` for a navigation that is not held.
    pub fn decide(&mut self, navigation: u64, allow: bool) -> Option<Decided> {
        let ask = self.held.remove(&navigation)?;
        if !allow {
            self.refused += 1;
        } else if ask.new_window {
            // It loads in this view instead: this load is the backend's own,
            // so it is not asked about again.
            if let Some(url) = ask.request.URL() {
                self.expect(&url);
            }
        }
        Some(Decided { ask, allow })
    }

    /// How many of the page's navigations the core refused.
    pub fn refused(&self) -> u32 {
        self.refused
    }

    /// Cancel what is still held: the view is going away.
    pub fn cancel_all(&mut self) {
        for (_, ask) in self.held.drain() {
            ask.cancel();
        }
    }
}

/// A navigation with the core's decision, to be carried out.
#[must_use = "WebKit waits for the answer"]
pub struct Decided {
    ask: NavigationAsk,
    allow: bool,
}

impl Decided {
    /// Tell WebKit. A web view never opens a window: an allowed request for
    /// one is cancelled and its URL loaded in `view`. As with
    /// [`NavigationAsk`], hold no borrow of the backend's state.
    pub fn carry_out(self, view: &WKWebView) {
        let Self { ask, allow } = self;
        if ask.new_window {
            let request = allow.then(|| ask.request.clone());
            ask.cancel();
            if let Some(request) = request {
                // SAFETY: loading a request; the view is a main-thread object.
                unsafe { view.loadRequest(&request) };
            }
        } else if allow {
            ask.allow();
        } else {
            ask.cancel();
        }
    }
}

/// Start loading `url` in the main frame of `view`; WebKit's navigation for it.
pub fn load(view: &WKWebView, url: &NSURL) -> Option<Retained<WKNavigation>> {
    // SAFETY: loading a request on the main thread; a file URL gets
    // read access to its own directory, as a page needs for its
    // stylesheets, images and links next to it.
    unsafe {
        if url.isFileURL() {
            let directory = url
                .URLByDeletingLastPathComponent()
                .unwrap_or_else(|| url.retain());
            view.loadFileURL_allowingReadAccessToURL(url, &directory)
        } else {
            view.loadRequest(&NSURLRequest::requestWithURL(url))
        }
    }
}

/// `url`'s absolute string.
pub fn url_string(url: &NSURL) -> String {
    url.absoluteString()
        .map(|s| page_text(&s))
        .unwrap_or_default()
}

/// Whether two absolute URLs name the same page, as WebKit reports a
/// URL it was given: the scheme and host compared without case
/// (`http://LOCALHOST` loads as `http://localhost`), a default port
/// dropped, and an empty path as `/` (`https://host` loads as
/// `https://host/`). Paths, queries and fragments must match exactly.
pub fn same_url(a: &str, b: &str) -> bool {
    canonical_url(a) == canonical_url(b)
}

/// `url` with the parts [`same_url`] ignores normalized.
fn canonical_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // User info keeps its case; the host and port do not have any.
    let (user, host) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, authority),
    };
    let mut host = host.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" | "ws" => Some(":80"),
        "https" | "wss" => Some(":443"),
        _ => None,
    };
    if let Some(port) = default_port {
        if let Some(stripped) = host.strip_suffix(port) {
            host = stripped.to_string();
        }
    }
    let path = if tail.is_empty() || tail.starts_with(['?', '#']) {
        format!("/{tail}")
    } else {
        tail.to_string()
    };
    match user {
        Some(user) => format!("{scheme}://{user}@{host}{path}"),
        None => format!("{scheme}://{host}{path}"),
    }
}

#[cfg(test)]
mod tests {
    use super::same_url;

    #[test]
    fn host_urls_match_as_webkit_reports_them() {
        assert!(same_url(
            "http://LOCALHOST:8080/dashboard",
            "http://localhost:8080/dashboard"
        ));
        assert!(same_url("HTTPS://Example.COM", "https://example.com/"));
        assert!(same_url(
            "https://example.com:443/a",
            "https://example.com/a"
        ));
        assert!(same_url(
            "http://example.com?q=1",
            "http://example.com/?q=1"
        ));
        assert!(same_url("file:///tmp/a.html", "file:///tmp/a.html"));
        // Paths, queries and fragments keep their case and slashes.
        assert!(!same_url("http://host/Dashboard", "http://host/dashboard"));
        assert!(!same_url("http://host/a/", "http://host/a"));
        assert!(!same_url("http://host/a?Q=1", "http://host/a?q=1"));
        assert!(!same_url("http://host:8080/", "http://host/"));
    }
}

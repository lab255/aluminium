//! `WidgetKind::WebView` on WebKitGTK 6.0, behind the default `webkit`
//! feature. Without it [`AVAILABLE`] is false, `web_view` is declared off
//! and the core shows the URL as a label.
//!
//! **Navigation policy.** The page the app sets with `Url` loads without
//! asking: its URL is queued as expected, and the policy request for it
//! (WebKit asks for the app's own loads too) is allowed. WebKit lowercases
//! the scheme and host and drops a default port, so both sides are
//! compared in that form ([`normalize`]); a newer expected load retires
//! the older ones it superseded. Every other navigation (a link, a form, a
//! redirect, a script, back or forward) is held — `decide-policy` keeps
//! its `WebKitPolicyDecision` and returns `TRUE` — while the core is asked
//! with `NavigationRequested`; its `DecideNavigation`, in that event's
//! batch, uses or ignores the decision. A request the core leaves
//! unanswered (the web view was destroyed) is ignored.
//!
//! WebKitGTK's policy API does not say which frame a navigation targets,
//! so unlike AppKit an iframe's navigation is asked about as well.
//!
//! **New windows.** `target="_blank"` and `window.open` arrive as a
//! new-window policy request and are asked about with `new_window: true`.
//! WebKit's decision is always ignored, so WebKit never opens a window (and
//! `create` is never reached; its handler returns no view regardless). If
//! the core allows the request, its URL loads in this view, as an expected
//! load.
//!
//! **Reports.** A committed load reports `WebViewNavigated` with the view's
//! URL, and a title change reports `WebViewTitleChanged` (the empty title
//! of a page without one is not a change from no title). Reports raised
//! while a batch is applied go out after it.
//!
//! **Messages.** A user script, injected at document start into the main
//! frame of every page, defines `window.aluminium`; its `postMessage`
//! goes to the `aluminium` script message handler and becomes
//! `WebViewMessage`. `PostWebMessage` evaluates `onmessage(message)` in the
//! page. Messages wait while a load is under way, delivered in order when
//! it finishes, and for the app's own `Url` loads that means the page the
//! newest load brings, never the page being left: the view counts the
//! loads it started that have not started yet, and only a load finishing
//! with none outstanding delivers. A load that fails with none outstanding
//! drops the waiting messages, so they never reach a later page.
//!
//! **Focus and keys.** The view takes focus when clicked (WebKit grabs
//! it) and keeps it; it is not reported focused, as the contract's
//! focusable kinds do not include it. Keyboard dispatch leaves typing,
//! editing keys, Space and Return to it (see `keys`).
//!
//! **Accessibility.** The view is built with the `Document` role, which
//! AT-SPI shows as a document frame: the contract's `WebArea`. The page's
//! own tree is WebKit's.

/// Whether this build can show web views.
pub(crate) const AVAILABLE: bool = cfg!(feature = "webkit");

#[cfg(feature = "webkit")]
pub(crate) use imp::*;

/// `s` as a JavaScript string literal: JSON escaping, plus the two line
/// separators JSON allows raw but JavaScript source does not.
#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
pub(crate) fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A URL in the form WebKit reports it: scheme and host lowercased, a
/// default port dropped, and an empty path of a hierarchical URL as `/`.
/// The rest (path, query, fragment) is compared as given.
#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
pub(crate) fn normalize(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once(':') else {
        return url.to_owned();
    };
    let scheme = scheme.to_ascii_lowercase();
    let Some(after) = rest.strip_prefix("//") else {
        return format!("{scheme}:{rest}");
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (authority, tail) = after.split_at(end);
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, authority),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            (host, Some(port))
        }
        _ => (hostport, None),
    };
    let default_port = match scheme.as_str() {
        "http" | "ws" => Some("80"),
        "https" | "wss" => Some("443"),
        "ftp" => Some("21"),
        _ => None,
    };
    let port = port.filter(|p| Some(*p) != default_port);
    let mut out = format!("{scheme}://");
    if let Some(user) = userinfo {
        out.push_str(user);
        out.push('@');
    }
    out.push_str(&host.to_ascii_lowercase());
    if let Some(port) = port {
        out.push(':');
        out.push_str(port);
    }
    if !tail.starts_with('/') {
        out.push('/');
    }
    out.push_str(tail);
    out
}

/// `url` without its fragment.
#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
pub(crate) fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(base, _)| base)
}

#[cfg(feature = "webkit")]
mod imp {
    use super::super::{dispatch, Shared};
    use super::{js_string, normalize, without_fragment};
    use aluminium_core::protocol::{Event, NavigationKind, NavigationRequest, WidgetId};
    use gtk4::gio;
    use gtk4::glib;
    use gtk4::prelude::*;
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::rc::{Rc, Weak};
    use webkit6::prelude::*;

    /// The script message handler: `window.webkit.messageHandlers.<it>`.
    const HANDLER: &str = "aluminium";

    /// Defines `window.aluminium` before the page's own scripts run.
    const BRIDGE: &str = r#"(function () {
  if (window.aluminium) { return; }
  var handler = window.webkit.messageHandlers.aluminium;
  window.aluminium = {
    onmessage: null,
    postMessage: function (message) { handler.postMessage(String(message)); }
  };
})();"#;

    /// A navigation held until the core decides it.
    struct Held {
        decision: webkit6::PolicyDecision,
        new_window: bool,
        url: String,
    }

    /// A web view's navigation and message state.
    #[derive(Default)]
    pub(crate) struct WebState {
        held: HashMap<u64, Held>,
        next_navigation: u64,
        /// Normalized URLs of loads this backend started (the app's `Url`s
        /// and allowed new-window requests), oldest first.
        expected: VecDeque<String>,
        /// Loads this backend started that WebKit has not started yet.
        awaiting_start: u32,
        /// A load has started and not finished.
        loading: bool,
        /// Messages waiting for the page to finish loading, in order.
        queued: Vec<String>,
        /// The title last reported.
        title: String,
        /// Messages dropped because their load failed (for tests).
        pub(crate) dropped: usize,
    }

    pub(crate) struct WebView {
        pub(crate) view: webkit6::WebView,
        pub(crate) state: Rc<RefCell<WebState>>,
    }

    impl WebView {
        pub(crate) fn new(shared: &Rc<Shared>, id: WidgetId) -> Self {
            let manager = webkit6::UserContentManager::new();
            manager.add_script(&webkit6::UserScript::new(
                BRIDGE,
                webkit6::UserContentInjectedFrames::TopFrame,
                webkit6::UserScriptInjectionTime::Start,
                &[],
                &[],
            ));
            manager.register_script_message_handler(HANDLER, None);
            let view: webkit6::WebView = glib::Object::builder()
                .property("user-content-manager", &manager)
                .property("accessible-role", gtk4::AccessibleRole::Document)
                .build();
            let state = Rc::new(RefCell::new(WebState::default()));

            let weak = Rc::downgrade(shared);
            manager.connect_script_message_received(Some(HANDLER), move |_, value| {
                let message = value.to_str().to_string();
                send(&weak, Event::WebViewMessage { id, message });
            });

            let (weak, st) = (Rc::downgrade(shared), state.clone());
            view.connect_decide_policy(move |view, decision, kind| {
                decide_policy(&weak, &st, id, view, decision, kind)
            });
            // Never a new view: allowed new-window requests load here.
            view.connect_create(|_, _| None);

            let (weak, st) = (Rc::downgrade(shared), state.clone());
            view.connect_load_changed(move |view, event| {
                load_changed(&weak, &st, id, view, event);
            });
            let st = state.clone();
            view.connect_load_failed(move |_, _, uri, error| {
                let mut state = st.borrow_mut();
                if state.awaiting_start == 0 && !state.queued.is_empty() {
                    eprintln!(
                        "aluminium-gtk: web view {id}: loading {uri:?} failed ({error}); \
                         dropping {} queued message(s)",
                        state.queued.len()
                    );
                    state.dropped += state.queued.len();
                    state.queued.clear();
                }
                // WebKit's own error page.
                false
            });
            let (weak, st) = (Rc::downgrade(shared), state.clone());
            view.connect_title_notify(move |view| {
                let title = view.title().map(|t| t.to_string()).unwrap_or_default();
                {
                    let mut state = st.borrow_mut();
                    if state.title == title {
                        return;
                    }
                    state.title = title.clone();
                }
                send(&weak, Event::WebViewTitleChanged { id, title });
            });
            WebView { view, state }
        }

        /// `Prop::Url`: the app's own load, which is not asked about.
        pub(crate) fn load(&self, url: &str) {
            let current = self.view.uri().map(|u| u.to_string()).unwrap_or_default();
            {
                let mut state = self.state.borrow_mut();
                state.expected.push_back(normalize(url));
                // A same-document load (only the fragment changes) starts
                // no load; one that does, delays messages until it is in.
                let same_document = url.contains('#')
                    && !current.is_empty()
                    && normalize(without_fragment(url)) == normalize(without_fragment(&current));
                if !same_document {
                    state.awaiting_start += 1;
                }
            }
            self.view.load_uri(url);
        }

        /// `Mutation::PostWebMessage`.
        pub(crate) fn post(&self, message: String) {
            let ready = {
                let mut state = self.state.borrow_mut();
                let ready = state.awaiting_start == 0 && !state.loading;
                if !ready {
                    state.queued.push(message.clone());
                }
                ready
            };
            if ready {
                deliver(&self.view, &message);
            }
        }

        /// `Mutation::DecideNavigation`.
        pub(crate) fn decide(&self, navigation: u64, allow: bool) {
            let held = self.state.borrow_mut().held.remove(&navigation);
            let Some(held) = held else {
                debug_assert!(
                    false,
                    "DecideNavigation for unknown navigation {navigation}"
                );
                return;
            };
            if held.new_window {
                held.decision.ignore();
                if allow {
                    self.load(&held.url);
                }
            } else if allow {
                held.decision.use_();
            } else {
                held.decision.ignore();
            }
        }

        /// The URL the view shows.
        pub(crate) fn uri(&self) -> Option<String> {
            self.view.uri().map(|u| u.to_string())
        }

        /// Messages dropped with a failed load.
        pub(crate) fn dropped(&self) -> usize {
            self.state.borrow().dropped
        }

        /// Called on `Destroy`: answer every held navigation with a refusal,
        /// so WebKit is not left waiting.
        pub(crate) fn destroy(&self) {
            let held: Vec<Held> = self
                .state
                .borrow_mut()
                .held
                .drain()
                .map(|(_, h)| h)
                .collect();
            for held in held {
                held.decision.ignore();
            }
            self.view.stop_loading();
        }

        /// Evaluate `script` in the page; `done` gets its result as a
        /// string (or the JavaScript error).
        pub(crate) fn evaluate(
            &self,
            script: &str,
            done: impl FnOnce(Result<String, String>) + 'static,
        ) {
            self.view.evaluate_javascript(
                script,
                None,
                None,
                None::<&gio::Cancellable>,
                move |result| {
                    done(
                        result
                            .map(|value| value.to_str().to_string())
                            .map_err(|e| e.to_string()),
                    )
                },
            );
        }
    }

    /// Call `window.aluminium.onmessage(message)` in the page, if set.
    fn deliver(view: &webkit6::WebView, message: &str) {
        let script = format!(
            "(function (m) {{ var a = window.aluminium; \
             if (a && typeof a.onmessage === 'function') {{ a.onmessage(m); }} }})({});",
            js_string(message)
        );
        view.evaluate_javascript(&script, None, None, None::<&gio::Cancellable>, |result| {
            if let Err(error) = result {
                eprintln!("aluminium-gtk: delivering a web message failed: {error}");
            }
        });
    }

    /// Dispatch now, or after the batch being applied.
    fn send(shared: &Weak<Shared>, event: Event) {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        if shared.suppress.get() {
            shared
                .after_batch
                .borrow_mut()
                .push(Box::new(move |shared| dispatch(shared, event)));
        } else {
            dispatch(&shared, event);
        }
    }

    fn load_changed(
        shared: &Weak<Shared>,
        state: &Rc<RefCell<WebState>>,
        id: WidgetId,
        view: &webkit6::WebView,
        event: webkit6::LoadEvent,
    ) {
        match event {
            webkit6::LoadEvent::Started => {
                let mut state = state.borrow_mut();
                state.awaiting_start = state.awaiting_start.saturating_sub(1);
                state.loading = true;
            }
            webkit6::LoadEvent::Committed => {
                let url = view.uri().map(|u| u.to_string()).unwrap_or_default();
                send(shared, Event::WebViewNavigated { id, url });
            }
            webkit6::LoadEvent::Finished => {
                let queued = {
                    let mut state = state.borrow_mut();
                    state.loading = false;
                    if state.awaiting_start == 0 {
                        std::mem::take(&mut state.queued)
                    } else {
                        Vec::new()
                    }
                };
                for message in queued {
                    deliver(view, &message);
                }
            }
            _ => {}
        }
    }

    fn navigation_kind(action: &webkit6::NavigationAction) -> NavigationKind {
        if action.is_redirect() {
            return NavigationKind::Redirect;
        }
        match action.navigation_type() {
            webkit6::NavigationType::LinkClicked => NavigationKind::LinkActivated,
            webkit6::NavigationType::FormSubmitted | webkit6::NavigationType::FormResubmitted => {
                NavigationKind::FormSubmitted
            }
            webkit6::NavigationType::BackForward => NavigationKind::BackForward,
            webkit6::NavigationType::Reload => NavigationKind::Reload,
            _ => NavigationKind::Other,
        }
    }

    fn decide_policy(
        shared: &Weak<Shared>,
        state: &Rc<RefCell<WebState>>,
        id: WidgetId,
        _view: &webkit6::WebView,
        decision: &webkit6::PolicyDecision,
        kind: webkit6::PolicyDecisionType,
    ) -> bool {
        let new_window = match kind {
            webkit6::PolicyDecisionType::NavigationAction => false,
            webkit6::PolicyDecisionType::NewWindowAction => true,
            // Responses (downloads, MIME types): WebKit's default.
            _ => return false,
        };
        let Some(navigation) = decision.downcast_ref::<webkit6::NavigationPolicyDecision>() else {
            return false;
        };
        let Some(action) = navigation.navigation_action() else {
            return false;
        };
        let url = action
            .request()
            .and_then(|r| r.uri())
            .map(|u| u.to_string())
            .unwrap_or_default();
        let kind = navigation_kind(&action);
        if !new_window {
            // The app's own load: allowed, and older expected loads go
            // with it.
            let mut st = state.borrow_mut();
            let wanted = normalize(&url);
            if let Some(at) = st.expected.iter().position(|e| *e == wanted) {
                st.expected.drain(..=at);
                drop(st);
                decision.use_();
                return true;
            }
        }
        let Some(shared) = shared.upgrade() else {
            decision.ignore();
            return true;
        };
        let request = {
            let mut st = state.borrow_mut();
            st.next_navigation += 1;
            let navigation = st.next_navigation;
            st.held.insert(
                navigation,
                Held {
                    decision: decision.clone(),
                    new_window,
                    url: url.clone(),
                },
            );
            NavigationRequest::new(id, navigation, url)
                .kind(kind)
                .new_window(new_window)
        };
        let navigation = request.navigation;
        let st = state.clone();
        let ask = move |shared: &Rc<Shared>| {
            dispatch(shared, Event::NavigationRequested(request));
            // Unanswered (the web view went with the reply): refused.
            if let Some(held) = st.borrow_mut().held.remove(&navigation) {
                held.decision.ignore();
            }
        };
        if shared.suppress.get() {
            shared.after_batch.borrow_mut().push(Box::new(ask));
        } else {
            ask(&shared);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_compare_as_webkit_reports_them() {
        assert_eq!(
            normalize("HTTP://LOCALHOST:8080/Dash"),
            "http://localhost:8080/Dash"
        );
        assert_eq!(normalize("http://Example.com:80"), "http://example.com/");
        assert_eq!(normalize("https://a.b:443/x?q=1#f"), "https://a.b/x?q=1#f");
        assert_eq!(normalize("http://h?q"), "http://h/?q");
        assert_eq!(normalize("file:///tmp/A.html"), "file:///tmp/A.html");
        assert_eq!(normalize("about:blank"), "about:blank");
        assert_eq!(normalize("DATA:text/html,Hi"), "data:text/html,Hi");
        // The path keeps its case: it is meaningful.
        assert_ne!(normalize("http://h/a"), normalize("http://h/A"));
    }

    #[test]
    fn js_strings_escape_quotes_newlines_and_separators() {
        assert_eq!(js_string("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert_eq!(js_string("\u{2028}"), "\"\\u2028\"");
        assert_eq!(js_string("\u{1}"), "\"\\u0001\"");
    }

    #[test]
    fn a_fragment_is_dropped_for_same_document_checks() {
        assert_eq!(without_fragment("http://h/p#x"), "http://h/p");
        assert_eq!(without_fragment("http://h/p"), "http://h/p");
    }
}

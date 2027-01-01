//! `WidgetKind::WebView` on WebKitGTK 6.0, behind the default `webkit`
//! feature. Without it [`AVAILABLE`] is false, `web_view` is declared off
//! and the core shows the URL as a label.
//!
//! **Navigation policy.** The page the app sets with `Url` loads without
//! asking: its URL is queued as expected, and the policy request for it
//! (WebKit asks for the app's own loads too) is allowed. Both sides are
//! compared as WebKit's own URL parser normalizes them ([`normalize`]:
//! case, default ports, dot segments, an empty path, encoding); a newer
//! expected load retires the older ones it superseded. Every other navigation (a link, a form, a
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
//! newest load brings, never the page being left. [`Loads`] keeps the
//! newest load it started until WebKit starts it (a newer one supersedes
//! it, whether or not WebKit ever started the older one), and only a load
//! finishing with none outstanding delivers (WebKit finishes a load it
//! superseded mid-way, before starting the newer one). A load of the
//! committed document with another fragment starts no load: it is
//! recognized against the committed document's URL (not the view's URI,
//! which shows a provisional load's), and it retires any load it
//! superseded. A load that fails with none outstanding drops the waiting
//! messages, so they never reach WebKit's error page or a later page.
//!
//! **What the page received (test driver only).** Under the test driver
//! a second script message handler, `aluminiumReceived`, is registered:
//! the delivery script reports each message to it as the page's bridge
//! takes it, before calling `onmessage`, and the backend logs it for
//! `GtkTestDriver::page_messages` (as AppKit does). An app never gets the
//! handler.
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

/// `url` with every non-ASCII character percent-encoded as UTF-8, as
/// WebKit's URL parser encodes it in a path, query or fragment.
#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
pub(crate) fn encode_non_ascii(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Which page waiting messages are for: the loads this backend started
/// and WebKit's load events, as plain state (WebKit-free, so every trace
/// is unit-tested). URLs are normalized.
#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
#[derive(Default)]
pub(crate) struct Loads {
    /// The newest load this backend started, until WebKit starts it. A
    /// newer load replaces it: WebKit may drop a load it superseded
    /// without ever starting it (or reporting anything for it).
    outstanding: Option<Outstanding>,
    /// The request matched by policy and the main resource WebKit started,
    /// both before redirects.
    requested_url: Option<String>,
    main_request: Option<String>,
    /// A load has started and not finished.
    loading: bool,
    /// The app went back to a part of the page shown while a load was under
    /// way: messages posted since are for that page.
    returned: bool,
    /// The URL of the document WebKit last committed (or moved to within
    /// itself), which the view's URI is not while a load is provisional.
    committed: String,
}

#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
struct Outstanding {
    url: String,
    /// Its navigation policy request has been allowed: the next load
    /// WebKit starts is this one. (The view's URI at `Started` is no
    /// guide: after a superseded load it can still be the old page's.)
    decided: bool,
}

#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
impl Loads {
    /// The app loads `url`. A URL that differs from the committed
    /// document's only by its fragment is a same-document navigation:
    /// WebKit starts no load for it, and it retires any load it
    /// superseded. Any other URL is outstanding until WebKit starts it,
    /// in place of any older one.
    pub(crate) fn request(&mut self, url: &str) {
        let same_document = url.contains('#')
            && !self.committed.is_empty()
            && without_fragment(url) == without_fragment(&self.committed);
        self.returned = same_document && self.loading;
        self.outstanding = (!same_document).then(|| Outstanding {
            url: url.to_owned(),
            decided: false,
        });
    }

    /// WebKit's policy request for the app's load of `url` was allowed.
    pub(crate) fn allowed(&mut self, url: &str) {
        if let Some(outstanding) = self.outstanding.as_mut() {
            if outstanding.url == url {
                outstanding.decided = true;
            }
        }
    }

    /// `LoadEvent::Started`.
    pub(crate) fn started(&mut self) -> bool {
        self.main_request = None;
        self.requested_url = self.outstanding.take_if(|r| r.decided).map(|r| r.url);
        self.loading = true;
        self.returned = false;
        self.requested_url.is_some()
    }

    /// A redirect counts as the app's only when its initial main resource
    /// matches the app request. For a direct load the final URL suffices.
    fn confirmed(&self, url: &str) -> bool {
        let start = self.main_request.as_deref().unwrap_or(url);
        self.requested_url.as_deref().map(without_fragment) == Some(without_fragment(start))
    }

    /// `LoadEvent::Committed`, with the view's URL then.
    pub(crate) fn committed(&mut self, url: &str) {
        self.committed = url.to_owned();
    }

    /// The view's URI changed. With no load under way or outstanding it
    /// is the document moving within itself (a fragment, `pushState`).
    pub(crate) fn uri_changed(&mut self, url: &str) {
        if !self.loading && self.outstanding.is_none() {
            self.committed = url.to_owned();
        }
    }

    /// `LoadEvent::Finished`: whether the waiting messages go now.
    pub(crate) fn finished(&mut self) -> bool {
        self.loading = false;
        self.returned = false;
        self.outstanding.is_none()
    }

    /// The page's process ended: no address is a part of the page shown
    /// until another commits.
    pub(crate) fn process_ended(&mut self) {
        self.committed.clear();
    }

    /// A load failed, or was only `stopped`: whether the waiting messages
    /// were for it (none is outstanding, and the app did not stop it to go
    /// back to the page shown), so they are dropped.
    pub(crate) fn failed_drops(&self, stopped: bool) -> bool {
        self.outstanding.is_none() && !(stopped && self.returned)
    }

    /// Whether a message posted now goes at once.
    pub(crate) fn ready(&self) -> bool {
        self.outstanding.is_none() && !self.loading
    }
}

/// `url` without its fragment.
#[cfg_attr(not(feature = "webkit"), allow(dead_code))]
pub(crate) fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(base, _)| base)
}

#[cfg(feature = "webkit")]
mod imp {
    use super::super::{dispatch, Shared};
    use super::{encode_non_ascii, Loads};
    use aluminium_core::protocol::{
        Event, MenuRole, NavigationKind, NavigationRequest, WebViewFailure, WebViewFailureReason,
        WidgetId, DEFAULT_WEB_VIEW_RESTARTS,
    };
    use aluminium_web_bridge::{Bridge, Incoming, Load, Post};
    use gtk4::gio;
    use gtk4::glib;
    use gtk4::prelude::*;
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::rc::{Rc, Weak};
    use std::time::{Duration, Instant};
    use webkit6::prelude::*;

    /// How long a loaded page must stay up for its process's next end to
    /// count as the first again.
    const CALM: Duration = Duration::from_secs(60);

    thread_local! {
        /// [`CALM`], or what a test stands in for it.
        static CALM_NOW: std::cell::Cell<Duration> = const { std::cell::Cell::new(CALM) };
    }

    /// Stand in `calm` for [`CALM`] (`None`: the real one), for tests.
    pub(crate) fn set_calm(calm: Option<Duration>) {
        CALM_NOW.with(|c| c.set(calm.unwrap_or(CALM)));
    }

    fn page_text(value: &webkit6::javascriptcore::Value) -> Option<String> {
        // JavaScriptCore can stop converting at the first unpaired UTF-16
        // unit. Replace those before asking for bytes. In Unicode mode the
        // regex sees a valid pair as one code point outside this range.
        let convert = value
            .context()?
            .evaluate(r"s => String(s).replace(/[\uD800-\uDFFF]/gu, '\uFFFD')")?;
        convert
            .function_callv(std::slice::from_ref(value))?
            .to_string_as_bytes()
            .map(|bytes| String::from_utf8_lossy(bytes.as_ref()).into_owned())
    }

    fn page_title(view: &webkit6::WebView) -> String {
        // SAFETY: WebKit owns this nullable, NUL-terminated string. Copy
        // it while the view is alive and before yielding to the main loop.
        unsafe {
            let title = webkit6::ffi::webkit_web_view_get_title(view.as_ptr());
            if title.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(title)
                    .to_string_lossy()
                    .into_owned()
            }
        }
    }

    /// The script message handler: `window.webkit.messageHandlers.<it>`.
    const HANDLER: &str = "aluminium";

    /// The test driver's handler for what the page received (module docs).
    const RECEIVED: &str = "aluminiumReceived";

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
        /// Which page waiting messages are for.
        loads: Loads,
        bridge: Bridge,
        /// The newest expected request and the load WebKit actually started.
        requested: Load,
        provisional: Option<Load>,
        /// Messages waiting for the page to finish loading, in order.
        queued: Vec<Post>,
        /// The title last reported.
        title: String,
        /// Messages dropped because their load failed or the app set another
        /// `Url` (for tests).
        pub(crate) dropped: usize,
        /// Messages handed to a page (for tests).
        pub(crate) delivered: usize,
        /// What the page's bridge received, in order (test driver only;
        /// see the module docs).
        pub(crate) received: Vec<String>,
        /// The URL the app set last.
        url: String,
        /// The URL of the last load that failed, or of the page whose
        /// process ended for good, until a page commits: what a reload
        /// loads.
        failed: Option<(String, Load)>,
        /// A load whose TLS failure was reported: its `load-failed` is
        /// not reported again.
        tls_failed: Option<String>,
        /// `Prop::MaxRestarts`.
        max_restarts: u32,
        /// How often in a row the page was loaded again after its web
        /// process ended.
        restarts: u32,
        /// When the page shown last finished loading (taken when its
        /// process ends): only a page that loaded and stayed up a calm
        /// minute starts the restart count again.
        loaded_at: Option<Instant>,
        /// `WebViewLoadFailed`s sent (for tests).
        pub(crate) failures_reported: u32,
        /// Navigations the core refused (for tests).
        pub(crate) navigations_refused: u32,
    }

    impl WebState {
        fn request(&mut self, wanted: &str, load: Load) {
            self.expected.push_back(wanted.to_owned());
            self.loads.request(wanted);
            self.requested = load;
        }

        fn pending(&self) -> Option<(String, Load)> {
            if let Some(request) = &self.loads.outstanding {
                return Some((request.url.clone(), self.requested));
            }
            if self.provisional == Some(Load::Declare) {
                return self
                    .loads
                    .requested_url
                    .clone()
                    .map(|url| (url, Load::Declare));
            }
            None
        }

        fn fresh() -> Self {
            WebState {
                max_restarts: DEFAULT_WEB_VIEW_RESTARTS,
                ..WebState::default()
            }
        }
    }

    pub(crate) struct WebView {
        pub(crate) view: webkit6::WebView,
        pub(crate) state: Rc<RefCell<WebState>>,
        downloads: Option<(webkit6::NetworkSession, glib::SignalHandlerId)>,
    }

    impl Drop for WebView {
        fn drop(&mut self) {
            if let Some((session, signal)) = self.downloads.take() {
                session.disconnect(signal);
            }
        }
    }

    impl WebView {
        pub(crate) fn new(shared: &Rc<Shared>, id: WidgetId) -> Self {
            let manager = webkit6::UserContentManager::new();
            manager.add_script(&webkit6::UserScript::new(
                &aluminium_web_bridge::webkit_script(),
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
            let state = Rc::new(RefCell::new(WebState::fresh()));
            if shared.services.borrow().under_test {
                manager.register_script_message_handler(RECEIVED, None);
                let st = state.clone();
                manager.connect_script_message_received(Some(RECEIVED), move |_, value| {
                    if let Some(text) = page_text(value) {
                        st.borrow_mut().received.push(text);
                    }
                });
            }

            let (weak, st, page) = (Rc::downgrade(shared), state.clone(), view.downgrade());
            manager.connect_script_message_received(Some(HANDLER), move |_, value| {
                let Some(view) = page.upgrade() else { return };
                let Some(text) = page_text(value) else { return };
                let message = {
                    let state = st.borrow();
                    // Until commit the key identifies the document on screen.
                    let sender = if state.provisional.is_some() || state.loads.outstanding.is_some()
                    {
                        !text.is_empty()
                    } else {
                        view.uri().is_some_and(|uri| state.bridge.matches_url(&uri))
                    };
                    state.bridge.incoming(sender, &text)
                };
                match message {
                    Some(Incoming::Bind(script)) => evaluate(&view, &script),
                    Some(Incoming::Message(message)) => send(
                        &weak,
                        Event::WebViewMessage {
                            id,
                            message: message.to_owned(),
                        },
                    ),
                    None => {}
                }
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
            view.connect_resource_load_started(move |view, resource, request| {
                if view.main_resource().as_ref() == Some(resource) {
                    let mut state = st.borrow_mut();
                    if let Some(start) = request.uri().map(|u| normalize(&u)) {
                        if state.provisional == Some(Load::Declare)
                            && !state.loads.confirmed(&start)
                        {
                            state.provisional = Some(Load::Page);
                        }
                        state.loads.main_request = Some(start);
                    }
                }
            });
            let (weak, st) = (Rc::downgrade(shared), state.clone());
            view.connect_load_failed_with_tls_errors(move |_, uri, _, errors| {
                st.borrow_mut().tls_failed = Some(uri.to_string());
                let failure = WebViewFailure::new(id, uri, WebViewFailureReason::Certificate)
                    .detail(format!("TLS errors {errors:?}"));
                report(&weak, &st, failure);
                // `load-failed` follows, and WebKit's error page.
                false
            });
            let (weak, st) = (Rc::downgrade(shared), state.clone());
            view.connect_web_process_terminated(move |view, reason| {
                process_ended(&weak, &st, id, view, reason);
            });
            let (weak, st) = (Rc::downgrade(shared), state.clone());
            view.connect_load_failed(move |_, _, uri, error| {
                let reason = failure_reason(error);
                let stopped = reason.is_none();
                let tls = st.borrow_mut().tls_failed.take().as_deref() == Some(uri);
                if let (Some(reason), false) = (reason, tls) {
                    let failure = WebViewFailure::new(id, uri, reason).detail(error.to_string());
                    report(&weak, &st, failure);
                }
                let mut state = st.borrow_mut();
                if state.loads.failed_drops(stopped) && !state.queued.is_empty() {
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
            let st = state.clone();
            view.connect_uri_notify(move |view| {
                let url = view.uri().map(|u| normalize(&u)).unwrap_or_default();
                st.borrow_mut().loads.uri_changed(&url);
            });
            let (weak, st) = (Rc::downgrade(shared), state.clone());
            view.connect_title_notify(move |view| {
                let title = page_title(view);
                {
                    let mut state = st.borrow_mut();
                    if state.title == title {
                        return;
                    }
                    state.title = title.clone();
                }
                send(&weak, Event::WebViewTitleChanged { id, title });
            });
            // WebKitGTK would otherwise silently write to Downloads. Sessions
            // can be shared by several views, including ones outside Aluminium.
            let downloads = view.network_session().map(|session| {
                let owner = view.downgrade();
                let signal = session.connect_download_started(move |_, download| {
                    if let Some(view) = owner.upgrade() {
                        if download.web_view().as_ref() == Some(&view) {
                            download.cancel();
                            eprintln!("aluminium: download refused, WebKitGTK downloads are not supported yet");
                        }
                    }
                });
                (session, signal)
            });
            WebView {
                view,
                state,
                downloads,
            }
        }

        /// `Prop::Url`: the app's own load, which is not asked about.
        pub(crate) fn load(&self, url: &str) {
            {
                let mut state = self.state.borrow_mut();
                let state = &mut *state;
                state.url = url.to_string();
                state.restarts = 0;
                let wanted = normalize(url);
                state.bridge.declare(&wanted);
                // What waited for another page goes nowhere.
                state.dropped += state.bridge.drop_replaced(&mut state.queued);
                state.failed = None;
                if state.provisional.is_some() {
                    state.provisional = Some(Load::Page);
                }
                state.request(&wanted, Load::Declare);
            }
            self.view.load_uri(url);
        }

        /// `Prop::MaxRestarts`.
        pub(crate) fn set_max_restarts(&self, max: u32) {
            self.state.borrow_mut().max_restarts = max;
        }

        /// `Mutation::ReloadWebView`: the page shown, or after a failure
        /// the address that failed (and a view that stayed blank after its
        /// process ended loads again). The restart count starts again.
        pub(crate) fn reload(&self) {
            let failed = {
                let mut state = self.state.borrow_mut();
                state.restarts = 0;
                state.pending().or_else(|| state.failed.take())
            };
            let shown = self
                .view
                .uri()
                .map(|u| u.to_string())
                .filter(|u| !u.is_empty());
            match (failed, shown) {
                (Some((url, load)), _) => self.open(&url, load),
                // The app's own reload, as its `Url` is: never put to its
                // navigation policy.
                (None, Some(url)) => {
                    {
                        let mut state = self.state.borrow_mut();
                        let wanted = normalize(&url);
                        state.request(&wanted, Load::Restore);
                    }
                    self.view.reload();
                }
                (None, None) => {
                    let url = self.state.borrow().url.clone();
                    if !url.is_empty() {
                        self.open(&url, Load::Restore);
                    }
                }
            }
        }

        /// Load `url` as the app's own (not asked about), keeping the app's
        /// `Url`.
        fn open(&self, url: &str, load: Load) {
            {
                let mut state = self.state.borrow_mut();
                let wanted = normalize(url);
                state.failed = None;
                state.request(&wanted, load);
            }
            self.view.load_uri(url);
        }

        /// `WebViewLoadFailed`s sent (for tests).
        pub(crate) fn navigations_refused(&self) -> u32 {
            self.state.borrow().navigations_refused
        }

        pub(crate) fn failures_reported(&self) -> u32 {
            self.state.borrow().failures_reported
        }

        /// `Mutation::PostWebMessage`.
        pub(crate) fn post(&self, message: String) {
            let now = {
                let mut state = self.state.borrow_mut();
                if state.loads.ready() || state.bridge.has_room(state.queued.iter(), &message) {
                    let post = state.bridge.post(message);
                    state.queued.push(post);
                }
                if state.loads.ready() {
                    // Any left by a load stopped without a successor go
                    // first, in order.
                    std::mem::take(&mut state.queued)
                } else {
                    Vec::new()
                }
            };
            deliver(&self.view, &self.state, now);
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
                    self.open(&held.url, Load::Page);
                }
            } else if allow {
                held.decision.use_();
            } else {
                held.decision.ignore();
            }
            if !allow {
                self.state.borrow_mut().navigations_refused += 1;
            }
        }

        /// An editing `role` of a menu, in the element of the page that has its
        /// focus, a frame's too. The page hears its own `copy`, `cut` or `paste`
        /// and may refuse it. Nothing where no page stands: while one loads, or
        /// where WebKit says why there is none. What does it is to be called
        /// with nothing of the backend borrowed.
        pub(crate) fn edit(&self, role: MenuRole) -> Option<impl FnOnce()> {
            let command = match role {
                MenuRole::Undo => "Undo",
                MenuRole::Cut => "Cut",
                MenuRole::Copy => "Copy",
                MenuRole::Paste => "Paste",
                MenuRole::Delete => "Delete",
                MenuRole::SelectAll => "SelectAll",
                _ => return None,
            };
            let stands = {
                let state = self.state.borrow();
                state.loads.ready() && state.failed.is_none()
            };
            let view = self.view.clone();
            stands.then_some(move || view.execute_editing_command(command))
        }

        /// The URL the view shows.
        pub(crate) fn uri(&self) -> Option<String> {
            self.view.uri().map(|u| u.to_string())
        }

        /// What the page's bridge received (test driver only).
        pub(crate) fn received(&self) -> Vec<String> {
            self.state.borrow().received.clone()
        }

        /// Messages handed to a page.
        pub(crate) fn delivered(&self) -> usize {
            self.state.borrow().delivered
        }

        /// Messages dropped with a failed load or for a new `Url`.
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
                            .map(|value| page_text(&value).unwrap_or_default())
                            .map_err(|e| e.to_string()),
                    )
                },
            );
        }
    }

    /// Hand `messages` to the page, in order.
    fn deliver(view: &webkit6::WebView, state: &RefCell<WebState>, messages: Vec<Post>) {
        for message in messages {
            let Some(script) = state.borrow().bridge.deliver(&message) else {
                continue;
            };
            state.borrow_mut().delivered += 1;
            evaluate(view, &script);
        }
    }

    fn evaluate(view: &webkit6::WebView, script: &str) {
        view.evaluate_javascript(script, None, None, None::<&gio::Cancellable>, |result| {
            if let Err(error) = result {
                eprintln!("aluminium-gtk: delivering a web message failed: {error}");
            }
        });
    }

    /// `url` as WebKit's own URL parser normalizes it, the form the view
    /// reports (`WebKitURIRequest` parses with the web view's parser; it
    /// reads its string as Latin-1, so non-ASCII is encoded first, as the
    /// parser encodes it from UTF-8). A URL it cannot parse is compared as
    /// given.
    pub(crate) fn normalize(url: &str) -> String {
        let ascii = encode_non_ascii(url);
        webkit6::URIRequest::new(&ascii)
            .uri()
            .map(|u| u.to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or(ascii)
    }

    /// Dispatch now, or after the batch being applied.
    /// Send `failure`, remembering its URL for a reload.
    fn report(shared: &Weak<Shared>, state: &Rc<RefCell<WebState>>, failure: WebViewFailure) {
        {
            let mut state = state.borrow_mut();
            let load = state.provisional.unwrap_or(Load::Restore);
            state.failed = Some((failure.url.clone(), load));
            state.failures_reported += 1;
        }
        send(shared, Event::WebViewLoadFailed(failure));
    }

    /// What a failed load's `error` is to the app; `None` for a load that
    /// was stopped and has not failed (cancelled, superseded, refused by
    /// policy, turned into a download).
    pub(super) fn failure_reason(error: &glib::Error) -> Option<WebViewFailureReason> {
        use WebViewFailureReason as R;
        if let Some(e) = error.kind::<webkit6::NetworkError>() {
            return match e {
                webkit6::NetworkError::Cancelled => None,
                webkit6::NetworkError::Transport => Some(R::Unreachable),
                _ => Some(R::Other),
            };
        }
        if let Some(e) = error.kind::<webkit6::PolicyError>() {
            return match e {
                webkit6::PolicyError::FrameLoadInterruptedByPolicyChange
                | webkit6::PolicyError::CannotShowMimeType => None,
                _ => Some(R::Other),
            };
        }
        if error.kind::<gio::ResolverError>().is_some() {
            return Some(R::HostNotFound);
        }
        if let Some(e) = error.kind::<gio::IOErrorEnum>() {
            return Some(match e {
                gio::IOErrorEnum::Cancelled => return None,
                gio::IOErrorEnum::TimedOut => R::TimedOut,
                gio::IOErrorEnum::ConnectionRefused
                | gio::IOErrorEnum::HostUnreachable
                | gio::IOErrorEnum::NetworkUnreachable
                | gio::IOErrorEnum::BrokenPipe
                | gio::IOErrorEnum::NotConnected => R::Unreachable,
                _ => R::Other,
            });
        }
        if error.kind::<gio::TlsError>().is_some() {
            return Some(R::Certificate);
        }
        Some(R::Other)
    }

    /// The view's web process ended: load the page again, as often in a
    /// row as `Prop::MaxRestarts` allows (a page that loaded and stayed up
    /// a calm minute, a new URL or a reload starts the count again); after that the view stays blank and
    /// reports `ProcessEnded`.
    fn process_ended(
        shared: &Weak<Shared>,
        state: &Rc<RefCell<WebState>>,
        id: WidgetId,
        view: &webkit6::WebView,
        why: webkit6::WebProcessTerminationReason,
    ) {
        let url = view
            .uri()
            .map(|u| u.to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| state.borrow().url.clone());
        let (url, load) = state.borrow().pending().unwrap_or((url, Load::Restore));
        let again = {
            let mut state = state.borrow_mut();
            let calm = CALM_NOW.with(std::cell::Cell::get);
            if state
                .loaded_at
                .take()
                .is_some_and(|at| at.elapsed() >= calm)
            {
                state.restarts = 0;
            }
            // The page is gone; its messages never reach a later one.
            state.queued.clear();
            state.bridge.clear();
            state.loads.process_ended();
            state.provisional = Some(load);
            if state.restarts < state.max_restarts {
                state.restarts += 1;
                let wanted = normalize(&url);
                state.request(&wanted, load);
                true
            } else {
                false
            }
        };
        if again {
            eprintln!("aluminium-gtk: web view {id}: its web process ended ({why:?}); loading the page again");
            view.load_uri(&url);
            return;
        }
        let failure = WebViewFailure::new(id, url, WebViewFailureReason::ProcessEnded)
            .detail(format!("{why:?}"));
        report(shared, state, failure);
    }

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
                state.provisional = Some(if state.loads.started() {
                    std::mem::take(&mut state.requested)
                } else {
                    Load::Page
                });
            }
            webkit6::LoadEvent::Committed => {
                let url = view.uri().map(|u| u.to_string()).unwrap_or_default();
                let script = {
                    let mut state = state.borrow_mut();
                    state.loads.committed(&normalize(&url));
                    let mut load = state.provisional.take().unwrap_or_default();
                    if load == Load::Declare && !state.loads.confirmed(&url) {
                        load = Load::Page;
                    }
                    if state
                        .failed
                        .as_ref()
                        .is_some_and(|(failed, _)| *failed == url)
                    {
                        // WebKit's error page for the load that failed:
                        // no navigation, and a reload tries the address.
                        state.bridge.clear();
                        return;
                    }
                    // A page came: a reload loads it, not what failed.
                    state.failed = None;
                    state.bridge.commit(&url, load)
                };
                evaluate(view, &script);
                send(shared, Event::WebViewNavigated { id, url });
            }
            webkit6::LoadEvent::Finished => {
                let scripts = {
                    let mut state = state.borrow_mut();
                    state.provisional = None;
                    if state.failed.is_none() {
                        state.loaded_at = Some(Instant::now());
                    }
                    if !state.loads.finished() || state.failed.is_some() {
                        return;
                    }
                    let queued = std::mem::take(&mut state.queued);
                    let scripts = state.bridge.finish(queued);
                    // Any scripts start with a repeat of the binding.
                    state.delivered += scripts.len().saturating_sub(1);
                    scripts
                };
                for script in scripts {
                    evaluate(view, &script);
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
                st.loads.allowed(&wanted);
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

    #[cfg(feature = "webkit")]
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
        // Dot segments, a default port, a trailing slash, encoding.
        assert_eq!(
            normalize("HTTP://LOCALHOST:8080/a/../Dashboard"),
            "http://localhost:8080/Dashboard"
        );
        assert_eq!(normalize("http://h/a/./b/../c/"), "http://h/a/c/");
        assert_eq!(normalize("file:///tmp/x/../A.html"), "file:///tmp/A.html");
        assert_eq!(normalize("http://h:8080"), "http://h:8080/");
        assert_eq!(normalize("http://h/dir/"), "http://h/dir/");
        assert_ne!(normalize("http://h/dir/"), normalize("http://h/dir"));
        // Escapes stay as given; a space and non-ASCII are encoded.
        assert_eq!(normalize("http://h/%7e%41 x"), "http://h/%7e%41%20x");
        assert_eq!(normalize("http://h/caf\u{e9}"), "http://h/caf%C3%A9");
    }

    #[test]
    fn non_ascii_is_encoded_as_utf8() {
        assert_eq!(
            encode_non_ascii("a/caf\u{e9}?q=\u{2603}"),
            "a/caf%C3%A9?q=%E2%98%83"
        );
    }

    const A: &str = "file:///p/a.html";
    const B: &str = "file:///p/b.html";
    const C: &str = "file:///p/c.html";

    /// A shown and idle.
    fn at_a() -> Loads {
        let mut loads = Loads::default();
        loads.request(A);
        loads.allowed(A);
        loads.started();
        loads.committed(A);
        assert!(loads.finished());
        assert!(loads.ready());
        loads
    }

    #[test]
    fn a_policy_match_needs_the_same_main_request() {
        let mut loads = at_a();
        loads.request(B);
        loads.allowed(B);
        assert!(loads.started());
        loads.main_request = Some(C.into());
        assert!(!loads.confirmed(B));
        assert!(!loads.confirmed(C));

        loads.request(B);
        loads.allowed(B);
        assert!(loads.started());
        assert!(loads.confirmed(B));
        assert!(!loads.confirmed(C));
        loads.main_request = Some(B.into());
        assert!(loads.confirmed(C), "the app's own load redirected");
    }

    #[test]
    fn a_load_superseded_before_its_policy_request_is_retired() {
        // B then C: WebKit drops B before asking about it, so only C's
        // policy request and C's load events come.
        let mut loads = at_a();
        loads.request(B);
        loads.request(C);
        assert!(!loads.ready(), "messages wait for C");
        loads.allowed(C);
        loads.started();
        loads.committed(C);
        assert!(loads.finished(), "C finishing delivers");
        assert!(loads.ready());
    }

    #[test]
    fn a_load_superseded_after_its_policy_request_is_retired() {
        let mut loads = at_a();
        loads.request(B);
        loads.allowed(B);
        loads.request(C);
        loads.allowed(C);
        loads.started();
        assert!(loads.finished());
    }

    #[test]
    fn the_page_being_left_finishing_delivers_nothing() {
        let mut loads = at_a();
        loads.request(B);
        loads.allowed(B);
        loads.started();
        loads.committed(B);
        // While B still loads, the app sets C; B finishes first.
        loads.request(C);
        assert!(!loads.finished(), "B finishing keeps C's messages");
        loads.allowed(C);
        loads.started();
        assert!(loads.finished());
    }

    #[test]
    fn a_fragment_of_the_committed_page_starts_no_load_and_retires_the_pending_one() {
        // A, then B (provisional: the view's URI is B already), then
        // A#anchor: same-document for WebKit, which starts nothing.
        let mut loads = at_a();
        loads.request(B);
        loads.uri_changed(B);
        loads.request(&format!("{A}#anchor"));
        assert!(loads.ready(), "nothing waits for B or for the anchor");
    }

    #[test]
    fn a_fragment_of_another_page_is_a_new_document() {
        let mut loads = at_a();
        loads.request(&format!("{B}#x"));
        assert!(!loads.ready());
    }

    #[test]
    fn the_document_moving_within_itself_is_the_committed_one() {
        let mut loads = at_a();
        loads.uri_changed(&format!("{A}#top"));
        loads.request(&format!("{A}#other"));
        assert!(loads.ready(), "still the same document");
        // A provisional load's URI is not.
        loads.request(B);
        loads.uri_changed(B);
        loads.request(&format!("{B}#x"));
        assert!(!loads.ready(), "B is not committed");
    }

    #[test]
    fn a_failed_load_drops_only_its_own_messages() {
        let mut loads = at_a();
        loads.request(B);
        loads.allowed(B);
        loads.started();
        assert!(loads.failed_drops(false) && loads.failed_drops(true));
        loads.request(C);
        assert!(!loads.failed_drops(false), "a newer load is outstanding");
    }

    #[test]
    fn stopping_a_load_to_go_back_keeps_the_messages_posted_since() {
        let mut loads = at_a();
        loads.request(B);
        loads.allowed(B);
        loads.started();
        loads.request(&format!("{A}#x"));
        assert!(!loads.ready(), "B has not ended yet");
        assert!(!loads.failed_drops(true), "they are for A");
        assert!(loads.failed_drops(false), "a failure shows an error page");
        assert!(loads.finished(), "they go to A");
        // The next load is one like any other.
        loads.request(B);
        loads.allowed(B);
        loads.started();
        assert!(loads.failed_drops(true));
    }

    #[test]
    fn a_fragment_of_a_page_whose_process_ended_is_a_new_document() {
        let mut loads = at_a();
        loads.process_ended();
        for restart in [A.to_owned(), format!("{A}#x")] {
            loads.request(&restart);
            loads.uri_changed(&restart);
            assert!(!loads.ready(), "{restart}");
        }
        loads.allowed(&format!("{A}#x"));
        assert!(loads.started());
        loads.committed(&format!("{A}#x"));
        assert!(loads.confirmed(&format!("{A}#x")));
        assert!(loads.finished());
        loads.request(&format!("{A}#y"));
        assert!(loads.ready(), "a part of the page again");
    }

    #[test]
    fn a_fragment_is_dropped_for_same_document_checks() {
        assert_eq!(without_fragment("http://h/p#x"), "http://h/p");
        assert_eq!(without_fragment("http://h/p"), "http://h/p");
    }
}

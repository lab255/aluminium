//! `WidgetKind::WebView` on WebView2 (contract: "Web views").
//!
//! * **Hosting.** The widget's window is a plain host of its own class;
//!   the WebView2 controller is created inside it and kept at its client
//!   size, so frames, sibling order and `Hidden` work as for any widget.
//!   One WebView2 environment per session, created on the first web view
//!   (both steps are asynchronous and complete through the message loop;
//!   what arrives meanwhile waits). Its user data lives under
//!   `%LOCALAPPDATA%\Aluminium\<executable>\WebView2`. The runtime is the
//!   system's Evergreen WebView2; without it the `web_view` capability is
//!   off and the core shows the URL as a label instead.
//! * **A browser that dies or is slow.** WebView2 refuses a controller
//!   (`E_ABORT`, an invalid window handle) when its browser process exits
//!   while it makes one, and a page whose browser exits later never loads.
//!   Both start again from a new environment, as WebView2's documentation
//!   asks (not after `ERROR_INVALID_STATE`: another environment holds the
//!   user data folder with other options), and the view goes back to the
//!   page it was at. Each step of a start has a deadline
//!   ([`ENVIRONMENT_DEADLINE`], [`CONTROLLER_DEADLINE`]; the first start on
//!   a machine can take more than 20 s): one WebView2 misses counts as a
//!   failed start, as a refusal does, and its answer, if it comes later, is
//!   dropped. Every start is numbered, and an answer is taken only for the
//!   start it belongs to. A view starts again at most [`RETRIES`] times for
//!   one URL of the app's, with growing pauses; then it gives up: it stays
//!   blank, the reason is printed, it holds no messages and nothing wakes
//!   it but a new URL, which starts it again with a new allowance. A page
//!   that loaded and then stayed up for [`CALM`] gets a new allowance too,
//!   so such a page can start again at most once a minute for ever. All
//!   told a view has a page or has given up within [`START_WITHIN`].
//! * **The page API.** `window.aluminium` is injected before any page
//!   script runs (`AddScriptToExecuteOnDocumentCreated`, added before the
//!   first navigation). `postMessage(string)` reaches the host as
//!   `WebViewMessage`; `PostWebMessage` calls `onmessage` only in the
//!   document bound at commit.
//! * **Navigation policy.** `Prop::Url` navigates without asking: each
//!   such navigation is remembered until its `NavigationStarting` arrives,
//!   one entry per request, so two quick URL changes are both recognised
//!   (an entry also retires the older ones it supersedes). Any other
//!   navigation (a link, a form, a script, a redirect, back or forward) is
//!   held in `NavigationStarting` while the core is asked; its answer comes
//!   in the batch for the event, before the handler returns, and a refusal
//!   cancels it. If the core cannot be asked at that moment (a nested
//!   modal loop is running its event), the navigation is cancelled and,
//!   if the late answer allows it, started again as the host's own. A
//!   request for a new window is always handled here (no window opens):
//!   it is asked as a `new_window` request and, if allowed, loads in the
//!   same web view.
//! * **Reports.** A committed navigation (`ContentLoading`, not for an
//!   error page) and a same-document URL change (`SourceChanged`) report
//!   `WebViewNavigated` with the page's URL; `DocumentTitleChanged`
//!   reports the title.
//! * **Message delivery follows the document.** A message is a script
//!   evaluated in the page (`Runtime.evaluate` without a user gesture;
//!   `ExecuteScript` and `PostWebMessageAsJson` would both count as one)
//!   which checks the document's key before it does anything, so another
//!   document that is there by then learns nothing. One script runs at a
//!   time, in the order of the posts. A message goes
//!   at once to a loaded page with no navigation pending, and none under
//!   consideration by the app's policy. Otherwise it waits
//!   for one load, named when it is queued: the newest URL the host asked
//!   for, else the navigation under way, else the next load. It is posted
//!   when that load finishes and dropped if that load fails or is
//!   superseded (another navigation starts before it does). Messages
//!   waiting across a sign-in go to the next trusted document.
//!   A same-document change (a new fragment) raises
//!   no `NavigationStarting`: its `SourceChanged` retires the host's
//!   request, and what waited for it goes to the page once no other
//!   navigation is pending. While an error page is shown
//!   messages are dropped. What a page has not taken when its process
//!   ends waits for the page to come back.
//! * **URLs compare canonically.** The host's own URL is recognised in
//!   `NavigationStarting` by comparing both sides as the WHATWG URL
//!   standard serialises them (the `url` crate): scheme and host case,
//!   default ports, dot segments, percent-encoding and IDNA as a browser
//!   does.
//! * **Focus.** A web view takes keyboard focus like a control: focusing
//!   the host moves focus into the page (`MoveFocus`), web content keeps
//!   it (the focus reporter treats a web view as focusable), and tabbing
//!   out of the page continues to the window's next or previous tab stop.

use std::collections::{HashMap, VecDeque};

use aluminium_web_bridge::{Bridge, Incoming, Load};
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use url::Url;

use aluminium_core::protocol::{
    Event, NavigationKind, NavigationRequest, WebViewFailure, WebViewFailureReason, WidgetId,
};

use super::dispatch::dispatch_event;
use super::procs::{guarded, panicked};
use super::state::Shared;
use super::util::wide;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CallDevToolsProtocolMethodCompletedHandler, ContentLoadingEventHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    FocusChangedEventHandler, MoveFocusRequestedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, ProcessFailedEventHandler,
    SourceChangedEventHandler, WebMessageReceivedEventHandler,
};
use windows::core::{w, Interface, BOOL, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_INVALID_STATE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetClientRect, GetWindowLongPtrW, IsChild, IsWindowVisible,
    KillTimer, RegisterClassW, SetTimer, SetWindowLongPtrW, CREATESTRUCTW, GA_ROOT, GWLP_USERDATA,
    WINDOW_STYLE, WM_GETOBJECT, WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_SETFOCUS, WM_SHOWWINDOW,
    WM_SIZE, WM_TIMER, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_TABSTOP, WS_VISIBLE,
};

/// The host window's class.
pub(super) const HOST_CLASS: PCWSTR = w!("AluminiumWebView");

/// Under the test driver the page reports receipt before calling onmessage.
const RECEIVED_REPORT: &str = "window.chrome.webview.postMessage({ aluminiumReceived: message });";

/// The key of that report.
const RECEIVED_KEY: &str = "\"aluminiumReceived\":";

/// New-window requests get navigation ids of their own, above WebView2's.
const NEW_WINDOW_IDS: u64 = 1 << 63;

/// How often a view starts its browser again before it gives up (for one
/// URL of the app's), until a page has loaded: then the app's
/// `Prop::MaxRestarts` says, which is this when never applied.
pub(super) const RETRIES: u32 = aluminium_core::protocol::DEFAULT_WEB_VIEW_RESTARTS;

/// How long a page must have been up, since it loaded, for its next
/// failure to count as the first again.
const CALM: Duration = Duration::from_secs(60);

/// The pause before the first new start; each later one waits twice as
/// long, so a browser that is still exiting is gone.
const RETRY_MS: u32 = 250;

/// How long WebView2 may take to start the session's environment, each
/// time; then that start has failed.
pub(super) const ENVIRONMENT_DEADLINE: Duration = Duration::from_secs(30);

/// How long WebView2 may take to make a view's controller, each time; then
/// that start has failed.
pub(super) const CONTROLLER_DEADLINE: Duration = Duration::from_secs(30);

/// The longest a view takes to have a controller or give up: each start
/// (the first and [`RETRIES`] more) missing both deadlines, with the
/// pauses between them.
pub(super) const START_WITHIN: Duration = {
    let attempt = ENVIRONMENT_DEADLINE.as_millis() as u64 + CONTROLLER_DEADLINE.as_millis() as u64;
    let pauses = RETRY_MS as u64 * ((1 << RETRIES) - 1);
    Duration::from_millis((RETRIES as u64 + 1) * attempt + pauses)
};

/// How long the test driver waits for a page at most: a start that takes
/// all of [`START_WITHIN`], then the page's own load.
pub(super) const PAGE_WITHIN: Duration =
    Duration::from_millis(START_WITHIN.as_millis() as u64 + 20_000);

/// The host window's timers: the pause before starting again, and the
/// deadline of the step under way.
const RETRY_TIMER: usize = 1;
const DEADLINE_TIMER: usize = 2;

/// Whether the Evergreen WebView2 runtime is installed.
pub(super) fn runtime_available() -> bool {
    let mut version = PWSTR::null();
    // SAFETY: an out-parameter the loader fills with a CoTaskMem string.
    let found =
        unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) }
            .is_ok()
            && !version.is_null();
    take_string(version);
    found
}

/// Take ownership of a CoTaskMem string from WebView2.
fn take_string(value: PWSTR) -> String {
    if value.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated string WebView2 allocated for us; freed
    // once copied.
    unsafe {
        let text = value.to_string().unwrap_or_default();
        CoTaskMemFree(Some(value.0 as *const c_void));
        text
    }
}

/// The web views of one session.
#[derive(Default)]
pub(super) struct WebViews {
    env: Env,
    views: HashMap<u64, View>,
    next_new_window: u64,
    /// The test driver logs what each page received (`page_messages`).
    pub(super) log_received: bool,
    /// The last thing WebView2 refused, for the test driver: a view it
    /// happened to never gets a page.
    trouble: Option<String>,
}

impl WebViews {
    /// The views waiting for the environment.
    fn waiting(&self) -> Vec<WidgetId> {
        let waiting = self.views.iter().filter(|(_, v)| v.stage == Stage::Waiting);
        waiting.map(|(id, _)| WidgetId(*id)).collect()
    }
}

/// Print what WebView2 refused for good, and keep it for the test driver.
fn trouble(shared: &Shared, what: String) {
    eprintln!("aluminium-windows: {what}");
    shared.appliance.web.borrow_mut().trouble = Some(what);
}

#[derive(Default)]
enum Env {
    #[default]
    None,
    /// WebView2 is starting it: start `attempt`, which fails at `until`.
    Creating {
        attempt: u64,
        until: Instant,
    },
    Ready(ICoreWebView2Environment),
    /// WebView2 cannot be started at all.
    Failed,
}

/// Where a view is in getting a controller.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// Waiting for the session's environment, to ask for a controller.
    Waiting,
    /// WebView2 is making a controller: start `attempt`, which fails at
    /// the view's `until`.
    Creating(u64),
    /// Pausing before it starts again (`RETRY_TIMER`).
    BackingOff,
    /// It has its controller.
    Ready,
    /// It gave up: blank, holding nothing, until a new URL.
    Exhausted,
}

struct View {
    host: HWND,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// The page API is in place: navigations may start.
    started: bool,
    /// The app's URL, waiting for `started`.
    initial_url: Option<String>,
    initial_load: Load,
    current_load: Load,
    bridge: Bridge,
    /// The policy callback can itself post before WebView2 gets the answer.
    considering: Option<u64>,
    /// The bridge script under way: one at a time, for the document shown.
    evaluating: Option<Evaluation>,
    /// The last bridge script failed, and what it carried waits again.
    evaluation_failed: bool,
    /// The binding the document shown still has to get.
    binding: Option<String>,
    /// WebView2 omits the Source of a data document. Keep its committed
    /// URI separately from a pending request and the app's latest Url.
    data_url: Option<String>,
    /// The URL to go back to when the browser starts again: the app's
    /// last, or the one the page went to since.
    last_url: Option<String>,
    /// Where it is in getting a controller.
    stage: Stage,
    /// The number of its last start (controller attempt).
    attempt: u64,
    /// When the step under way fails (its deadline).
    until: Option<Instant>,
    /// How often the browser was started again for the app's last URL,
    /// not counting those before a page that stayed up for [`CALM`].
    retries: u32,
    /// When a page last loaded since the browser started.
    loaded_at: Option<Instant>,
    /// Starts again in all, for the test driver.
    restarts: u32,
    /// Navigations the host started whose `NavigationStarting` has not
    /// arrived yet, oldest first.
    host_requests: VecDeque<HostRequest>,
    /// The id of the next host request.
    next_request: u64,
    /// The navigation whose page messages wait for.
    current: Option<u64>,
    /// `current` has committed (its content started loading).
    committed: bool,
    /// A page with the page API is shown and loaded.
    has_page: bool,
    /// The last navigation failed and nothing has loaded since.
    failed: bool,
    /// Messages waiting for a load, each with the load it waits for.
    queue: Vec<(Target, String)>,
    /// `NotifyParentWindowPositionChanged` calls WebView2 accepted, for
    /// the test driver.
    position_notices: usize,
    /// Answers the core gave while its event was being handled.
    decisions: HashMap<u64, bool>,
    /// Navigations cancelled while the core could not be asked, with
    /// their URLs: a late `allow` starts them again.
    deferred: HashMap<u64, String>,
    /// The app asked for focus before the controller existed.
    focus_wanted: bool,
    /// What the page API received, in order (test driver only).
    received: Vec<String>,
    /// How often in a row a page whose process ended is loaded again
    /// (`Prop::MaxRestarts`).
    max_restarts: u32,
    /// A page has loaded in this view: from then on a browser that ends
    /// lost a page, and `max_restarts` counts.
    had_page: bool,
    /// The URI for this navigation ID, including when Source is empty.
    navigating_url: Option<String>,
    /// The address that failed last, which a reload loads again.
    failed_url: Option<(String, Load)>,
    /// The view gave up on a page whose process ended: its controller is
    /// hidden, so it shows nothing, until a new URL or a reload.
    blanked: bool,
    /// How many failures this view has reported, for the test kit's wait.
    failures_reported: u32,
    /// How many navigations the core refused, for the test kit's wait.
    navigations_refused: u32,
}

/// A navigation the host started (the app's `Url`), until WebView2
/// reports it starting.
struct HostRequest {
    id: u64,
    load: Load,
    /// The URL in canonical form (see [`canonical`]).
    url: String,
}

/// A bridge script WebView2 has not answered yet.
struct Evaluation {
    /// Its number: an answer for another one is out of date.
    call: u64,
    sent: Sent,
}

/// What a bridge script carries, kept until WebView2 says it ran: a page
/// whose process ends first gets it again when it comes back.
enum Sent {
    Binding(String),
    Message(String),
}

/// The load a queued message waits for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    /// Whatever the host loads next (nothing is loading or shown yet).
    NextLoad,
    /// A host request, until its navigation starts.
    Request(u64),
    /// A navigation under way.
    Navigation(u64),
    /// None: it is for the document shown, and waits for the scripts
    /// before it and for any load that may yet replace that document.
    Document,
}

impl View {
    fn new(host: HWND) -> View {
        View {
            host,
            controller: None,
            webview: None,
            started: false,
            initial_url: None,
            initial_load: Load::Declare,
            current_load: Load::Page,
            bridge: Bridge::default(),
            considering: None,
            evaluating: None,
            evaluation_failed: false,
            binding: None,
            data_url: None,
            last_url: None,
            stage: Stage::Waiting,
            attempt: 0,
            until: None,
            retries: 0,
            loaded_at: None,
            restarts: 0,
            host_requests: VecDeque::new(),
            next_request: 1,
            current: None,
            committed: false,
            has_page: false,
            failed: false,
            queue: Vec::new(),
            position_notices: 0,
            decisions: HashMap::new(),
            deferred: HashMap::new(),
            focus_wanted: false,
            received: Vec::new(),
            max_restarts: RETRIES,
            had_page: false,
            navigating_url: None,
            failed_url: None,
            blanked: false,
            failures_reported: 0,
            navigations_refused: 0,
        }
    }

    /// How many starts again it has, in a row: the app's for a page that
    /// was up, the backend's own while WebView2 has never shown one.
    fn allowance(&self) -> u32 {
        if self.had_page {
            self.max_restarts
        } else {
            RETRIES
        }
    }

    /// Before commit a reload or a new controller must resume the host
    /// request itself. The engine may still show the previous page.
    fn pending_request(&self) -> Option<(String, Load)> {
        if let Some(r) = self.host_requests.back() {
            return Some((r.url.clone(), r.load));
        }
        if self.current.is_some() && self.current_load == Load::Declare {
            return self.last_url.clone().map(|url| (url, Load::Declare));
        }
        if self.failed {
            return self.failed_url.clone();
        }
        None
    }

    /// Back to before the controller existed, keeping what the app asked
    /// for: its URL, and the messages waiting for the load it starts again
    /// with (the newest the host asked for, else a navigation that had
    /// committed, else the next): messages for a load that will not come
    /// are dropped, never handed to another document. Returns the old
    /// controller, to close.
    fn reset(&mut self) -> Option<ICoreWebView2Controller> {
        let resumed = match (self.host_requests.back(), self.current) {
            (Some(request), _) => Target::Request(request.id),
            (None, Some(navigation)) if self.committed || self.current_load == Load::Declare => {
                Target::Navigation(navigation)
            }
            _ => Target::NextLoad,
        };
        self.hold_document();
        let before = self.queue.len();
        self.queue
            .retain(|(target, _)| *target == resumed || *target == Target::NextLoad);
        let dropped = before - self.queue.len();
        if dropped > 0 {
            eprintln!(
                "aluminium-windows: a web view starts again; {dropped} message(s) for a \
                 superseded load dropped"
            );
        }
        for (target, _) in &mut self.queue {
            *target = Target::NextLoad;
        }
        self.webview = None;
        self.started = false;
        self.until = None;
        self.loaded_at = None;
        self.clear_document();
        self.considering = None;
        if self.initial_url.is_none() {
            if let Some((url, load)) = self.pending_request() {
                self.initial_url = Some(url);
                self.initial_load = load;
            } else {
                self.initial_url.clone_from(&self.last_url);
                self.initial_load = Load::Restore;
            }
        }
        self.host_requests.clear();
        self.current = None;
        self.committed = false;
        self.has_page = false;
        self.decisions.clear();
        self.deferred.clear();
        self.controller.take()
    }

    fn loading(&self) -> bool {
        !self.started
            || self.considering.is_some()
            || self.current.is_some()
            || !self.host_requests.is_empty()
    }

    /// Another document replaces the one shown: its messages go nowhere.
    fn clear_document(&mut self) {
        self.bridge.clear();
        self.binding = None;
        self.evaluating = None;
        self.evaluation_failed = false;
        self.data_url = None;
        self.drop_waiting(Target::Document, "replaced the page");
    }

    /// The process of the document shown ended. What it did not take waits
    /// for the page to come back, unless another page is to come instead.
    fn hold_document(&mut self) {
        self.bridge.clear();
        self.unsend();
        self.binding = None;
        self.evaluation_failed = false;
        if self.pending_request().is_some() {
            self.drop_waiting(Target::Document, "replaced the page");
            return;
        }
        // They wait for a load from here on, so the limits apply.
        let mut held: Vec<(Target, String)> = Vec::new();
        for (target, message) in std::mem::take(&mut self.queue) {
            if target != Target::Document {
                held.push((target, message));
            } else if self.has_room(&held, &message) {
                held.push((Target::NextLoad, message));
            }
        }
        self.queue = held;
    }

    /// Whether `message` can wait for a load along with `queue`. Messages
    /// for a loaded page are on their way to it and do not count.
    fn has_room(&self, queue: &[(Target, String)], message: &str) -> bool {
        let waiting: Vec<&String> = queue
            .iter()
            .filter(|(target, _)| *target != Target::Document)
            .map(|(_, m)| m)
            .collect();
        self.bridge.has_room(waiting.into_iter(), message)
    }

    /// Put back what the script under way carries: it was not run, or not
    /// in a document that still exists.
    fn unsend(&mut self) {
        match self.evaluating.take().map(|e| e.sent) {
            Some(Sent::Message(message)) => self.queue.insert(0, (Target::Document, message)),
            // A newer binding is the one that counts.
            Some(Sent::Binding(binding)) => {
                self.binding.get_or_insert(binding);
            }
            None => {}
        }
    }

    /// A fragment may settle while another navigation is still pending.
    /// Keep the messages for this document until that navigation stops.
    fn fragment(&mut self, pos: usize) {
        let request = self.retire(pos);
        self.retarget(Target::Request(request), Target::Document);
        if !self.loading() {
            self.retarget(Target::NextLoad, Target::Document);
        }
    }

    /// The load `navigation` finished: what waited for it is for the page
    /// now, before anything posted for a fragment of the page since.
    fn finish(&mut self, navigation: u64) {
        let target = Target::Navigation(navigation);
        self.retarget(target, Target::Document);
        let messages = self.take(Target::Document);
        let (binding, ready) = self.bridge.finish_messages(messages);
        if binding.is_some() {
            self.binding = binding;
        }
        self.queue
            .extend(ready.into_iter().map(|m| (Target::Document, m)));
    }

    /// The next bridge script for the document shown, if it may have one.
    fn next_script(&mut self) -> Option<(String, Sent)> {
        if self.evaluating.is_some() || self.considering.is_some() || !self.host_requests.is_empty()
        {
            return None;
        }
        // The page can send before it finishes loading. It receives only
        // after completion, and never during another navigation.
        if self.current.is_some() && !self.committed {
            return None;
        }
        if let Some(binding) = self.binding.take() {
            return Some((binding.clone(), Sent::Binding(binding)));
        }
        if self.loading() || !self.has_page {
            return None;
        }
        self.next_message()
    }

    /// The script delivering the next message for the document shown. One
    /// the document may not have is dropped.
    fn next_message(&mut self) -> Option<(String, Sent)> {
        while let Some(pos) = self.queue.iter().position(|(t, _)| *t == Target::Document) {
            let (_, message) = self.queue.remove(pos);
            if let Some(script) = self.bridge.delivery(&message) {
                return Some((script, Sent::Message(message)));
            }
        }
        None
    }

    /// Everything the document shown still has to get, before the app
    /// itself loads something else: posts made before a new `Url` go to
    /// the page they were made for.
    fn rest(&mut self) -> Vec<String> {
        let mut scripts = Vec::new();
        if !self.loading() && self.has_page {
            scripts.extend(self.binding.take());
            while let Some((script, _)) = self.next_message() {
                scripts.push(script);
            }
        }
        scripts
    }

    fn document_url(&self, webview: &ICoreWebView2) -> String {
        let url = source(webview);
        if url.is_empty() {
            return self.data_url.clone().unwrap_or_default();
        }
        url
    }

    fn sender_matches(&self, uri: &str) -> bool {
        // WebMessageReceived reports about:blank for a data document.
        // The bridge must already hold a grant for that exact commit.
        // Incoming messages must also carry its fresh document key.
        self.bridge.matches_url(uri)
            || (uri == "about:blank"
                && self
                    .data_url
                    .as_deref()
                    .is_some_and(|url| self.bridge.matches_url(url)))
    }

    /// The app answered about `navigation`; `restart`: an allowed one
    /// starts again as the host's own.
    fn resolve_policy(&mut self, navigation: u64, allow: bool, restart: bool) {
        if self.considering == Some(navigation) {
            self.considering = None;
        }
        let target = Target::Navigation(navigation);
        if !allow {
            if self.current == Some(navigation) {
                // A redirect of the load under way: that load ends here.
                self.drop_waiting(target, "was refused");
            } else if self.has_page && !self.loading() {
                // The page stays, and may hear why.
                self.retarget(target, Target::Document);
            } else {
                self.retarget(target, self.target());
            }
        } else if restart {
            // navigate() will attach these to the replacement host request.
            self.retarget(target, Target::NextLoad);
        }
    }

    /// The load a message posted now waits for.
    fn target(&self) -> Target {
        if let Some(request) = self.host_requests.back() {
            Target::Request(request.id)
        } else if let Some(navigation) = self.considering.or(self.current) {
            Target::Navigation(navigation)
        } else {
            Target::NextLoad
        }
    }

    /// Take the messages waiting for `target`, in order.
    fn take(&mut self, target: Target) -> Vec<String> {
        let (taken, kept) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition::<Vec<_>, _>(|(t, _)| *t == target);
        self.queue = kept;
        taken.into_iter().map(|(_, m)| m).collect()
    }

    /// Drop the messages waiting for `target`: their load will not happen.
    fn drop_waiting(&mut self, target: Target, why: &str) {
        let dropped = self.take(target).len();
        if dropped > 0 {
            eprintln!(
                "aluminium-windows: a web view load {why}; {dropped} waiting message(s) dropped"
            );
        }
    }

    /// Point the messages waiting for `from` at `to`.
    fn retarget(&mut self, from: Target, to: Target) {
        for (t, _) in &mut self.queue {
            if *t == from {
                *t = to;
            }
        }
    }

    /// Retire host requests up to and including the one at `pos`: the
    /// older ones were superseded and their messages are dropped. Returns
    /// the retired request's id.
    fn retire(&mut self, pos: usize) -> u64 {
        let retired: Vec<HostRequest> = self.host_requests.drain(..=pos).collect();
        let (last, older) = retired.split_last().expect("pos is in range");
        for request in older {
            self.drop_waiting(Target::Request(request.id), "was superseded");
        }
        last.id
    }

    /// The pending host request for `url` (as WebView2 reports it).
    fn find_request(&self, url: &str) -> Option<usize> {
        let wanted = canonical(url);
        self.host_requests.iter().position(|r| r.url == wanted)
    }
}

// ---------------------------------------------------------------------------
// The host window
// ---------------------------------------------------------------------------

/// The window style of a web view's host.
pub(super) fn style() -> WINDOW_STYLE {
    WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_TABSTOP
}

/// Register the host class (once per process). Returns false if it could
/// not be registered.
pub(super) fn register_class(hinstance: windows::Win32::Foundation::HINSTANCE) -> bool {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_proc),
            hInstance: hinstance,
            lpszClassName: HOST_CLASS,
            ..Default::default()
        };
        // SAFETY: wc is fully initialized and outlives the call.
        unsafe { RegisterClassW(&wc) != 0 || GetLastError().0 == 1410 } // ERROR_CLASS_ALREADY_EXISTS
    })
}

unsafe extern "system" fn host_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            return guarded(None, || {
                // SAFETY: lparam is this creation's CREATESTRUCTW; its
                // create params are the Rc handed over by `create_widget`.
                unsafe {
                    let cs = &*(lparam.0 as *const CREATESTRUCTW);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            });
        }
        WM_NCDESTROY => {
            return guarded(None, || {
                // UIA may hold the web-area provider.
                super::uia_provider::disconnect(hwnd);
                // SAFETY: releases the reference stashed in WM_NCCREATE.
                unsafe {
                    let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    if raw != 0 {
                        drop(Rc::from_raw(raw as *const Shared));
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            });
        }
        _ => {}
    }
    // SAFETY: the stashed pointer is live until WM_NCDESTROY; bump the
    // count so it survives this message.
    let shared = unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        Rc::increment_strong_count(raw);
        Rc::from_raw(raw)
    };
    guarded(Some(&shared), || {
        if !panicked(&shared) {
            match msg {
                WM_SIZE => fit(&shared, hwnd),
                WM_MOVE => moved(&shared, hwnd),
                WM_SHOWWINDOW => show(&shared, hwnd, wparam.0 != 0),
                WM_SETFOCUS => focus_page(&shared, hwnd),
                WM_TIMER => timer(&shared, hwnd, wparam.0),
                WM_GETOBJECT => {
                    if let Some(result) =
                        super::uia_provider::get_web_area_object(&shared, hwnd, wparam, lparam)
                    {
                        return result;
                    }
                }
                _ => {}
            }
        }
        // SAFETY: default handling for our own window.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    })
}

fn controller_of(shared: &Shared, host: HWND) -> Option<ICoreWebView2Controller> {
    let web = shared.appliance.web.try_borrow().ok()?;
    web.views
        .values()
        .find(|v| v.host == host)
        .and_then(|v| v.controller.clone())
}

/// Keep the page at the host's client size.
fn fit(shared: &Shared, host: HWND) {
    if let Some(controller) = controller_of(shared, host) {
        let mut rect = RECT::default();
        // SAFETY: plain query; the controller belongs to this thread.
        unsafe {
            let _ = GetClientRect(host, &mut rect);
            let _ = controller.SetBounds(rect);
        }
    }
}

/// `moved` (a top-level window, or a web view's host) changed position:
/// every web view at or under it is told, as WebView2 requires, so its
/// accessibility bounds and dialogs follow (`NotifyParentWindowPosition-
/// Changed`).
pub(super) fn moved(shared: &Shared, moved: HWND) {
    let controllers: Vec<(u64, ICoreWebView2Controller)> = {
        let Ok(web) = shared.appliance.web.try_borrow() else {
            return;
        };
        web.views
            .iter()
            .filter(|(_, v)| {
                // SAFETY: plain window-manager queries on live windows.
                v.host == moved || unsafe { IsChild(moved, v.host) }.as_bool()
            })
            .filter_map(|(&id, v)| Some((id, v.controller.clone()?)))
            .collect()
    };
    for (id, controller) in controllers {
        // Counted only when the call itself succeeds, so the test driver
        // sees the call WebView2 received, not the intent to make it.
        if notify_parent_moved(&controller) {
            if let Ok(mut web) = shared.appliance.web.try_borrow_mut() {
                if let Some(v) = web.views.get_mut(&id) {
                    v.position_notices += 1;
                }
            }
        }
    }
}

/// Tell `controller` its parent window moved; whether WebView2 took it.
fn notify_parent_moved(controller: &ICoreWebView2Controller) -> bool {
    // SAFETY: a controller of this thread.
    unsafe { controller.NotifyParentWindowPositionChanged() }.is_ok()
}

fn show(shared: &Shared, host: HWND, visible: bool) {
    if let Some(controller) = controller_of(shared, host) {
        // SAFETY: a controller of this thread.
        let _ = unsafe { controller.SetIsVisible(visible) };
    }
}

/// The host got focus: hand it to the page.
fn focus_page(shared: &Shared, host: HWND) {
    match controller_of(shared, host) {
        Some(controller) => {
            // SAFETY: a controller of this thread.
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
        None => {
            if let Ok(mut web) = shared.appliance.web.try_borrow_mut() {
                if let Some(v) = web.views.values_mut().find(|v| v.host == host) {
                    v.focus_wanted = true;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

/// The create params for a host window (an `Rc<Shared>` released in its
/// `WM_NCDESTROY`).
pub(super) fn create_params(shared: &Rc<Shared>) -> *const c_void {
    Rc::into_raw(shared.clone()) as *const c_void
}

/// A web view's host window exists: start its controller (and the
/// session's environment, the first time).
pub(super) fn created(shared: &Rc<Shared>, id: WidgetId, host: HWND) {
    let view = View::new(host);
    shared.appliance.web.borrow_mut().views.insert(id.0, view);
    start(shared, id);
}

/// View `id` waits for the environment (`Stage::Waiting`): ask for its
/// controller once there is one, starting the environment if needed.
fn start(shared: &Rc<Shared>, id: WidgetId) {
    let (env, host, until) = {
        let web = shared.appliance.web.borrow();
        let Some(v) = web.views.get(&id.0).filter(|v| v.stage == Stage::Waiting) else {
            return;
        };
        match &web.env {
            Env::Ready(env) => (Some(env.clone()), v.host, None),
            Env::Creating { until, .. } => (None, v.host, Some(*until)),
            Env::None | Env::Failed => (None, v.host, None),
        }
    };
    match (env, until) {
        (Some(env), _) => create_controller(shared, id, &env),
        // The environment's deadline is watched from each waiting view.
        (None, Some(until)) => arm(host, DEADLINE_TIMER, until),
        (None, None) => ensure_environment(shared),
    }
}

/// Set timer `timer` of `host` to run out at `when`.
fn arm(host: HWND, timer: usize, when: Instant) {
    let ms = when.saturating_duration_since(Instant::now()).as_millis();
    // SAFETY: a timer of a live window of this thread.
    unsafe { SetTimer(Some(host), timer, (ms as u32).max(1), None) };
}
/// The widget is being destroyed: close its controller first.
pub(super) fn destroyed(shared: &Shared, id: WidgetId) {
    let view = shared.appliance.web.borrow_mut().views.remove(&id.0);
    if let Some(controller) = view.and_then(|v| v.controller) {
        // SAFETY: a controller of this thread; closing releases the page.
        let _ = unsafe { controller.Close() };
    }
}

/// The session ends: close every controller and drop the environment
/// before COM is uninitialized.
pub(super) fn release_all(shared: &Shared) {
    let (views, _env) = {
        let mut web = shared.appliance.web.borrow_mut();
        (
            std::mem::take(&mut web.views),
            std::mem::replace(&mut web.env, Env::Failed),
        )
    };
    for controller in views.into_values().filter_map(|v| v.controller) {
        // SAFETY: as in `destroyed`.
        let _ = unsafe { controller.Close() };
    }
}

fn user_data_folder() -> Vec<u16> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "app".into());
    let folder = base.join("Aluminium").join(exe).join("WebView2");
    wide(&folder.to_string_lossy())
}

fn ensure_environment(shared: &Rc<Shared>) {
    let (attempt, until, waiting) = {
        let mut web = shared.appliance.web.borrow_mut();
        if !matches!(web.env, Env::None) {
            return;
        }
        let attempt = next_attempt();
        let until = Instant::now() + deadline(ENVIRONMENT_DEADLINE, Step::Environment, attempt);
        web.env = Env::Creating { attempt, until };
        let waiting: Vec<HWND> = web
            .views
            .values()
            .filter(|v| v.stage == Stage::Waiting)
            .map(|v| v.host)
            .collect();
        (attempt, until, waiting)
    };
    for host in waiting {
        arm(host, DEADLINE_TIMER, until);
    }
    // WebView2 needs a single-threaded apartment on this thread.
    super::util::session_com(shared);
    let weak = Rc::downgrade(shared);
    let handler =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
            #[cfg(test)]
            if let Some((result, env)) = test_hooks::environment(&weak, attempt, result, env) {
                if let Some(shared) = weak.upgrade() {
                    protect(&shared, || environment_ready(&shared, attempt, result, env));
                }
            }
            #[cfg(not(test))]
            if let Some(shared) = weak.upgrade() {
                protect(&shared, || environment_ready(&shared, attempt, result, env));
            }
            Ok(())
        }));
    let folder = user_data_folder();
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    // SAFETY: the folder string outlives the call (WebView2 copies it).
    let started = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR(folder.as_ptr()),
            &options,
            &handler,
        )
    };
    if let Err(e) = started {
        trouble(shared, format!("WebView2 is unavailable: {e}"));
        shared.appliance.web.borrow_mut().env = Env::Failed;
    }
}

/// A number for a start or script evaluation, unique in the process.
fn next_attempt() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A step of a start, for its deadline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Environment,
    Controller,
}

/// The deadline of start `attempt` of `step` (a test may shorten one
/// whose answer it holds back).
fn deadline(normal: Duration, _step: Step, _attempt: u64) -> Duration {
    #[cfg(test)]
    if let Some(short) = test_hooks::deadline(_step, _attempt) {
        return short;
    }
    normal
}

fn environment_ready(
    shared: &Rc<Shared>,
    attempt: u64,
    result: windows::core::Result<()>,
    env: Option<ICoreWebView2Environment>,
) {
    let current = matches!(
        shared.appliance.web.borrow().env,
        Env::Creating { attempt: a, .. } if a == attempt
    );
    if !current {
        // A start that missed its deadline, or was replaced: its answer
        // belongs to no view.
        eprintln!("aluminium-windows: a late WebView2 environment is dropped");
        return;
    }
    let env = match (result, env) {
        (Ok(()), Some(env)) => env,
        (result, _) => {
            let what = format!("the WebView2 environment failed: {result:?}");
            environment_failed(shared, &what, code(&result));
            return;
        }
    };
    let waiting: Vec<WidgetId> = {
        let mut web = shared.appliance.web.borrow_mut();
        web.env = Env::Ready(env.clone());
        web.waiting()
    };
    for id in waiting {
        create_controller(shared, id, &env);
    }
}

/// The environment's start failed: each view waiting for it has failed a
/// start.
fn environment_failed(shared: &Rc<Shared>, why: &str, code: Option<HRESULT>) {
    let waiting = {
        let mut web = shared.appliance.web.borrow_mut();
        web.env = Env::None;
        web.waiting()
    };
    for id in waiting {
        restart(shared, id, why, code);
    }
}

fn create_controller(shared: &Rc<Shared>, id: WidgetId, env: &ICoreWebView2Environment) {
    let (host, attempt, until) = match shared.appliance.web.borrow_mut().views.get_mut(&id.0) {
        Some(v) if v.stage == Stage::Waiting => {
            let attempt = next_attempt();
            let until = Instant::now() + deadline(CONTROLLER_DEADLINE, Step::Controller, attempt);
            v.stage = Stage::Creating(attempt);
            v.attempt = attempt;
            v.until = Some(until);
            (v.host, attempt, until)
        }
        _ => return,
    };
    arm(host, DEADLINE_TIMER, until);
    let weak = Rc::downgrade(shared);
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |result, controller| {
            #[cfg(test)]
            let Some((result, controller)) =
                test_hooks::controller(&weak, id, attempt, result, controller)
            else {
                return Ok(());
            };
            match weak.upgrade() {
                Some(shared) => protect(&shared, || {
                    controller_ready(&shared, id, attempt, result, controller)
                }),
                None => {
                    if let Some(controller) = controller {
                        // SAFETY: the session is gone; release the page.
                        let _ = unsafe { controller.Close() };
                    }
                }
            }
            Ok(())
        },
    ));
    // SAFETY: host is a live window of this thread.
    if let Err(e) = unsafe { env.CreateCoreWebView2Controller(host, &handler) } {
        let what = format!("WebView2 controller creation failed: {e}");
        restart(shared, id, &what, Some(e.code()));
    }
}

/// The error a WebView2 callback came with.
fn code(result: &windows::core::Result<()>) -> Option<HRESULT> {
    result.as_ref().err().map(|e| e.code())
}

/// View `id` has lost its browser, or WebView2 refused it one or did not
/// make it in time: start again from a new environment after a pause,
/// unless that cannot help or was tried often enough. Returns whether it
/// starts again.
fn restart(shared: &Rc<Shared>, id: WidgetId, why: &str, code: Option<HRESULT>) -> bool {
    let (controller, host, pause, lost) = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return false;
        };
        if v.stage == Stage::Exhausted {
            return false;
        }
        if fresh_allowance(v.loaded_at, Instant::now()) {
            v.retries = 0;
        }
        let controller = v.reset();
        let pause = retry_pause(v.retries, code, v.allowance());
        let mut lost = None;
        match pause {
            Some(_) => {
                v.retries += 1;
                v.restarts += 1;
                v.stage = Stage::BackingOff;
            }
            None => {
                v.stage = Stage::Exhausted;
                v.failed = true;
                let url = v
                    .initial_url
                    .clone()
                    .or_else(|| v.last_url.clone())
                    .unwrap_or_default();
                v.failed_url = Some((url.clone(), v.initial_load));
                // A page that was up lost its process; a view that never
                // had one has no engine that works.
                let reason = match v.had_page {
                    true => WebViewFailureReason::ProcessEnded,
                    false => WebViewFailureReason::EngineUnavailable,
                };
                lost = Some(WebViewFailure::new(id, url, reason).detail(why));
                let dropped = std::mem::take(&mut v.queue).len();
                if dropped > 0 {
                    eprintln!(
                        "aluminium-windows: a web view gave up; {dropped} waiting message(s) \
                         dropped"
                    );
                }
            }
        }
        let host = v.host;
        // The environment's browser is gone; views that still wait for a
        // controller of it hear of that themselves.
        if matches!(web.env, Env::Ready(_)) {
            web.env = Env::None;
        }
        (controller, host, pause, lost)
    };
    // SAFETY: a controller of this thread (its browser may be gone), and
    // timers of a live window of this thread.
    unsafe {
        if let Some(controller) = controller {
            let _ = controller.Close();
        }
        let _ = KillTimer(Some(host), DEADLINE_TIMER);
        let _ = KillTimer(Some(host), RETRY_TIMER);
        if let Some(ms) = pause {
            SetTimer(Some(host), RETRY_TIMER, ms, None);
        }
    }
    match pause {
        Some(_) => eprintln!("aluminium-windows: {why}; starting WebView2 again"),
        None => trouble(shared, format!("{why}; the web view stays blank")),
    }
    if let Some(failure) = lost {
        report_failure(shared, failure);
    }
    pause.is_some()
}

/// Whether a view whose page loaded at `loaded_at` has a new allowance of
/// starts at `now`: the page stayed up for [`CALM`].
fn fresh_allowance(loaded_at: Option<Instant>, now: Instant) -> bool {
    loaded_at.is_some_and(|t| now.saturating_duration_since(t) >= CALM)
}

/// The pause before a view that has started its browser again `retries`
/// times of its `allowance` does so once more; `None`: it gives up.
fn retry_pause(retries: u32, code: Option<HRESULT>, allowance: u32) -> Option<u32> {
    let helps = code != Some(HRESULT::from_win32(ERROR_INVALID_STATE.0));
    // The pause stops growing after a few: an app may allow many.
    (helps && retries < allowance).then(|| RETRY_MS << retries.min(RETRIES))
}

/// A timer of web view host `host` ran out.
fn timer(shared: &Rc<Shared>, host: HWND, timer: usize) {
    if timer != RETRY_TIMER && timer != DEADLINE_TIMER {
        return;
    }
    // SAFETY: a timer of this live window.
    let _ = unsafe { KillTimer(Some(host), timer) };
    let (id, stage, until, env_until) = {
        let mut web = shared.appliance.web.borrow_mut();
        let env_until = match &web.env {
            Env::Creating { until, .. } => Some(*until),
            _ => None,
        };
        let Some((id, v)) = web.views.iter_mut().find(|(_, v)| v.host == host) else {
            return;
        };
        // A pause runs out: the view waits for the environment again. A
        // pause timer of an earlier stage does nothing.
        if timer == RETRY_TIMER && v.stage == Stage::BackingOff {
            v.stage = Stage::Waiting;
        }
        (WidgetId(*id), v.stage, v.until, env_until)
    };
    let now = Instant::now();
    match (timer, stage) {
        (RETRY_TIMER, Stage::Waiting) => start(shared, id),
        (DEADLINE_TIMER, Stage::Creating(_)) => match until {
            Some(until) if until > now => arm(host, DEADLINE_TIMER, until),
            _ => {
                let what = format!(
                    "WebView2 did not make a web view's controller in {} s",
                    CONTROLLER_DEADLINE.as_secs()
                );
                restart(shared, id, &what, None);
            }
        },
        (DEADLINE_TIMER, Stage::Waiting) => match env_until {
            Some(until) if until > now => arm(host, DEADLINE_TIMER, until),
            Some(_) => {
                let what = format!(
                    "WebView2 did not start its environment in {} s",
                    ENVIRONMENT_DEADLINE.as_secs()
                );
                environment_failed(shared, &what, None);
            }
            None => {}
        },
        _ => {}
    }
}

/// A WebView2 process of view `id`'s start `attempt` ended. Without the
/// browser process nothing of the view works any more; WebView2 restarts
/// or reports the others itself.
fn process_failed(
    shared: &Rc<Shared>,
    id: WidgetId,
    attempt: u64,
    args: ICoreWebView2ProcessFailedEventArgs,
) {
    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
    // SAFETY: an out-parameter of a live event's arguments.
    let known = unsafe { args.ProcessFailedKind(&mut kind) }.is_ok();
    let current = shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .is_some_and(|v| v.stage == Stage::Ready && v.attempt == attempt);
    if known && current && kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
        restart(shared, id, "a web view's browser process exited", None);
    } else if known && current && kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
        page_process_ended(shared, id);
    }
}

/// The process rendering view `id`'s page ended (WebView2 shows its error
/// page): load the page again, as often in a row as the app allows; then
/// leave the view blank and report `ProcessEnded`.
fn page_process_ended(shared: &Rc<Shared>, id: WidgetId) {
    let (webview, lost) = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        let Some(webview) = v.webview.clone() else {
            return;
        };
        if fresh_allowance(v.loaded_at, Instant::now()) {
            v.retries = 0;
        }
        v.has_page = false;
        v.hold_document();
        if v.retries < v.max_restarts {
            v.retries += 1;
            v.restarts += 1;
            v.loaded_at = None;
            (webview, None)
        } else {
            let (url, load) = v
                .pending_request()
                .unwrap_or_else(|| (v.document_url(&webview), Load::Restore));
            v.failed = true;
            v.failed_url = Some((url.clone(), load));
            v.blanked = true;
            if let Some(controller) = &v.controller {
                // SAFETY: a controller of this thread.
                let _ = unsafe { controller.SetIsVisible(false) };
            }
            let failure = WebViewFailure::new(id, url, WebViewFailureReason::ProcessEnded)
                .detail("the page's render process ended");
            (webview, Some(failure))
        }
    };
    match lost {
        Some(failure) => {
            trouble(
                shared,
                "a web view's page process ended; the view stays blank".into(),
            );
            report_failure(shared, failure);
        }
        None => {
            eprintln!("aluminium-windows: a web view's page process ended; loading it again");
            reload_own(shared, id, &webview);
        }
    }
}

/// Reload the page `webview` shows as the host's own load, as `navigate`
/// starts one: a reload the app asked for and an automatic restart are
/// never put to the app's navigation policy.
fn reload_own(shared: &Rc<Shared>, id: WidgetId, webview: &ICoreWebView2) {
    let pending = shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .and_then(View::pending_request);
    if let Some((url, load)) = pending {
        navigate(shared, id, url, load);
        return;
    }
    let (url, request) = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        let url = v.document_url(webview);
        let request = v.next_request;
        v.next_request += 1;
        v.host_requests.push_back(HostRequest {
            id: request,
            load: Load::Restore,
            url: canonical(&url),
        });
        v.retarget(Target::NextLoad, Target::Request(request));
        (url, request)
    };
    // SAFETY: a web view of this thread.
    if let Err(e) = unsafe { webview.Reload() } {
        eprintln!("aluminium-windows: WebView2 could not reload {url:?}: {e}");
        if let Some(v) = shared.appliance.web.borrow_mut().views.get_mut(&id.0) {
            v.host_requests.retain(|r| r.id != request);
            v.drop_waiting(Target::Request(request), "could not start");
        }
    }
}

/// `Prop::MaxRestarts`.
pub(super) fn set_max_restarts(shared: &Shared, id: WidgetId, max: u32) {
    if let Some(v) = shared.appliance.web.borrow_mut().views.get_mut(&id.0) {
        v.max_restarts = max;
    }
}

/// `ReloadWebView`: load again what the view is for, the page shown or,
/// after a failure, the address that failed, with a new allowance of
/// restarts. A view that gave up starts again.
pub(super) fn reload(shared: &Rc<Shared>, id: WidgetId) {
    send_rest(shared, id);
    enum Then {
        Start,
        Navigate(String, Load),
        Reload(ICoreWebView2),
        Nothing,
    }
    let then = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        v.retries = 0;
        if v.stage == Stage::Exhausted {
            v.stage = Stage::Waiting;
            if let Some((url, load)) = v.failed_url.take() {
                v.initial_url = Some(url);
                v.initial_load = load;
            }
            Then::Start
        } else if let Some((url, load)) = v.failed_url.take().filter(|_| v.failed || v.blanked) {
            Then::Navigate(url, load)
        } else {
            match v.webview.clone() {
                Some(webview) => Then::Reload(webview),
                None => Then::Nothing,
            }
        }
    };
    match then {
        Then::Start => start(shared, id),
        Then::Navigate(url, load) => navigate(shared, id, url, load),
        Then::Reload(webview) => reload_own(shared, id, &webview),
        Then::Nothing => {}
    }
}

/// Run a WebView2 callback body with panics contained as in a window
/// procedure: recorded for the session's loop, which then stops.
fn protect(shared: &Rc<Shared>, body: impl FnOnce()) {
    guarded(Some(shared), || {
        if !panicked(shared) {
            body();
        }
        LRESULT(0)
    });
}

fn controller_ready(
    shared: &Rc<Shared>,
    id: WidgetId,
    attempt: u64,
    result: windows::core::Result<()>,
    controller: Option<ICoreWebView2Controller>,
) {
    let host = {
        let web = shared.appliance.web.borrow();
        match web.views.get(&id.0) {
            Some(v) if v.stage == Stage::Creating(attempt) => Some(v.host),
            _ => None,
        }
    };
    let Some(host) = host else {
        // Destroyed meanwhile, or a start that missed its deadline or was
        // replaced: the answer belongs to no view now.
        if let Some(controller) = controller {
            eprintln!("aluminium-windows: a late WebView2 controller is dropped");
            // SAFETY: a controller of this thread.
            let _ = unsafe { controller.Close() };
        }
        return;
    };
    let Some(controller) = controller.filter(|_| result.is_ok()) else {
        let what = format!("WebView2 controller failed: {result:?}");
        restart(shared, id, &what, code(&result));
        return;
    };
    if let Some(v) = shared.appliance.web.borrow_mut().views.get_mut(&id.0) {
        v.stage = Stage::Ready;
        v.until = None;
    }
    // SAFETY: a controller of this thread.
    let webview = match unsafe { controller.CoreWebView2() } {
        Ok(webview) => webview,
        Err(e) => {
            let what = format!("the WebView2 controller has no page: {e}");
            restart(shared, id, &what, Some(e.code()));
            return;
        }
    };
    let weak = Rc::downgrade(shared);
    // SAFETY (block): COM calls on objects of this thread; the handlers
    // are 'static closures holding only a weak session reference.
    unsafe {
        if let Ok(settings) = webview.Settings() {
            let _ = settings.SetIsStatusBarEnabled(false);
        }
        let _ = KillTimer(Some(host), DEADLINE_TIMER);
        let mut token = 0i64;
        let failed = weak.clone();
        let _ = webview.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
                if let (Some(shared), Some(args)) = (failed.upgrade(), args) {
                    protect(&shared, || process_failed(&shared, id, attempt, args));
                }
                Ok(())
            })),
            &mut token,
        );
        let _ = webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(handler(&weak, id, navigation_starting)),
            &mut token,
        );
        let _ = webview.add_ContentLoading(
            &ContentLoadingEventHandler::create(handler(&weak, id, content_loading)),
            &mut token,
        );
        let _ = webview.add_SourceChanged(
            &SourceChangedEventHandler::create(handler(&weak, id, source_changed)),
            &mut token,
        );
        let _ = webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(handler(&weak, id, navigation_completed)),
            &mut token,
        );
        let _ = webview.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(bare_handler(&weak, id, title_changed)),
            &mut token,
        );
        let _ = webview.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(handler(&weak, id, message_received)),
            &mut token,
        );
        let _ = webview.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(handler(&weak, id, new_window_requested)),
            &mut token,
        );
        let _ = controller.add_MoveFocusRequested(
            &MoveFocusRequestedEventHandler::create(handler(&weak, id, move_focus_requested)),
            &mut token,
        );
        // Focus moving in or out of the page happens in the browser
        // process: report it now rather than at the next message.
        let _ = controller.add_GotFocus(
            &FocusChangedEventHandler::create(bare_handler(&weak, id, got_focus)),
            &mut token,
        );
        let _ = controller.add_LostFocus(
            &FocusChangedEventHandler::create(bare_handler(&weak, id, focus_changed)),
            &mut token,
        );
        let mut rect = RECT::default();
        let _ = GetClientRect(host, &mut rect);
        let _ = controller.SetBounds(rect);
        let _ = controller.SetIsVisible(IsWindowVisible(host).as_bool());
    }
    let focus = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        v.controller = Some(controller.clone());
        v.webview = Some(webview.clone());
        std::mem::take(&mut v.focus_wanted)
    };
    if focus {
        // SAFETY: a controller of this thread.
        let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
    }
    // The page API first; the first navigation waits for it.
    let weak = Rc::downgrade(shared);
    let report = shared.appliance.web.borrow().log_received;
    let script = wide(&aluminium_web_bridge::script(
        "window.chrome.webview.postMessage.bind(window.chrome.webview)",
        if report { RECEIVED_REPORT } else { "" },
    ));
    let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
        move |_result, _id| {
            if let Some(shared) = weak.upgrade() {
                protect(&shared, || started(&shared, id));
            }
            Ok(())
        },
    ));
    // SAFETY: the script outlives the call (WebView2 copies it).
    if unsafe { webview.AddScriptToExecuteOnDocumentCreated(PCWSTR(script.as_ptr()), &done) }
        .is_err()
    {
        started(shared, id);
    }
}

/// An event handler body for WebView2's `(sender, args)` callbacks.
type Body<A> = fn(&Rc<Shared>, WidgetId, A);

#[allow(clippy::type_complexity)]
fn handler<S: 'static, A: 'static>(
    weak: &Weak<Shared>,
    id: WidgetId,
    body: Body<A>,
) -> Box<dyn FnMut(Option<S>, Option<A>) -> windows::core::Result<()>> {
    let weak = weak.clone();
    Box::new(move |_sender, args| {
        if let (Some(shared), Some(args)) = (weak.upgrade(), args) {
            protect(&shared, || body(&shared, id, args));
        }
        Ok(())
    })
}

/// A handler for an event whose args WebView2 passes as null (an
/// `IUnknown` that is always `None`: `DocumentTitleChanged`, `GotFocus`,
/// `LostFocus`), which [`handler`] would drop.
#[allow(clippy::type_complexity)]
fn bare_handler<S: 'static, A: 'static>(
    weak: &Weak<Shared>,
    id: WidgetId,
    body: fn(&Rc<Shared>, WidgetId),
) -> Box<dyn FnMut(Option<S>, Option<A>) -> windows::core::Result<()>> {
    let weak = weak.clone();
    Box::new(move |_sender, _args| {
        if let Some(shared) = weak.upgrade() {
            protect(&shared, || body(&shared, id));
        }
        Ok(())
    })
}

/// The page API is in place: start the app's URL, if it has one.
fn started(shared: &Rc<Shared>, id: WidgetId) {
    let url = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        v.started = true;
        v.initial_url.take().map(|url| (url, v.initial_load))
    };
    if let Some((url, load)) = url {
        navigate(shared, id, url, load);
    }
}

// ---------------------------------------------------------------------------
// Props and mutations
// ---------------------------------------------------------------------------

/// `Prop::Url`: navigate there without asking. A new URL has a new
/// allowance of starts; a view that gave up starts again for it.
pub(super) fn set_url(shared: &Rc<Shared>, id: WidgetId, url: String) {
    // Before the new address decides who may have them.
    send_rest(shared, id);
    let (ready, revive) = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        v.bridge.declare(&url);
        // Only the latest Url may establish a redirect destination.
        v.current_load = Load::Page;
        for earlier in &mut v.host_requests {
            earlier.load = Load::Page;
        }
        v.last_url = Some(url.clone());
        v.retries = 0;
        v.failed_url = None;
        let revive = v.stage == Stage::Exhausted;
        if revive {
            v.stage = Stage::Waiting;
        }
        if !v.started {
            // A newer URL replaces one that has not started.
            v.initial_url = Some(url.clone());
            v.initial_load = Load::Declare;
            v.failed = false;
        }
        (v.started, revive)
    };
    if revive {
        start(shared, id);
    } else if ready {
        navigate(shared, id, url, Load::Declare);
    }
}

/// Start a navigation of the host's own: it is not asked about.
fn navigate(shared: &Rc<Shared>, id: WidgetId, url: String, load: Load) {
    let webview = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        let Some(webview) = v.webview.clone() else {
            v.initial_url = Some(url);
            v.initial_load = load;
            return;
        };
        if std::mem::take(&mut v.blanked) {
            if let Some(controller) = &v.controller {
                // SAFETY: a controller of this thread.
                let _ = unsafe { controller.SetIsVisible(true) };
            }
        }
        let request = v.next_request;
        v.next_request += 1;
        v.host_requests.push_back(HostRequest {
            id: request,
            load,
            url: canonical(&url),
        });
        v.retarget(Target::NextLoad, Target::Request(request));
        v.failed = false;
        (webview, request)
    };
    let (webview, request) = webview;
    let url_w = wide(&url);
    // SAFETY: a web view of this thread; the string outlives the call.
    if let Err(e) = unsafe { webview.Navigate(PCWSTR(url_w.as_ptr())) } {
        eprintln!("aluminium-windows: WebView2 could not navigate to {url:?}: {e}");
        {
            let mut web = shared.appliance.web.borrow_mut();
            if let Some(v) = web.views.get_mut(&id.0) {
                v.host_requests.retain(|r| r.id != request);
                v.drop_waiting(Target::Request(request), "could not start");
                v.failed = true;
                v.failed_url = Some((url.clone(), load));
            }
        }
        let failure = WebViewFailure::new(id, url, WebViewFailureReason::Other)
            .detail(format!("WebView2 could not navigate: {e}"));
        report_failure(shared, failure);
    }
}

/// `DecideNavigation`: the core's answer to a request.
pub(super) fn decide(shared: &Rc<Shared>, id: WidgetId, navigation: u64, allow: bool) {
    let late = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        if !allow {
            v.navigations_refused += 1;
        }
        match v.deferred.remove(&navigation) {
            Some(url) => {
                v.resolve_policy(navigation, allow, true);
                Some(url)
            }
            None => {
                v.decisions.insert(navigation, allow);
                None
            }
        }
    };
    if let (Some(url), true) = (late, allow) {
        // Cancelled while the core could not be asked: start it now as
        // the host's own.
        navigate(shared, id, url, Load::Page);
    } else if !allow {
        drive(shared, id);
    }
}

/// `PostWebMessage`: deliver now, or when the page being loaded is ready
/// (see the module docs).
pub(super) fn post_message(shared: &Rc<Shared>, id: WidgetId, message: String) {
    {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        if v.stage == Stage::Exhausted {
            eprintln!(
                "aluminium-windows: web view {} gave up starting; message dropped",
                id.0
            );
            return;
        }
        let target = if v.loading() || !v.has_page {
            if !v.loading() && v.failed {
                eprintln!(
                    "aluminium-windows: web view {} shows no page; message dropped",
                    id.0
                );
                return;
            }
            v.target()
        } else {
            Target::Document
        };
        if target != Target::Document && !v.has_room(&v.queue, &message) {
            return;
        }
        v.queue.push((target, message));
    }
    drive(shared, id);
}

/// Send the document shown its next bridge script, if one may go now.
/// The script checks the document's key itself, so it does nothing in any
/// other document that is there by the time it runs. WebView2 dispatches
/// protocol calls in order but does not promise to run them in order: the
/// next one waits for the answer. A commit or the end of the process
/// retires the call under way.
fn drive(shared: &Rc<Shared>, id: WidgetId) {
    let (view, script, call) = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        let Some(view) = v.webview.clone() else {
            return;
        };
        let Some((script, sent)) = v.next_script() else {
            return;
        };
        let call = next_attempt();
        v.evaluating = Some(Evaluation { call, sent });
        (view, script, call)
    };
    let weak = Rc::downgrade(shared);
    let result = evaluate(&view, &script, move |result| {
        if let Some(shared) = weak.upgrade() {
            protect(&shared, || evaluated(&shared, id, call, result));
        }
    });
    if let Err(e) = result {
        evaluated(shared, id, call, Err(e));
    }
}

/// WebView2's answer to a bridge script. A script that threw has run.
fn evaluated(shared: &Rc<Shared>, id: WidgetId, call: u64, result: Result<String, String>) {
    {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        if v.evaluating.as_ref().map(|e| e.call) != Some(call) {
            return;
        }
        if let Err(e) = result {
            if !std::mem::replace(&mut v.evaluation_failed, true) {
                // The document or its process is most likely going away,
                // and that event settles the queue. If not, the next one
                // or the next post tries once more.
                v.unsend();
                return;
            }
            eprintln!("aluminium-windows: WebView2 could not run a bridge script: {e}");
        }
        v.evaluation_failed = false;
        v.evaluating = None;
    }
    drive(shared, id);
}

/// The app is about to load something else itself: first send the page
/// shown what was posted for it, without waiting for each answer.
fn send_rest(shared: &Shared, id: WidgetId) {
    let (view, scripts) = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        let Some(view) = v.webview.clone() else {
            return;
        };
        (view, v.rest())
    };
    for script in scripts {
        if let Err(e) = evaluate(&view, &script, |_| {}) {
            eprintln!("aluminium-windows: WebView2 could not run a bridge script: {e}");
        }
    }
}

// ---------------------------------------------------------------------------
// WebView2 events
// ---------------------------------------------------------------------------

/// The comparable form of a URL: its WHATWG serialisation, as a browser
/// writes it (scheme and host lowercased, IDNA, default port dropped, dot
/// segments resolved, an empty path as `/`, percent-encoding normalised).
/// Text that does not parse compares as itself.
fn canonical(url: &str) -> String {
    let url = url.trim();
    Url::parse(url).map_or_else(|_| url.to_owned(), String::from)
}

fn navigation_starting(
    shared: &Rc<Shared>,
    id: WidgetId,
    args: ICoreWebView2NavigationStartingEventArgs,
) {
    let mut uri = PWSTR::null();
    let mut navigation = 0u64;
    let mut user = BOOL(0);
    let mut redirected = BOOL(0);
    // SAFETY: out-parameters of a live event's arguments.
    unsafe {
        let _ = args.Uri(&mut uri);
        let _ = args.NavigationId(&mut navigation);
        let _ = args.IsUserInitiated(&mut user);
        let _ = args.IsRedirected(&mut redirected);
    }
    let uri = take_string(uri);
    // The host's own navigation (the app's `Url`)?
    {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        if !redirected.as_bool() {
            if let Some(pos) = v.find_request(&uri) {
                // It retires the older requests it superseded; its messages
                // now wait for this navigation.
                let load = v.host_requests[pos].load;
                let request = v.retire(pos);
                v.retarget(Target::Request(request), Target::Navigation(navigation));
                begin(v, navigation, &uri);
                v.current_load = load;
                return;
            }
        }
        v.considering = Some(navigation);
    }
    let kind = if redirected.as_bool() {
        NavigationKind::Redirect
    } else {
        let mut kind = COREWEBVIEW2_NAVIGATION_KIND::default();
        // SAFETY: an optional newer interface of the same arguments.
        let known = args
            .cast::<ICoreWebView2NavigationStartingEventArgs3>()
            .is_ok_and(|a| unsafe { a.NavigationKind(&mut kind) }.is_ok());
        match kind {
            COREWEBVIEW2_NAVIGATION_KIND_BACK_OR_FORWARD if known => NavigationKind::BackForward,
            COREWEBVIEW2_NAVIGATION_KIND_RELOAD if known => NavigationKind::Reload,
            _ if user.as_bool() => NavigationKind::LinkActivated,
            _ => NavigationKind::Other,
        }
    };
    dispatch_event(
        shared,
        Event::NavigationRequested(NavigationRequest::new(id, navigation, uri.clone()).kind(kind)),
    );
    let mut web = shared.appliance.web.borrow_mut();
    let decision = match web.views.get_mut(&id.0) {
        Some(v) => {
            let decision = v.decisions.remove(&navigation);
            if let Some(allow) = decision {
                v.resolve_policy(navigation, allow, false);
            }
            match decision {
                Some(true) => begin(v, navigation, &uri),
                Some(false) => {}
                // The core could not be asked now: cancel, and start it
                // again if the late answer allows it.
                None => {
                    v.deferred.insert(navigation, uri);
                }
            }
            decision
        }
        None => Some(false),
    };
    drop(web);
    if decision != Some(true) {
        // SAFETY: the event's arguments are live for the handler.
        let _ = unsafe { args.SetCancel(true) };
        drive(shared, id);
    }
}

/// A navigation the host started or allowed is under way: messages now
/// wait for its page.
fn begin(v: &mut View, navigation: u64, url: &str) {
    // WebView2 keeps the navigation ID through server redirects.
    if v.current != Some(navigation) {
        v.current_load = Load::Page;
    }
    v.current = Some(navigation);
    v.committed = false;
    v.failed = false;
    v.navigating_url = Some(url.to_owned());
}

/// Why a navigation that completed without success failed, if it did: a
/// load that was stopped (a newer one, `window.stop()`, a download) has
/// not, nor has one the server answered, whatever its status.
fn failure_reason(
    status: COREWEBVIEW2_WEB_ERROR_STATUS,
    http_status: i32,
) -> Option<WebViewFailureReason> {
    use WebViewFailureReason as R;
    if http_status != 0 {
        return None;
    }
    Some(match status {
        COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
        | COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED
        | COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED => return None,
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => R::HostNotFound,
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET
        | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED
        | COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE => R::Unreachable,
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => R::TimedOut,
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID => R::Certificate,
        _ => R::Other,
    })
}

fn content_loading(shared: &Rc<Shared>, id: WidgetId, args: ICoreWebView2ContentLoadingEventArgs) {
    let mut error_page = BOOL(0);
    let mut navigation = 0u64;
    // SAFETY: out-parameters of a live event's arguments.
    unsafe {
        let _ = args.IsErrorPage(&mut error_page);
        let _ = args.NavigationId(&mut navigation);
    }
    let committed = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        // A new document replaces the page: none is ready until it loads.
        v.has_page = false;
        if v.current == Some(navigation) {
            v.committed = true;
        } else if error_page.as_bool() {
            // WebView2's own page after the page's process ended, which
            // may arrive before that event: the page is to come back.
            v.hold_document();
            return;
        }
        v.clear_document();
        if error_page.as_bool() || v.current != Some(navigation) {
            return;
        }
        v.webview.clone().map(|w| {
            // Only the URI of this NavigationStarting can fill in the
            // missing Source. A page load still commits as Load::Page.
            v.data_url = v
                .navigating_url
                .as_ref()
                .filter(|url| {
                    url.get(..5)
                        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
                })
                .cloned();
            let url = v.document_url(&w);
            let load = std::mem::replace(&mut v.current_load, Load::Restore);
            v.binding = Some(v.bridge.commit(&url, load));
            url
        })
    };
    if let Some(url) = committed {
        drive(shared, id);
        went_to(shared, id, &url);
        dispatch_event(shared, Event::WebViewNavigated { id, url });
    }
}

/// Remember where the page went, for a browser that starts again (a URL
/// the app asked for since, not started yet, still wins).
fn went_to(shared: &Shared, id: WidgetId, url: &str) {
    if let Some(v) = shared.appliance.web.borrow_mut().views.get_mut(&id.0) {
        if v.host_requests.is_empty() {
            v.last_url = Some(url.to_owned());
        }
    }
}

fn source(webview: &ICoreWebView2) -> String {
    let mut uri = PWSTR::null();
    // SAFETY: an out-parameter WebView2 fills with a CoTaskMem string.
    let _ = unsafe { webview.Source(&mut uri) };
    take_string(uri)
}

fn source_changed(shared: &Rc<Shared>, id: WidgetId, args: ICoreWebView2SourceChangedEventArgs) {
    let mut new_document = BOOL(0);
    // SAFETY: an out-parameter of a live event's arguments.
    let _ = unsafe { args.IsNewDocument(&mut new_document) };
    if new_document.as_bool() {
        return; // reported when its content loads
    }
    // A same-document change (a new fragment): WebView2 raises no
    // `NavigationStarting` for it, so a host request for this URL retires
    // here, and its messages go to the page, which stays.
    let found = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        v.webview.clone().map(|webview| {
            let url = v.document_url(&webview);
            if let Some(pos) = v.find_request(&url) {
                v.fragment(pos);
            }
            url
        })
    };
    if let Some(url) = found {
        // The fragment's messages precede any from on_navigated.
        drive(shared, id);
        went_to(shared, id, &url);
        dispatch_event(shared, Event::WebViewNavigated { id, url });
    }
}

fn navigation_completed(
    shared: &Rc<Shared>,
    id: WidgetId,
    args: ICoreWebView2NavigationCompletedEventArgs,
) {
    let mut success = BOOL(0);
    let mut navigation = 0u64;
    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
    let mut http_status = 0i32;
    // SAFETY: out-parameters of a live event's arguments, and of an
    // optional newer interface of them.
    unsafe {
        let _ = args.IsSuccess(&mut success);
        let _ = args.NavigationId(&mut navigation);
        let _ = args.WebErrorStatus(&mut status);
        if let Ok(args) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
            let _ = args.HttpStatusCode(&mut http_status);
        }
    }
    let mut failure = None;
    {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        let target = Target::Navigation(navigation);
        if v.current != Some(navigation) {
            // A refused, superseded or same-document navigation: the page
            // shown is unchanged, and messages that waited for a
            // superseded load go nowhere. One cancelled only until the
            // app answers keeps its own.
            if !v.deferred.contains_key(&navigation) {
                v.drop_waiting(target, "was superseded");
            }
            return;
        }
        v.current = None;
        let url = v.navigating_url.take().unwrap_or_default();
        if success.as_bool() {
            v.has_page = true;
            v.had_page = true;
            v.failed = false;
            v.failed_url = None;
            v.loaded_at.get_or_insert_with(Instant::now);
            v.finish(navigation);
        } else {
            // Failed after it committed: no page of ours is shown (an
            // error page loaded instead). Failed before (refused,
            // cancelled, unreachable without an error page): the old page
            // may remain visible. Delivery checks the current declaration.
            if v.committed {
                v.has_page = false;
            }
            v.drop_waiting(target, "failed");
            v.failed = true;
            if let Some(reason) = failure_reason(status, http_status) {
                failure = Some(
                    WebViewFailure::new(id, url.clone(), reason)
                        .detail(format!("WebView2 web error status {}", status.0)),
                );
                v.failed_url = Some((url, v.current_load));
            }
        }
    }
    if let Some(failure) = failure {
        report_failure(shared, failure);
    }
    drive(shared, id);
}

fn title_changed(shared: &Rc<Shared>, id: WidgetId) {
    let webview = shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .and_then(|v| v.webview.clone());
    let Some(webview) = webview else {
        return;
    };
    let mut title = PWSTR::null();
    // SAFETY: an out-parameter WebView2 fills with a CoTaskMem string.
    let _ = unsafe { webview.DocumentTitle(&mut title) };
    let title = take_string(title);
    let Some(source) = url(shared, id) else {
        return;
    };
    if !is_page_title(&title, &source) {
        return;
    }
    dispatch_event(shared, Event::WebViewTitleChanged { id, title });
}

/// Whether WebView2's `title` for a page at `url` is the page's own: for
/// a page with no (or an empty) `<title>` it reports the URL instead (a
/// file's name for a file), which AppKit and the headless reference do not report as a title.
fn is_page_title(title: &str, url: &str) -> bool {
    fn bare(s: &str) -> &str {
        s.split_once("://")
            .map_or(s, |(_, rest)| rest)
            .trim_start_matches('/')
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or(path);
    !title.is_empty()
        && title != url
        && bare(title) != bare(url)
        && !(url.starts_with("file:") && title == name)
}

fn message_received(
    shared: &Rc<Shared>,
    id: WidgetId,
    args: ICoreWebView2WebMessageReceivedEventArgs,
) {
    let mut message = PWSTR::null();
    // SAFETY: an out-parameter; fails for a message that is not a string.
    if unsafe { args.TryGetWebMessageAsString(&mut message) }.is_ok() {
        let text = take_string(message);
        let mut uri = PWSTR::null();
        // SAFETY: the live event supplies the sending document's URI.
        let _ = unsafe { args.Source(&mut uri) };
        let uri = take_string(uri);
        let message = {
            let web = shared.appliance.web.borrow();
            let Some(v) = web.views.get(&id.0) else {
                return;
            };
            if text.is_empty() && v.current.is_some() && !v.committed {
                return;
            }
            let sender = v.sender_matches(&uri);
            v.bridge.incoming(sender, &text)
        };
        match message {
            Some(Incoming::Bind(binding)) => {
                if let Some(v) = shared.appliance.web.borrow_mut().views.get_mut(&id.0) {
                    v.binding = Some(binding);
                }
                drive(shared, id);
            }
            Some(Incoming::Message(message)) => {
                dispatch_event(
                    shared,
                    Event::WebViewMessage {
                        id,
                        message: message.to_owned(),
                    },
                );
            }
            None => {}
        }
        return;
    }
    // Not a string: the page API's report of a message it received, when
    // the test driver asked for them.
    let mut web = shared.appliance.web.borrow_mut();
    if !web.log_received {
        return;
    }
    let mut json = PWSTR::null();
    // SAFETY: an out-parameter WebView2 fills with a CoTaskMem string.
    let _ = unsafe { args.WebMessageAsJson(&mut json) };
    let json = take_string(json);
    let received = json
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .and_then(|s| s.trim().strip_prefix(RECEIVED_KEY))
        .and_then(|s| json_string(s.trim()));
    if let (Some(text), Some(view)) = (received, web.views.get_mut(&id.0)) {
        view.received.push(text);
    }
}

/// Decode one JSON string literal (the whole of `json`).
fn json_string(json: &str) -> Option<String> {
    let inner = json.strip_prefix('"')?.strip_suffix('"')?;
    let mut units: Vec<u16> = Vec::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u16; 2];
            units.extend_from_slice(c.encode_utf16(&mut buf));
            continue;
        }
        let unit = match chars.next()? {
            'n' => '\n' as u16,
            't' => '\t' as u16,
            'r' => '\r' as u16,
            'b' => 0x08,
            'f' => 0x0c,
            'u' => u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok()?,
            other => other as u16,
        };
        units.push(unit);
    }
    String::from_utf16(&units).ok()
}

fn new_window_requested(
    shared: &Rc<Shared>,
    id: WidgetId,
    args: ICoreWebView2NewWindowRequestedEventArgs,
) {
    let mut uri = PWSTR::null();
    let mut user = BOOL(0);
    // SAFETY: the event's arguments are live for the handler. Handled
    // with no new web view given: WebView2 opens no window.
    unsafe {
        let _ = args.Uri(&mut uri);
        let _ = args.IsUserInitiated(&mut user);
        let _ = args.SetHandled(true);
    }
    let uri = take_string(uri);
    let navigation = {
        let mut web = shared.appliance.web.borrow_mut();
        web.next_new_window += 1;
        let navigation = NEW_WINDOW_IDS | web.next_new_window;
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        v.considering = Some(navigation);
        navigation
    };
    let kind = if user.as_bool() {
        NavigationKind::LinkActivated
    } else {
        NavigationKind::Other
    };
    dispatch_event(
        shared,
        Event::NavigationRequested(
            NavigationRequest::new(id, navigation, uri.clone())
                .kind(kind)
                .new_window(true),
        ),
    );
    let decision = {
        let mut web = shared.appliance.web.borrow_mut();
        let Some(v) = web.views.get_mut(&id.0) else {
            return;
        };
        let decision = v.decisions.remove(&navigation);
        if let Some(allow) = decision {
            v.resolve_policy(navigation, allow, true);
        } else {
            v.deferred.insert(navigation, uri.clone());
        }
        decision
    };
    if decision == Some(true) {
        // Allowed: the page loads in this web view.
        navigate(shared, id, uri, Load::Page);
    } else {
        drive(shared, id);
    }
}

fn move_focus_requested(
    shared: &Rc<Shared>,
    id: WidgetId,
    args: ICoreWebView2MoveFocusRequestedEventArgs,
) {
    let mut reason = COREWEBVIEW2_MOVE_FOCUS_REASON::default();
    // SAFETY: an out-parameter of a live event's arguments.
    let _ = unsafe { args.Reason(&mut reason) };
    let previous = reason == COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS;
    if reason != COREWEBVIEW2_MOVE_FOCUS_REASON_NEXT && !previous {
        return;
    }
    let Some(host) = shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .map(|v| v.host)
    else {
        return;
    };
    // SAFETY: plain window-manager calls on live windows of this thread;
    // the next tab stop is the one Tab would go to.
    unsafe {
        let root = GetAncestor(host, GA_ROOT);
        if let Some(next) = super::keyboard::next_stop(shared, root, host, previous) {
            let _ = args.SetHandled(true);
            let _ = SetFocus(Some(next));
        }
    }
}

fn got_focus(shared: &Rc<Shared>, id: WidgetId) {
    super::drawn_menu::page_focused(shared);
    focus_changed(shared, id);
}

fn focus_changed(shared: &Rc<Shared>, _id: WidgetId) {
    super::dispatch::pump(shared);
}

// ---------------------------------------------------------------------------
// Test driver access
// ---------------------------------------------------------------------------

/// The web view object of widget `id`, once its controller exists.
pub(super) fn webview(shared: &Shared, id: WidgetId) -> Option<ICoreWebView2> {
    shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .and_then(|v| v.webview.clone())
}

/// Whether widget `id`'s page is loaded with no navigation pending.
/// Report `failure` to the core, counting it for [`failures_reported`].
fn report_failure(shared: &Rc<Shared>, failure: WebViewFailure) {
    if let Ok(mut web) = shared.appliance.web.try_borrow_mut() {
        if let Some(v) = web.views.get_mut(&failure.id.0) {
            v.failures_reported += 1;
        }
    }
    dispatch_event(shared, Event::WebViewLoadFailed(failure));
}

/// How many navigations of view `id` the core refused.
pub(super) fn navigations_refused(shared: &Shared, id: WidgetId) -> u32 {
    shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .map_or(0, |v| v.navigations_refused)
}

/// How many failures view `id` has reported.
pub(super) fn failures_reported(shared: &Shared, id: WidgetId) -> u32 {
    shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .map_or(0, |v| v.failures_reported)
}

pub(super) fn is_idle(shared: &Shared, id: WidgetId) -> bool {
    shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .is_some_and(|v| !v.loading() && (v.has_page || v.failed))
}

/// Why view `id` will get no page unless the app acts, if so: WebView2
/// is unavailable to the session, or the view gave up starting. (Another
/// view giving up says nothing about this one.)
pub(super) fn refusal(shared: &Shared, id: WidgetId) -> Option<String> {
    let web = shared.appliance.web.borrow();
    let gave_up = web
        .views
        .get(&id.0)
        .is_some_and(|v| v.stage == Stage::Exhausted);
    (gave_up || matches!(web.env, Env::Failed)).then(|| {
        web.trouble
            .clone()
            .unwrap_or_else(|| "the web view gave up starting".into())
    })
}

/// End the process rendering view `id`'s page, as a crash would (the
/// DevTools protocol's `Page.crash`); `false` without a page.
#[cfg(test)]
pub(super) fn crash_page(shared: &Shared, id: WidgetId) -> bool {
    let webview = shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .and_then(|v| v.webview.clone());
    let Some(webview) = webview else {
        return false;
    };
    // SAFETY: a web view of this thread; static strings.
    unsafe {
        webview
            .CallDevToolsProtocolMethod(
                w!("Page.crash"),
                w!("{}"),
                None::<&ICoreWebView2CallDevToolsProtocolMethodCompletedHandler>,
            )
            .is_ok()
    }
}

/// How often widget `id` started its browser again.
#[cfg(test)]
pub(super) fn restarts(shared: &Shared, id: WidgetId) -> u32 {
    let web = shared.appliance.web.borrow();
    web.views.get(&id.0).map_or(0, |v| v.restarts)
}

/// Whether widget `id` gave up starting (test driver).
#[cfg(test)]
pub(super) fn gave_up(shared: &Shared, id: WidgetId) -> bool {
    let web = shared.appliance.web.borrow();
    web.views
        .get(&id.0)
        .is_some_and(|v| v.stage == Stage::Exhausted)
}

#[cfg(test)]
pub(super) fn declaring(shared: &Shared, id: WidgetId) -> bool {
    let web = shared.appliance.web.borrow();
    web.views
        .get(&id.0)
        .is_some_and(|v| v.current.is_some() && !v.committed && v.current_load == Load::Declare)
}

/// How many messages widget `id` holds for a load (test driver).
#[cfg(test)]
pub(super) fn queued(shared: &Shared, id: WidgetId) -> usize {
    let web = shared.appliance.web.borrow();
    web.views.get(&id.0).map_or(0, |v| v.queue.len())
}

/// For this crate's tests: hold back or refuse WebView2's answers.
#[cfg(test)]
pub(super) mod test_hooks {
    use super::*;
    use std::cell::RefCell;

    /// What the next starts meet.
    #[derive(Default)]
    struct Hooks {
        /// Environment answers to hold back, and their deadline.
        environments: u32,
        /// Controller answers to hold back, and their deadline.
        controllers: u32,
        /// The deadline of a start whose answer is held back.
        deadline: Duration,
        /// Controller answers to turn into a refusal (`E_ABORT`).
        refusals: u32,
        /// The answers held back, to deliver late.
        held: Vec<Box<dyn FnOnce()>>,
        /// The starts whose answers are to be held back.
        holding: std::collections::HashSet<u64>,
    }

    thread_local! {
        static HOOKS: RefCell<Hooks> = RefCell::default();
    }

    /// Hold back the next `environments` environment answers and the next
    /// `controllers` controller answers; those starts get `deadline`.
    pub(in crate::win32) fn withhold(environments: u32, controllers: u32, deadline: Duration) {
        HOOKS.with(|h| {
            let mut h = h.borrow_mut();
            h.environments = environments;
            h.controllers = controllers;
            h.deadline = deadline;
        });
    }

    /// Turn the next `count` controller answers into refusals.
    pub(in crate::win32) fn refuse(count: u32) {
        HOOKS.with(|h| h.borrow_mut().refusals = count);
    }

    /// Deliver the answers held back, late; how many there were.
    pub(in crate::win32) fn deliver_held() -> usize {
        let held = HOOKS.with(|h| std::mem::take(&mut h.borrow_mut().held));
        let count = held.len();
        for answer in held {
            answer();
        }
        count
    }

    /// The deadline of start `attempt` of `step`, if its answer is to be
    /// held back.
    pub(super) fn deadline(step: Step, attempt: u64) -> Option<Duration> {
        HOOKS.with(|h| {
            let mut h = h.borrow_mut();
            let left = match step {
                Step::Environment => &mut h.environments,
                Step::Controller => &mut h.controllers,
            };
            if *left == 0 {
                return None;
            }
            *left -= 1;
            h.holding.insert(attempt);
            Some(h.deadline)
        })
    }

    /// An environment answer: passed on, or held back.
    pub(super) fn environment(
        weak: &Weak<Shared>,
        attempt: u64,
        result: windows::core::Result<()>,
        env: Option<ICoreWebView2Environment>,
    ) -> Option<(windows::core::Result<()>, Option<ICoreWebView2Environment>)> {
        HOOKS.with(|h| {
            let mut h = h.borrow_mut();
            if !h.holding.remove(&attempt) {
                return Some((result, env));
            }
            let weak = weak.clone();
            h.held.push(Box::new(move || {
                if let Some(shared) = weak.upgrade() {
                    protect(&shared, || environment_ready(&shared, attempt, result, env));
                }
            }));
            None
        })
    }

    /// A controller answer: passed on, refused, or held back.
    #[allow(clippy::type_complexity)]
    pub(super) fn controller(
        weak: &Weak<Shared>,
        id: WidgetId,
        attempt: u64,
        result: windows::core::Result<()>,
        controller: Option<ICoreWebView2Controller>,
    ) -> Option<(windows::core::Result<()>, Option<ICoreWebView2Controller>)> {
        HOOKS.with(|h| {
            let mut h = h.borrow_mut();
            if h.refusals > 0 {
                h.refusals -= 1;
                if let Some(controller) = controller {
                    // SAFETY: a controller of this thread, refused.
                    let _ = unsafe { controller.Close() };
                }
                return Some((Err(HRESULT(0x8000_4004_u32 as i32).into()), None));
            }
            if !h.holding.remove(&attempt) {
                return Some((result, controller));
            }
            let weak = weak.clone();
            h.held.push(Box::new(move || {
                if let Some(shared) = weak.upgrade() {
                    protect(&shared, || {
                        controller_ready(&shared, id, attempt, result, controller)
                    });
                }
            }));
            None
        })
    }
}

/// How far widget `id`'s first page has come.
pub(super) fn stage(shared: &Shared, id: WidgetId) -> &'static str {
    let web = shared.appliance.web.borrow();
    match (&web.env, web.views.get(&id.0)) {
        (_, None) => "there is no such web view",
        (_, Some(v)) if v.stage == Stage::Exhausted => "the web view gave up starting",
        (_, Some(v)) if v.stage == Stage::BackingOff => "the web view is about to start again",
        (Env::Failed, _) => "WebView2's environment failed",
        (_, Some(v)) if matches!(v.stage, Stage::Creating(_)) => {
            "WebView2 is still making the view's controller"
        }
        (Env::None, Some(v)) if v.stage == Stage::Waiting => "WebView2 was not started",
        (Env::Creating { .. }, Some(v)) if v.stage == Stage::Waiting => {
            "WebView2 is still starting its environment"
        }
        (_, Some(v)) if !v.started => "WebView2 is still installing the page API",
        (_, Some(v)) if v.loading() => "the page is still loading",
        (_, Some(_)) => "the page has loaded",
    }
}

/// The URL widget `id` shows, including a committed data URI.
pub(super) fn url(shared: &Shared, id: WidgetId) -> Option<String> {
    let web = shared.appliance.web.borrow();
    let v = web.views.get(&id.0)?;
    Some(v.document_url(v.webview.as_ref()?))
}

/// What widget `id`'s page API received so far, in order (test driver).
pub(super) fn page_messages(shared: &Shared, id: WidgetId) -> Option<Vec<String>> {
    shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .map(|v| v.received.clone())
}

/// `NotifyParentWindowPositionChanged` calls for widget `id` so far.
pub(super) fn position_notices(shared: &Shared, id: WidgetId) -> Option<usize> {
    shared
        .appliance
        .web
        .borrow()
        .views
        .get(&id.0)
        .map(|v| v.position_notices)
}

/// Whether the session's WebView2 environment failed.
pub(super) fn unavailable(shared: &Shared) -> bool {
    matches!(shared.appliance.web.borrow().env, Env::Failed)
}

/// Run `script` in widget `id`'s page; `done` gets its JSON result.
pub(super) fn execute(
    shared: &Shared,
    id: WidgetId,
    script: &str,
    done: impl FnOnce(Result<String, String>) + 'static,
) -> Result<(), String> {
    let webview = webview(shared, id).ok_or("the web view has no page yet")?;
    evaluate(&webview, script, done)
}

/// The default execution context is the main frame. ExecuteScript would
/// give the page user activation even for a read of document.readyState.
fn evaluate(
    webview: &ICoreWebView2,
    script: &str,
    done: impl FnOnce(Result<String, String>) + 'static,
) -> Result<(), String> {
    let params = wide(&format!(
        r#"{{"expression":{},"userGesture":false,"returnByValue":true}}"#,
        aluminium_web_bridge::js_string(script)
    ));
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
            done(result.map_err(|e| e.to_string()).and_then(|()| {
                let reply: serde_json::Value =
                    serde_json::from_str(&json).map_err(|e| e.to_string())?;
                Ok(reply["result"]["value"].to_string())
            }));
            Ok(())
        }));
    // SAFETY: the view belongs to this thread and both strings outlive the call.
    unsafe {
        webview.CallDevToolsProtocolMethod(
            w!("Runtime.evaluate"),
            PCWSTR(params.as_ptr()),
            &handler,
        )
    }
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::canonical;
    use super::{retry_pause, ERROR_INVALID_STATE, HRESULT, RETRIES};

    /// Starting again, a view keeps only the messages for the load it
    /// starts with: the newest the host asked for (or a navigation that
    /// had committed), and those for the next load.
    #[test]
    fn a_view_that_starts_again_keeps_only_the_messages_for_its_page() {
        use super::{HostRequest, Target, View};
        use windows::Win32::Foundation::HWND;
        let mut v = View::new(HWND::default());
        v.started = true;
        for (id, url) in [(1, "https://a.example/"), (2, "https://b.example/")] {
            v.host_requests.push_back(HostRequest {
                id,
                load: super::Load::Declare,
                url: url.into(),
            });
        }
        v.current = Some(7);
        v.queue = vec![
            (Target::Navigation(7), "for the page under way".into()),
            (Target::Request(1), "for A".into()),
            (Target::NextLoad, "for the next".into()),
            (Target::Request(2), "for B".into()),
        ];
        v.last_url = Some("https://b.example/".into());
        v.reset();
        let kept: Vec<(Target, &str)> = v.queue.iter().map(|(t, m)| (*t, m.as_str())).collect();
        assert_eq!(
            kept,
            [
                (Target::NextLoad, "for the next"),
                (Target::NextLoad, "for B")
            ]
        );
        assert_eq!(v.initial_url.as_deref(), Some("https://b.example/"));

        // No request pending: a committed navigation is what comes back.
        let mut v = View::new(HWND::default());
        v.current = Some(9);
        v.committed = true;
        v.queue = vec![
            (Target::Navigation(9), "for the page".into()),
            (Target::Navigation(8), "for an older one".into()),
        ];
        v.reset();
        assert_eq!(v.queue, [(Target::NextLoad, "for the page".to_string())]);
        // Not committed: the old page comes back, and the message was not
        // for it.
        let mut v = View::new(HWND::default());
        v.current = Some(9);
        v.queue = vec![(Target::Navigation(9), "for a page that never came".into())];
        v.reset();
        assert!(v.queue.is_empty());
    }

    /// A view showing a loaded page the app declared.
    fn shown(url: &str) -> super::View {
        use windows::Win32::Foundation::HWND;
        let mut v = super::View::new(HWND::default());
        v.started = true;
        v.bridge.declare(url);
        v.bridge.commit(url, super::Load::Declare);
        v.has_page = true;
        v
    }

    fn texts(v: &super::View) -> Vec<(super::Target, &str)> {
        v.queue.iter().map(|(t, m)| (*t, m.as_str())).collect()
    }

    #[test]
    fn bridge_scripts_go_one_at_a_time_and_wait_for_other_loads() {
        use super::{Evaluation, Sent, Target};
        let mut v = shown("https://a.example/");
        v.queue = vec![
            (Target::Document, "one".into()),
            (Target::Document, "two".into()),
        ];
        v.considering = Some(5);
        assert!(v.next_script().is_none(), "the app is deciding");
        v.considering = None;
        v.current = Some(5);
        assert!(v.next_script().is_none(), "another page is loading");
        v.current = None;
        let (script, sent) = v.next_script().unwrap();
        assert!(script.contains("__aluminiumDocument ===") && script.contains("one"));
        v.evaluating = Some(Evaluation { call: 1, sent });
        assert!(v.next_script().is_none(), "the first has not run");
        // It did not run: the same message comes first again.
        v.unsend();
        assert!(matches!(v.next_script(), Some((_, Sent::Message(m))) if m == "one"));
        assert!(matches!(v.next_script(), Some((_, Sent::Message(m))) if m == "two"));
        assert!(v.next_script().is_none());
    }

    #[test]
    fn a_post_from_the_policy_follows_the_answer() {
        use super::Target;
        let mut v = shown("https://a.example/");
        v.considering = Some(5);
        assert_eq!(v.target(), Target::Navigation(5));
        v.queue = vec![(Target::Navigation(5), "refused".into())];
        v.resolve_policy(5, false, false);
        assert_eq!(texts(&v), [(Target::Document, "refused")], "the page stays");
        // A refused redirect ends the app's load: not for the old page.
        v.current = Some(6);
        v.considering = Some(6);
        v.queue = vec![(Target::Navigation(6), "for b".into())];
        v.resolve_policy(6, false, false);
        assert!(v.queue.is_empty());
    }

    #[test]
    fn messages_for_a_page_and_its_fragment_keep_their_order() {
        use super::{HostRequest, Load, Target};
        let mut v = shown("https://a.example/");
        v.has_page = false;
        v.current = Some(5);
        v.committed = true;
        v.host_requests.push_back(HostRequest {
            id: 1,
            load: Load::Declare,
            url: "https://a.example/#x".into(),
        });
        v.queue = vec![
            (Target::Navigation(5), "page".into()),
            (Target::Request(1), "fragment".into()),
        ];
        v.fragment(0);
        assert_eq!(v.queue[1].0, Target::Document);
        v.current = None;
        v.has_page = true;
        v.finish(5);
        assert_eq!(
            texts(&v),
            [(Target::Document, "page"), (Target::Document, "fragment")]
        );
    }

    #[test]
    fn a_page_whose_process_ends_gets_what_it_had_not_taken() {
        use super::{Evaluation, Sent, Target};
        let mut v = shown("https://a.example/");
        v.evaluating = Some(Evaluation {
            call: 1,
            sent: Sent::Message("under way".into()),
        });
        v.queue = vec![(Target::Document, "next".into())];
        v.hold_document();
        assert_eq!(
            texts(&v),
            [(Target::NextLoad, "under way"), (Target::NextLoad, "next")]
        );
        assert!(v.evaluating.is_none() && v.binding.is_none());
        // The limits apply to what waits for a load.
        v.queue = (0..1100)
            .map(|n| (Target::Document, n.to_string()))
            .collect();
        v.hold_document();
        assert_eq!(v.queue.len(), 1024);
        assert_eq!(v.queue[0], (Target::NextLoad, "0".to_string()));
        // Another page is to come instead.
        let mut v = shown("https://a.example/");
        v.queue = vec![(Target::Document, "for a".into())];
        v.failed = true;
        v.failed_url = Some(("https://b.example/".into(), super::Load::Declare));
        v.hold_document();
        assert!(v.queue.is_empty());
    }

    /// A page that loaded and stayed up a minute has a new allowance; one
    /// that did not, or never loaded, does not.
    #[test]
    fn only_a_page_that_stayed_up_a_minute_has_a_new_allowance() {
        use super::{fresh_allowance, CALM};
        use std::time::{Duration, Instant};
        let now = Instant::now() + CALM * 2;
        assert!(fresh_allowance(Some(now - CALM), now));
        assert!(!fresh_allowance(
            Some(now - CALM + Duration::from_secs(1)),
            now
        ));
        assert!(!fresh_allowance(None, now));
    }

    /// The test driver's wait is the backend's worst case: every start
    /// missing both deadlines, with the pauses, then the load.
    #[test]
    fn the_longest_start_follows_from_the_deadlines() {
        use super::{
            CONTROLLER_DEADLINE, ENVIRONMENT_DEADLINE, PAGE_WITHIN, RETRY_MS, START_WITHIN,
        };
        use std::time::Duration;
        let starts = (RETRIES + 1) * (ENVIRONMENT_DEADLINE + CONTROLLER_DEADLINE);
        let pauses: u32 = (0..RETRIES).map(|n| RETRY_MS << n).sum();
        assert_eq!(START_WITHIN, starts + Duration::from_millis(pauses.into()));
        assert!(PAGE_WITHIN > START_WITHIN);
    }

    #[test]
    fn a_refused_view_starts_again_a_few_times_with_longer_pauses() {
        let abort = Some(HRESULT(0x8000_4004_u32 as i32));
        assert_eq!(retry_pause(0, abort, RETRIES), Some(250));
        assert_eq!(retry_pause(1, abort, RETRIES), Some(500));
        assert_eq!(retry_pause(2, None, RETRIES), Some(1000));
        assert_eq!(retry_pause(RETRIES, abort, RETRIES), None);
        // Another environment has the folder with other options: the next
        // try meets the same one.
        let in_use = HRESULT::from_win32(ERROR_INVALID_STATE.0);
        assert_eq!(retry_pause(0, Some(in_use), RETRIES), None);
    }

    #[test]
    fn urls_compare_as_a_browser_serialises_them() {
        assert_eq!(canonical("https://Example.com"), "https://example.com/");
        assert_eq!(
            canonical("https://example.org:443/docs"),
            canonical("https://example.org/docs"),
            "a default port"
        );
        assert_ne!(
            canonical("https://example.org:8443/docs"),
            canonical("https://example.org/docs")
        );
        assert_eq!(
            canonical("https://example.org/a/./b/../c"),
            "https://example.org/a/c",
            "dot segments"
        );
        assert_eq!(
            canonical("file:///C:/a b/page.html"),
            canonical("file:///C:/a%20b/page.html")
        );
        assert_eq!(
            canonical("https://bücher.example/ü"),
            "https://xn--bcher-kva.example/%C3%BC",
            "IDNA host and an encoded path, as WebView2 reports them"
        );
        assert_eq!(canonical("https://x.test?q=1"), "https://x.test/?q=1");
        assert_ne!(canonical("https://x.test/a"), canonical("https://x.test/b"));
        assert_eq!(canonical("DATA:text/html,hi"), "data:text/html,hi");
    }

    #[test]
    fn malformed_escapes_and_unparsable_text_do_not_panic() {
        for text in [
            "https://example.org/%猫",
            "https://example.org/%",
            "https://example.org/%e",
            "%%%",
            "not a url",
            "",
        ] {
            let _ = canonical(text);
        }
        assert_eq!(canonical("not a url"), "not a url");
    }
}

#[cfg(test)]
mod title_tests {
    use super::is_page_title;

    #[test]
    fn a_url_standing_in_for_a_missing_title_is_no_title() {
        let url = "file:///C:/Temp/pages/untitled.html";
        assert!(!is_page_title(url, url));
        assert!(!is_page_title("C:/Temp/pages/untitled.html", url));
        assert!(!is_page_title("", url));
        assert!(!is_page_title("untitled.html", url));
        assert!(is_page_title("a", "https://example.com/a"));
        assert!(!is_page_title("example.com/a", "https://example.com/a"));
        assert!(is_page_title("Untitled", url));
        assert!(is_page_title("Example", "https://example.com/a"));
    }
}

#[cfg(test)]
mod json_tests {
    use super::json_string;

    #[test]
    fn a_reported_message_decodes_from_json() {
        assert_eq!(json_string(r#""plain""#).as_deref(), Some("plain"));
        assert_eq!(
            json_string(r#""two \"quoted\"\nlines\\ \/""#).as_deref(),
            Some("two \"quoted\"\nlines\\ /")
        );
        // A character outside the BMP arrives as a surrogate pair.
        assert_eq!(json_string(r#""😀 é""#).as_deref(), Some("😀 é"));
        assert_eq!(json_string("not a string"), None);
    }
}

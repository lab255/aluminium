//! `WidgetKind::WebView` on `WKWebView`: a view's state, its navigation
//! delegate, and the core's commands to it.
//!
//! **Navigation policy.** The page the app sets with `Url` loads without
//! asking. Every other main-frame navigation (a link, a form, a redirect,
//! a script, back or forward) is held in WebKit's policy callback, whose
//! decision handler is kept, and the core is asked with
//! `NavigationRequested`; the core answers in that event's batch with
//! `DecideNavigation`, which calls the handler. A redirect is a policy
//! request while a main-frame navigation is still provisional. Subframes
//! (iframes) load without asking.
//!
//! **New windows.** A request for a new window — a link with
//! `target="_blank"` (a policy request with no target frame) or
//! `window.open` (`createWebViewWithConfiguration:`, which the backend's own UI
//! delegate passes to [`new_window`]) — is asked about with
//! `new_window: true`; the core denies it unless the app allows it. A web
//! view never opens a window: an allowed request is cancelled and its URL
//! loaded in the same view, and `createWebView…` always returns nil.
//!
//! **Reports.** A committed main-frame navigation reports
//! `WebViewNavigated` with the view's URL; the page title, observed with
//! key-value observing, reports `WebViewTitleChanged` when it changes.
//!
//! **Messages.** A user script, injected at document start into the main
//! frame of every page, defines `window.aluminium`:
//! `postMessage(string)` goes to a script message handler and becomes
//! `WebViewMessage`. `PostWebMessage` calls `window.aluminium.onmessage`
//! with the message, if the page set it. Messages are queued while a page
//! is loading and delivered in order once it has finished loading; while a
//! load the app started with `Url` is on its way, that means the page it
//! loads (WebKit's `WKNavigation` for it), never the page being left. Which
//! pages may exchange messages is `aluminium-web-bridge`'s rule.
//!
//! **Failures.** A main-frame load that fails reports `WebViewLoadFailed`
//! with the reason its `NSError` gives ([`load_failure`]); not one WebKit
//! or the app stopped. When the web content process ends (a crash, or the
//! system taking its memory back), the view loads the page it was at again,
//! at most `Prop::MaxRestarts` times in a row, and then stays blank and
//! reports `ProcessEnded`. `ReloadWebView` loads the page shown again, or
//! the one that failed.
//!
//! **What the page received (test driver only).** Under the test driver
//! a second script message handler, `aluminiumReceived`, is installed: the
//! delivery script reports each message to it as the page's bridge takes
//! it, before calling `onmessage`, and the backend logs it for
//! the drivers' `page_messages`. An app never gets the handler.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::protocol::{
    Event, WebViewFailure, WebViewFailureReason, WidgetId, DEFAULT_WEB_VIEW_RESTARTS,
};
use aluminium_web_bridge::{is_script, Bridge, Incoming, Load, Post};
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{
    NSArray, NSError, NSInteger, NSKeyValueObservingOptions, NSObject,
    NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes,
    NSString, NSTimer, NSURL,
};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebViewConfiguration,
};

use crate::dialog::{frame_origin, ScriptDialogs};
use crate::navigation::{load as start, same_url, url_string, NavigationAsk, Navigations};
use crate::{load_failure, new_web_view, page_text, WKWebView};

pub(crate) mod downloads;
use objc2_foundation::{NSData, NSURLResponse};
use objc2_web_kit::{
    WKDownload, WKDownloadDelegate, WKNavigationResponse, WKNavigationResponsePolicy,
};

/// The script message handler's name: `window.webkit.messageHandlers.<it>`.
const HANDLER: &str = "aluminium";

/// The test driver's handler for what the page received (module docs).
const RECEIVED: &str = "aluminiumReceived";

/// The key path observed for title changes.
const TITLE: &str = "title";

/// The key path observed for the end of a load.
const LOADING: &str = "loading";

/// Who asked for the page that a view committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitOrigin {
    /// The page itself: a link, a form, a script, an allowed new window.
    Page,
    /// The app: `Url` or `ReloadWebView`. Still the app when the page's
    /// process ended on the way and the load was started again.
    App,
    /// This crate, which loaded a page again after its process ended.
    Restart,
}

/// The backend a web view belongs to. A view keeps it weakly.
pub trait Host {
    /// A backend that can stage a file and install it at the chosen destination.
    fn downloads_enabled(&self) -> bool {
        false
    }
    /// Apply the app and view limits, including outstanding policy decisions.
    fn can_begin_download(&self, _id: WidgetId, _trusted: bool) -> bool {
        false
    }
    fn prepare_download(
        &self,
        _path: &std::path::Path,
        _overwrite: bool,
        _size: Option<u64>,
    ) -> Result<Box<dyn downloads::DownloadTarget>, downloads::FileError> {
        Err((
            aluminium_core::WebDownloadFailure::Other,
            "Downloads unavailable".into(),
        ))
    }

    /// Run `f` on the state of web view `id`, unless the view is gone. The
    /// backend may hold a borrow of its own state while `f` runs: `f` calls
    /// neither the host nor anything that can call the delegate at once.
    fn with_web_view(&self, id: WidgetId, f: &mut dyn FnMut(&mut WebView));

    /// Send `event` to the core and apply its answer.
    fn dispatch(self: Rc<Self>, event: Event);

    /// Send `event` to the core once the batch being applied, if any, has
    /// ended. Called with a [`WebView`] borrowed.
    fn report_when_idle(self: Rc<Self>, event: Event);

    /// The app has asked for another page (`Url` or `ReloadWebView`), so what
    /// the backend shows for this one is out of date already. It must go: a
    /// page waiting for the user's answer would hold the load up, which WebKit
    /// begins in the page's own process. Called with nothing borrowed, on the
    /// run loop's next turn. Until the load commits or fails the page can open
    /// no other dialog ([`ScriptDialog::admit`](crate::ScriptDialog::admit)).
    fn page_replaced(self: Rc<Self>, id: WidgetId) {
        let _ = id;
    }

    /// Web view `id` shows a new document, so what the backend shows for the
    /// old one (a dialog, a file panel) is out of date. Called with nothing
    /// borrowed, before the page can exchange messages and before the core
    /// hears of it.
    fn page_committed(self: Rc<Self>, id: WidgetId, origin: CommitOrigin) {
        let _ = (id, origin);
    }

    /// The process of web view `id`'s page ended, and with it whatever the
    /// page was waiting for. Called with nothing borrowed, before the page is
    /// loaded again. Neither this nor
    /// [`page_committed`](Self::page_committed) follows
    /// [`WebView::destroy`]: the backend ends its dialogs there itself.
    fn process_ended(self: Rc<Self>, id: WidgetId) {
        let _ = id;
    }
}

pub(crate) fn with_web<T>(
    host: &dyn Host,
    id: WidgetId,
    f: impl FnOnce(&mut WebView) -> T,
) -> Option<T> {
    let (mut f, mut out) = (Some(f), None);
    host.with_web_view(id, &mut |web| {
        if let Some(f) = f.take() {
            out = Some(f(web));
        }
    });
    out
}

fn report_pending(host: &Weak<dyn Host>, failure: Option<WebViewFailure>) {
    if let (Some(failure), Some(host)) = (failure, host.upgrade()) {
        host.report_when_idle(Event::WebViewLoadFailed(failure));
    }
}

/// A web view's native parts and its navigation state.
pub struct WebView {
    /// The platform's view.
    pub view: Retained<WKWebView>,
    delegate: Retained<WebDelegate>,
    controller: Retained<WKUserContentController>,
    navigations: Navigations,
    /// The navigation of the app's latest `Url` load until it finishes, fails
    /// or comes to nothing ([`settle`](Self::settle)): messages queued
    /// meanwhile are that page's.
    target: Option<Retained<WKNavigation>>,
    /// WebKit has begun that load.
    target_started: bool,
    target_load: Load,
    /// The load that looks are being made for ([`WebDelegate::settle_late`]).
    looking: Option<Retained<WKNavigation>>,
    /// How many looks were made (test driver readback).
    looks: u32,
    /// Who asked for `target`.
    target_origin: CommitOrigin,
    /// The dialogs its pages opened. A new row begins with a page the app
    /// asked for; a dialog still up keeps the old one.
    pub(crate) dialogs: Rc<ScriptDialogs>,
    bridge: Bridge,
    /// A main-frame navigation has started and not yet committed.
    provisional: bool,
    /// The current page has finished loading and no load is starting:
    /// messages go straight in.
    loaded: bool,
    /// The committed document has finished loading (whatever is starting
    /// over it).
    document_ready: bool,
    /// A page has committed, and its process has not ended since: only then
    /// can an address be a fragment of the page shown.
    alive: bool,
    /// Messages waiting for the page to finish loading, in order.
    queued: Vec<Post>,
    /// How many load failures this view has reported (test driver
    /// readback: a failed load leaves no other trace a test can wait on).
    failures_reported: u32,
    /// A failure `open` found before WebKit could (not a URL), for the
    /// caller to report once it holds no borrow of the state.
    pending_failure: Option<WebViewFailure>,
    /// What the page's bridge received, in order (test driver only; see
    /// the module docs).
    received: Vec<String>,
    /// The `aluminiumReceived` handler is installed.
    test_driver: bool,
    /// The backend's name, for the log.
    backend: &'static str,
    /// The title last reported.
    title: String,
    /// The URL the app set last.
    url: String,
    /// The URL of the last load that failed, or of the page whose process
    /// ended for good, until a page commits: what a reload loads.
    failed: Option<(String, Load)>,
    /// `Prop::MaxRestarts`.
    max_restarts: u32,
    /// How often in a row the page was loaded again after its process
    /// ended.
    restarts: u32,
    /// When the page shown finished loading; `None` while one is on its
    /// way (a restart's too).
    loaded_at: Option<Instant>,
}

/// How long a page must have been up, loaded, for the next end of its
/// process to be the first again.
const CALM: Duration = Duration::from_secs(60);

/// How often to look again for a load of the app's that WebKit has not begun
/// while it says that nothing loads, before the load counts as given up.
const LATE_CHECKS: u32 = 10;

/// The time between two of those, from when the page answers. What WebKit
/// reports is heard between them: a main thread that was busy for longer, or
/// an app that was paused, uses up one check, not all.
const LATE: Duration = Duration::from_millis(100);

thread_local! {
    /// [`CALM`], or what a test set in its place.
    static CALM_NOW: std::cell::Cell<Duration> = const { std::cell::Cell::new(CALM) };
}

/// Stand in `calm` for the minute a page must have been up for the next end
/// of its process to be the first again (`None`: the minute), for tests.
pub fn set_calm(calm: Option<Duration>) {
    CALM_NOW.with(|c| c.set(calm.unwrap_or(CALM)));
}

struct DelegateIvars {
    downloads: std::cell::RefCell<downloads::Transfers>,
    host: Weak<dyn Host>,
    id: WidgetId,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `WebDelegate` has
    // no `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumWebViewDelegate"]
    #[ivars = DelegateIvars]
    /// One web view's navigation delegate, script message handler and title
    /// observer.
    struct WebDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for WebDelegate {}

    // SAFETY: the methods below match the protocol's signatures.
    unsafe impl WKDownloadDelegate for WebDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn destination(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            name: &NSString,
            handler: &DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            self.destination_requested(download, response, name, handler);
        }
        #[unsafe(method(downloadDidFinish:))]
        fn finished(&self, download: &WKDownload) {
            self.download_ended(download, None);
        }
        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn failed(&self, download: &WKDownload, error: &NSError, _resume: Option<&NSData>) {
            self.download_ended(download, Some(error));
        }
    }

    // SAFETY: the methods below match the protocol's signatures.
    unsafe impl WKNavigationDelegate for WebDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(
            &self,
            _web_view: &WKWebView,
            action: &WKNavigationAction,
            handler: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // Choose in this turn, even in a subframe. A blob URL can be
            // revoked before a deferred navigation decision runs.
            // SAFETY: plain property read, guarded on older WebKit.
            if self.downloads_enabled() && unsafe { action.shouldPerformDownload() } {
                // Decline before WebKit starts another transfer. Cancelling
                // it afterwards can interrupt unrelated downloads.
                let policy = if self.reserve_action(action) {
                    WKNavigationActionPolicy::Download
                } else {
                    WKNavigationActionPolicy::Cancel
                };
                handler.call((policy,));
                return;
            }
            let ask = NavigationAsk::new(action, Some(handler.copy()));
            navigation_action(&self.ivars().host, self.ivars().id, ask);
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn response_policy(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            handler: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            // SAFETY: reading this response in its delegate callback.
            let can_show = unsafe { response.canShowMIMEType() };
            let policy = if self.downloads_enabled() && (!can_show || downloads::attachment(response)) {
                if self.reserve_response(response) {
                    WKNavigationResponsePolicy::Download
                } else {
                    WKNavigationResponsePolicy::Cancel
                }
            } else if can_show {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            };
            handler.call((policy,));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn from_action(&self, _view: &WKWebView, action: &WKNavigationAction, download: &WKDownload) {
            self.begin_action_download(download, action);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn from_response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            self.begin_response_download(download, response);
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start(&self, _web_view: &WKWebView, navigation: Option<&WKNavigation>) {
            self.with_web(|web| {
                web.provisional = true;
                web.loaded = false;
                web.target_started |= web.targets(navigation);
            });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, navigation: Option<&WKNavigation>) {
            // SAFETY: a plain property read on the main thread.
            let url = unsafe { web_view.URL() }.map(|u| url_string(&u)).unwrap_or_default();
            self.clear_reservations();
            let committed = self.with_web(|web| {
                web.provisional = false;
                web.loaded = false;
                web.document_ready = false;
                web.alive = true;
                web.failed = None;
                // What ends the target's process from here on ends the page
                // it became, not the request for it.
                let (load, origin) = if web.target.is_some() && web.targets(navigation) {
                    (
                        std::mem::replace(&mut web.target_load, Load::Restore),
                        std::mem::replace(&mut web.target_origin, CommitOrigin::Restart),
                    )
                } else {
                    (Load::Page, CommitOrigin::Page)
                };
                if origin == CommitOrigin::App {
                    web.dialogs = Rc::default();
                }
                (web.bridge.commit(&url, load), origin)
            });
            if let Some((bind, origin)) = committed {
                self.tell(|host, id| host.page_committed(id, origin));
                evaluate(web_view, &bind);
            }
            self.dispatch(|id| Event::WebViewNavigated { id, url });
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, _web_view: &WKWebView, navigation: Option<&WKNavigation>) {
            self.with_web(|web| web.loaded_at = Some(Instant::now()));
            self.document_finished(navigation);
        }

        /// A committed page that failed to finish loading is still the page
        /// shown: messages go to it.
        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(
            &self,
            _web_view: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            let failure = self.failure(error);
            self.document_finished(navigation);
            self.report(failure);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            _web_view: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            let failure = self.failure(error);
            // A previous page can remain visible. Deliver only if it
            // still matches the app's current declaration.
            let ready = self.with_web(|web| {
                web.provisional = false;
                if !web.targets(navigation) {
                    // Not the app's latest load, which is still coming.
                    return None;
                }
                if let Some(failure) = &failure {
                    let load = if web.target.is_some() { web.target_load } else { Load::Page };
                    web.failed = Some((failure.url.clone(), load));
                }
                web.target = None;
                if web.is_loading() {
                    return None;
                }
                web.loaded = web.document_ready;
                let queued = std::mem::take(&mut web.queued);
                if !web.loaded && !queued.is_empty() {
                    eprintln!(
                        "{}: WebView: no page loaded; {} message(s) dropped",
                        web.backend,
                        queued.len()
                    );
                    return None;
                }
                Some((web.view.clone(), web.deliveries(queued)))
            });
            if let Some(Some((view, queued))) = ready {
                for message in queued {
                    evaluate(&view, &message);
                }
            }
            self.report(failure);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn process_ended(&self, _web_view: &WKWebView) {
            self.clear_reservations();
            self.tell(|host, id| host.process_ended(id));
            let ended = self.with_web(|web| (web.process_ended(), web.pending_failure.take()));
            let Some((lost, pending)) = ended else {
                return;
            };
            report_pending(&self.ivars().host, pending);
            if let Some(url) = lost {
                self.report(Some(
                    WebViewFailure::new(
                        self.ivars().id,
                        url,
                        WebViewFailureReason::ProcessEnded,
                    )
                    .detail("the web content process ended"),
                ));
            }
        }
    }

    // SAFETY: the method below matches the protocol's signature.
    unsafe impl WKScriptMessageHandler for WebDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive_message(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            // SAFETY: plain property reads on the main thread.
            let (frame, body) = unsafe { (message.frameInfo(), message.body()) };
            // SAFETY: a plain property read on the main thread.
            if !unsafe { frame.isMainFrame() } {
                return;
            }
            let Ok(text) = body.downcast::<NSString>() else {
                return;
            };
            let text = page_text(&text);
            // SAFETY: a plain property read on the main thread.
            if page_text(&*unsafe { message.name() }) == RECEIVED {
                self.with_web(|web| web.received.push(text));
                return;
            }
            let (scheme, host, port) = frame_origin(&frame);
            let incoming = self.with_web(|web| {
                if text.is_empty() && web.provisional {
                    return None;
                }
                let sender = web.bridge.matches_frame(&scheme, &host, port);
                web.bridge.incoming(sender, &text)
            });
            match incoming.flatten() {
                Some(Incoming::Bind(script)) => {
                    if let Some(view) = self.with_web(|web| web.view.clone()) {
                        evaluate(&view, &script);
                    }
                }
                Some(Incoming::Message(message)) => {
                    self.dispatch(|id| Event::WebViewMessage { id, message: message.to_owned() });
                }
                None => {}
            }
        }
    }

    impl WebDelegate {
        // Key-value observing of the web view's `title` and `loading`.
        // SAFETY: the signature matches NSObject's
        // `observeValueForKeyPath:ofObject:change:context:`.
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            match key_path.map(page_text).as_deref() {
                Some(TITLE) => {}
                Some(LOADING) => return self.settle_soon(),
                _ => return,
            }
            let changed = self.with_web(|web| {
                // SAFETY: a plain property read on the main thread.
                let title = unsafe { web.view.title() }
                    .map(|t| page_text(&t))
                    .unwrap_or_default();
                (title != web.title).then(|| {
                    web.title = title.clone();
                    title
                })
            });
            if let Some(Some(title)) = changed {
                self.dispatch(|id| Event::WebViewTitleChanged { id, title });
            }
        }
    }
);

impl WebDelegate {
    /// What to tell the app of `error`; `None` for a load that was stopped:
    /// by a newer one, a refusal, or WebKit handing it to something else.
    fn failure(&self, error: &NSError) -> Option<WebViewFailure> {
        let id = self.ivars().id;
        load_failure(id, error, || self.with_web(|web| web.url.clone()))
    }

    fn report(&self, failure: Option<WebViewFailure>) {
        if let Some(failure) = failure {
            self.with_web(|web| web.failures_reported += 1);
            self.dispatch(|_| Event::WebViewLoadFailed(failure));
        }
    }

    /// The committed page finished (or failed) loading: deliver what
    /// waited for it, unless a newer load is already starting over it.
    fn document_finished(&self, navigation: Option<&WKNavigation>) {
        let ready = self.with_web(|web| {
            web.document_ready = true;
            // A newer load is starting, or the app's `Url` load has not
            // started yet (this is the page it replaces finishing).
            if web.provisional || !web.targets(navigation) {
                return None;
            }
            web.target = None;
            web.loaded = true;
            let queued = std::mem::take(&mut web.queued);
            Some((web.view.clone(), web.bridge.finish(queued)))
        });
        if let Some(Some((view, queued))) = ready {
            for message in queued {
                evaluate(&view, &message);
            }
        }
    }

    /// `loading` has changed. WebKit can say so while the state is borrowed,
    /// and before it calls the delegate for the same change.
    fn settle_soon(&self) {
        let delegate: Retained<Self> = Retained::from(self);
        on_next_turn(move || {
            let Some(Some(waiting)) = delegate.with_web(|web| web.not_begun()) else {
                return delegate.settle();
            };
            // One row of looks for a load, however often WebKit says so.
            let first = delegate
                .with_web(|web| web.looking.replace(waiting.clone()).as_ref() != Some(&waiting));
            if first == Some(true) {
                delegate.settle_late(waiting, LATE_CHECKS);
            }
        });
    }

    /// WebKit says that nothing loads, but the app's load `waiting` has not
    /// begun, most of all where it replaced another. As a rule it still
    /// comes. It never does if the page went elsewhere just then, if only to
    /// a fragment of itself.
    ///
    /// The process of the page shown begins the load, so a page that is busy
    /// holds it up, for however long. Hence a check counts only once that
    /// process has answered.
    fn settle_late(&self, waiting: Retained<WKNavigation>, checks: u32) {
        let view = self.with_web(|web| {
            web.looks += 1;
            web.view.clone()
        });
        let Some(view) = view else {
            return;
        };
        let delegate: Retained<Self> = Retained::from(self);
        when_answered(&view, move || {
            let (delegate, waiting) = (delegate.clone(), waiting.clone());
            after(LATE, move || {
                let again = delegate.with_web(|web| {
                    let same = web.not_begun().as_ref() == Some(&waiting);
                    if (!same || checks <= 1) && web.looking.as_ref() == Some(&waiting) {
                        web.looking = None;
                    }
                    same
                });
                match checks {
                    _ if again != Some(true) => {}
                    0 | 1 => delegate.settle(),
                    _ => delegate.settle_late(waiting.clone(), checks - 1),
                }
            });
        });
    }

    fn settle(&self) {
        if let Some(Some((view, scripts))) = self.with_web(WebView::settle) {
            for script in scripts {
                evaluate(&view, &script);
            }
        }
    }

    fn new(mtm: MainThreadMarker, host: Weak<dyn Host>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars {
            host,
            id,
            downloads: Default::default(),
        });
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        unsafe { msg_send![super(this), init] }
    }

    /// Run `f` on this delegate's web view state, if the view still exists.
    fn with_web<T>(&self, f: impl FnOnce(&mut WebView) -> T) -> Option<T> {
        with_web(&*self.ivars().host.upgrade()?, self.ivars().id, f)
    }

    /// Call the host, if the view still exists.
    fn tell(&self, f: impl FnOnce(Rc<dyn Host>, WidgetId)) {
        if let Some(host) = self.ivars().host.upgrade() {
            let id = self.ivars().id;
            if with_web(&*host, id, |_| ()).is_some() {
                f(host, id);
            }
        }
    }

    fn dispatch(&self, event: impl FnOnce(WidgetId) -> Event) {
        self.tell(|host, id| host.dispatch(event(id)));
    }
}

impl WebView {
    /// The view of widget `id`, with no page. The backend sets its own UI
    /// delegate, which must pass a request for a new window to
    /// [`new_window`]; [`destroy`](Self::destroy) detaches that one too.
    ///
    /// `test_driver` installs the handler of what the page received (module
    /// docs); `backend` is a name for the log.
    pub fn new(
        mtm: MainThreadMarker,
        host: Weak<dyn Host>,
        id: WidgetId,
        test_driver: bool,
        backend: &'static str,
    ) -> Self {
        let delegate = WebDelegate::new(mtm, host, id);
        // SAFETY (the block): the configuration, controller and script are
        // fresh objects configured on the main thread before the view exists;
        // the handler and delegate are this module's `WebDelegate`, which the
        // `WebView` keeps alive and detaches in `destroy` (the controller holds
        // the handler strongly, the view its delegate weakly).
        let (view, controller) = unsafe {
            let configuration = WKWebViewConfiguration::new(mtm);
            let controller = configuration.userContentController();
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &NSString::from_str(&aluminium_web_bridge::webkit_script()),
                WKUserScriptInjectionTime::AtDocumentStart,
                true,
            );
            controller.addUserScript(&script);
            controller.addScriptMessageHandler_name(
                ProtocolObject::from_ref(&*delegate),
                &NSString::from_str(HANDLER),
            );
            if test_driver {
                controller.addScriptMessageHandler_name(
                    ProtocolObject::from_ref(&*delegate),
                    &NSString::from_str(RECEIVED),
                );
            }
            let view = new_web_view(mtm, &configuration);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            for key in [TITLE, LOADING] {
                view.addObserver_forKeyPath_options_context(
                    &delegate,
                    &NSString::from_str(key),
                    NSKeyValueObservingOptions::New,
                    std::ptr::null_mut(),
                );
            }
            (view, controller)
        };
        WebView {
            view,
            delegate,
            controller,
            navigations: Navigations::default(),
            target: None,
            target_started: false,
            target_load: Load::Page,
            looking: None,
            looks: 0,
            target_origin: CommitOrigin::Page,
            dialogs: Rc::default(),
            bridge: Bridge::default(),
            provisional: false,
            loaded: false,
            document_ready: false,
            alive: false,
            queued: Vec::new(),
            failures_reported: 0,
            pending_failure: None,
            received: Vec::new(),
            test_driver,
            backend,
            title: String::new(),
            url: String::new(),
            failed: None,
            max_restarts: DEFAULT_WEB_VIEW_RESTARTS,
            restarts: 0,
            loaded_at: None,
        }
    }

    /// `Prop::MaxRestarts`.
    pub fn set_max_restarts(&mut self, max: u32) {
        self.max_restarts = max;
    }

    /// How many load failures were reported, for a test driver.
    pub fn failures_reported(&self) -> u32 {
        self.failures_reported
    }

    /// How often the view looked whether a load of the app's begins after
    /// all, for tests.
    pub fn looks(&self) -> u32 {
        self.looks
    }

    /// Live transfers plus policies awaiting conversion to a download.
    /// Use this for both the view and app limits.
    pub fn download_slots_used(&self) -> usize {
        self.delegate.ivars().downloads.borrow_mut().slots_used()
    }

    /// The number of conversions to WKDownload, including later refusals.
    pub fn downloads_started(&self) -> u64 {
        self.delegate.ivars().downloads.borrow().next
    }

    /// Includes downloads still waiting for response headers.
    pub fn downloads_live(&self) -> usize {
        self.delegate.ivars().downloads.borrow().live.len()
    }

    /// Completed, cancelled or failed transfers, for the test driver.
    pub fn downloads_ended(&self) -> u64 {
        self.delegate.ivars().downloads.borrow().ended
    }

    /// The reports of missed downloads, for the test driver.
    pub fn missed_downloads_reported(&self) -> u64 {
        self.delegate.ivars().downloads.borrow().missed_reported
    }

    /// How many of the page's navigations the core refused, for a test
    /// driver.
    pub fn navigations_refused(&self) -> u32 {
        self.navigations.refused()
    }

    /// What the page's bridge received, in order (test driver only).
    pub fn received(&self) -> &[String] {
        &self.received
    }

    /// Report the failure `open` kept, if any, once the batch being applied
    /// ends.
    fn report_pending(&mut self) {
        report_pending(&self.delegate.ivars().host, self.pending_failure.take());
    }

    /// Have the host end the page's dialogs ([`Host::page_replaced`]) once
    /// nothing is borrowed.
    fn report_replaced(&self) {
        let delegate = self.delegate.clone();
        on_next_turn(move || delegate.tell(|host, id| host.page_replaced(id)));
    }

    /// A load the app asked for is on its way and will replace the page.
    pub(crate) fn is_leaving(&self) -> bool {
        self.target.is_some() && self.target_origin == CommitOrigin::App && self.is_loading()
    }

    /// The app's load, if WebKit has not begun it and says that nothing
    /// loads.
    fn not_begun(&self) -> Option<Retained<WKNavigation>> {
        let target = self.target.clone().filter(|_| !self.target_started)?;
        (!self.is_loading()).then_some(target)
    }

    fn is_loading(&self) -> bool {
        // SAFETY: a plain property read on the main thread.
        unsafe { self.view.isLoading() }
    }

    /// WebKit may have stopped loading. If so, no load is on its way any
    /// more, also if it said nothing of the last one: a change of fragment
    /// ends the load before it and has no commit or failure of its own. The
    /// page on screen stays, and gets what waited for the other: the scripts
    /// to run in it.
    fn settle(&mut self) -> Option<(Retained<WKWebView>, Vec<String>)> {
        if self.is_loading() {
            return None;
        }
        self.target = None;
        self.provisional = false;
        if self.loaded || !self.document_ready {
            return None;
        }
        self.loaded = true;
        let queued = std::mem::take(&mut self.queued);
        Some((self.view.clone(), self.bridge.finish(queued)))
    }

    fn deliveries(&self, queued: Vec<Post>) -> Vec<String> {
        queued
            .into_iter()
            .filter_map(|p| self.bridge.deliver(&p))
            .collect()
    }

    /// Load the app's `Url`.
    pub fn load(&mut self, url: &str) {
        self.delegate.cancel_pending_headers();
        self.report_replaced();
        self.url = url.to_string();
        self.restarts = 0;
        self.failed = None;
        self.bridge.declare(url);
        // What waited for another page goes nowhere, however long it did:
        // that page may not have come, or have come back after its process
        // ended.
        self.bridge.drop_replaced(&mut self.queued);
        self.open(url, Load::Declare, CommitOrigin::App);
        self.report_pending();
    }

    /// Load `url` without asking the core.
    fn open(&mut self, url: &str, load: Load, origin: CommitOrigin) {
        // A script is no page: WebKit would run it in the one shown and never
        // end the load.
        let ns = NSURL::URLWithString(&NSString::from_str(url)).filter(|_| !is_script(url));
        let Some(ns) = ns else {
            eprintln!("{}: WebView: not a URL: {url:?}", self.backend);
            self.failed = Some((url.to_string(), load));
            // The caller may hold the state: it reports this when it no
            // longer does ([`Host::report_when_idle`]).
            let id = self.delegate.ivars().id;
            self.failures_reported += 1;
            self.pending_failure =
                Some(WebViewFailure::new(id, url, WebViewFailureReason::Other).detail("not a URL"));
            return;
        };
        self.stop_uncommitted();
        let address = url_string(&ns);
        self.navigations.expect(&ns);
        if load == Load::Declare {
            // WebKit can return a navigation for a fragment change without
            // starting a load. Keep the current document ready in that case.
            // `URL` can still be that of a load just stopped; the history
            // entry is the page shown, moves within it included.
            // SAFETY: plain property reads on the main thread.
            let current = unsafe {
                self.view
                    .backForwardList()
                    .currentItem()
                    .map(|item| item.URL())
            }
            .map(|url| url_string(&url));
            if !self.provisional
                && self.alive
                && current.is_some_and(|u| {
                    address.split_once('#').is_some_and(|(base, _)| {
                        same_url(base, u.split('#').next().unwrap_or_default())
                    })
                })
            {
                start(&self.view, &ns);
                return;
            }
        }
        // The page shown is on its way out: a message posted from here on
        // waits for the new page's `didFinish`, as the contract has it.
        self.loaded = false;
        self.target_load = load;
        self.target_origin = origin;
        self.target_started = false;
        self.target = start(&self.view, &ns);
    }

    /// Stop a load that shows nothing yet. A new page would replace it, but a
    /// change of fragment does not where the load has a process of its own
    /// (another site's): it would go on and take the view over in the end.
    fn stop_uncommitted(&mut self) {
        let asked = self.target.is_some() && self.target_origin == CommitOrigin::App;
        if !self.provisional && !asked {
            return;
        }
        // WebKit can call the delegate from here, which the state's borrow
        // forbids. A load the app replaced is not reported anyway.
        // SAFETY: on the main thread; `delegate` lives as long as `self`.
        unsafe {
            self.view.setNavigationDelegate(None);
            self.view.stopLoading();
            self.view
                .setNavigationDelegate(Some(ProtocolObject::from_ref(&*self.delegate)));
        }
        self.provisional = false;
        self.target = None;
    }

    fn retry_kind(&self) -> Load {
        if self.target.is_some() {
            self.target_load
        } else {
            Load::Restore
        }
    }

    /// The process showing the page ended: load the page again, or, when
    /// that was done often enough, stay blank; then the page's URL.
    fn process_ended(&mut self) -> Option<String> {
        // A load of the app's that was on its way is what it wants now.
        let url = match &self.target {
            Some(_) => self.url.clone(),
            // A navigation converted to a download can still be the
            // provisional URL when the renderer exits. Retrying it would
            // start a second download. The history entry belongs to the
            // page that actually committed, including same-page moves.
            // SAFETY: plain property reads on the main thread.
            None => unsafe {
                if self.downloads_live() > 0 {
                    self.view
                        .backForwardList()
                        .currentItem()
                        .map(|item| item.URL())
                } else {
                    self.view.URL()
                }
            }
            .map(|url| url_string(&url))
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| self.url.clone()),
        };
        let load = self.retry_kind();
        let origin = match self.target {
            Some(_) => self.target_origin,
            None => CommitOrigin::Restart,
        };
        self.bridge.clear();
        self.provisional = false;
        self.loaded = false;
        self.document_ready = false;
        self.alive = false;
        self.target = None;
        // A page that loaded and stayed up a while begins a new row; one
        // still loading (a restart that hangs) does not.
        let calm = CALM_NOW.with(std::cell::Cell::get);
        if self.loaded_at.take().is_some_and(|at| at.elapsed() >= calm) {
            self.restarts = 0;
        }
        if self.restarts < self.max_restarts {
            self.restarts += 1;
            eprintln!(
                "{}: WebView: the page's process ended; loading it again",
                self.backend
            );
            self.open(&url, load, origin);
            return None;
        }
        self.navigations.expect_none();
        // For a page that is gone; never a later one's.
        self.queued.clear();
        self.failed = Some((url.clone(), load));
        Some(url)
    }

    /// `ReloadWebView`: the page shown, or the one wanted in its place.
    fn reload(&mut self) {
        self.delegate.cancel_pending_headers();
        self.report_replaced();
        self.restarts = 0;
        let shown = self.target.is_none() && self.failed.is_none();
        // SAFETY: a plain property read on the main thread.
        let url = unsafe { self.view.URL() }.filter(|_| shown);
        match url {
            Some(url) => {
                self.navigations.expect(&url);
                self.loaded = false;
                // SAFETY: as above.
                self.target = unsafe { self.view.reload() };
                self.target_started = false;
                self.target_load = Load::Restore;
                self.target_origin = CommitOrigin::App;
            }
            None => {
                let (url, load) = self
                    .failed
                    .take()
                    .unwrap_or_else(|| (self.url.clone(), self.retry_kind()));
                self.open(&url, load, CommitOrigin::App);
            }
        }
    }

    /// Whether `navigation` is the one queued messages wait for: the
    /// app's latest `Url` load, or any navigation when none is pending.
    fn targets(&self, navigation: Option<&WKNavigation>) -> bool {
        match (&self.target, navigation) {
            (None, _) => true,
            (Some(target), Some(navigation)) => std::ptr::eq(&**target, navigation),
            (Some(_), None) => false,
        }
    }

    /// Detach everything that refers back to this backend, and cancel the
    /// navigations still held (WebKit requires every decision handler to
    /// be called once).
    pub fn destroy(&mut self) {
        self.delegate.cancel_downloads();
        self.navigations.cancel_all();
        // SAFETY: detaching delegates, the handler and the observer this
        // module attached, on the main thread.
        unsafe {
            self.view.stopLoading();
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            for key in [TITLE, LOADING] {
                self.view
                    .removeObserver_forKeyPath(&self.delegate, &NSString::from_str(key));
            }
            self.controller
                .removeScriptMessageHandlerForName(&NSString::from_str(HANDLER));
            if self.test_driver {
                self.controller
                    .removeScriptMessageHandlerForName(&NSString::from_str(RECEIVED));
            }
        }
    }
}

/// Run `f` on the main run loop's next turn, whatever it is in, with nothing
/// borrowed.
fn on_next_turn(f: impl Fn() + 'static) {
    // SAFETY: the block is made, run and released on the main thread, whose
    // run loop this is; the mode is a system constant.
    unsafe {
        let modes = NSArray::from_slice(&[NSRunLoopCommonModes]);
        NSRunLoop::mainRunLoop().performInModes_block(&modes, &RcBlock::new(f));
    }
}

/// Run `f` on the main run loop after `time`, with nothing borrowed.
fn after(time: Duration, f: impl Fn() + 'static) {
    let block = RcBlock::new(move |_: NonNull<NSTimer>| f());
    // SAFETY: the block is made, run and released on the main thread, whose
    // run loop this is; the mode is a system constant.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(time.as_secs_f64(), false, &block);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
}

/// Run `f` once the process of the page shown has answered, or has ended.
///
/// It is asked something it need not run a script for: WebKit takes each
/// script of an app's as the user's doing, and would mark the page as one the
/// user has been active in. Before macOS 12 and iOS 15 there is no such
/// question; `f` then runs at once.
pub fn when_answered(view: &WKWebView, f: impl Fn() + 'static) {
    if !view.respondsToSelector(sel!(requestMediaPlaybackStateWithCompletionHandler:)) {
        return f();
    }
    let done = RcBlock::new(move |_: NSInteger| f());
    // SAFETY: the method takes a block with one `WKMediaPlaybackState`, an
    // `NSInteger`, and copies it; on the main thread.
    unsafe { msg_send![view, requestMediaPlaybackStateWithCompletionHandler: &*done] }
}

fn evaluate(view: &WKWebView, script: &str) {
    // SAFETY: evaluating a script on the main thread, with no completion
    // handler.
    unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(script), None) };
}

/// Run `script`, an expression, in `view`'s page, and give `done` its value as
/// a string (`String(value)`), or the page's error. For test drivers.
pub fn script_result(
    view: &WKWebView,
    script: &str,
    done: impl Fn(Result<String, String>) + 'static,
) {
    let script = format!("String((function () {{ return ({script}); }})())");
    let done = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
        // SAFETY: WebKit passes a retained-for-the-call object or nil.
        done(match unsafe { (value.as_ref(), error.as_ref()) } {
            (_, Some(error)) => Err(page_text(&error.localizedDescription())),
            (Some(value), None) => Ok(value
                .downcast_ref::<NSString>()
                .map(page_text)
                .unwrap_or_default()),
            (None, None) => Ok(String::new()),
        });
    });
    // SAFETY: evaluating a script on the main thread; the block is copied by
    // WebKit.
    unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(&script), Some(&done)) };
}

/// WebKit asks about a navigation or a new window: let the backend's own
/// loads and subframes through, and hold the rest for the core.
fn navigation_action(host: &Weak<dyn Host>, id: WidgetId, ask: NavigationAsk) {
    let Some(host) = host.upgrade() else {
        ask.cancel();
        return;
    };
    if ask.is_subframe() {
        ask.allow();
        return;
    }
    let mut ask = Some(ask);
    let asked = with_web(&*host, id, |web| {
        let provisional = web.provisional;
        ask.take()
            .map(|ask| web.navigations.ask(id, ask, provisional))
    });
    let request = match asked.flatten() {
        Some(Ok(request)) => request,
        Some(Err(own)) => {
            own.allow();
            return;
        }
        None => {
            // The view is gone.
            if let Some(ask) = ask {
                ask.cancel();
            }
            return;
        }
    };
    let navigation = request.navigation;
    host.clone().dispatch(Event::NavigationRequested(request));
    // The core answers in that batch. Unanswered (the event was not
    // delivered, or the policy removed the view), it is refused.
    if let Some(ask) = with_web(&*host, id, |web| web.navigations.take(navigation)).flatten() {
        ask.cancel();
    }
}

/// The page of web view `id` wants a new window (`window.open`). The UI
/// delegate then returns nil, never a new view: an allowed request has loaded
/// in this one.
pub fn new_window(host: &Weak<dyn Host>, id: WidgetId, action: &WKNavigationAction) {
    navigation_action(host, id, NavigationAsk::new(action, None));
}

/// Complete a held navigation with WebKit's download policy.
pub fn download_navigation(host: &dyn Host, id: WidgetId, navigation: u64) {
    let pending = with_web(host, id, |web| {
        Some((web.navigations.take(navigation)?, web.delegate.clone()))
    });
    if let Some((ask, delegate)) = pending.flatten() {
        if delegate.reserve_action(&ask.action) {
            ask.download();
        } else {
            ask.cancel();
        }
    }
}

/// `DecideNavigation`. False if no such navigation is held.
#[must_use]
pub fn decide_navigation(host: &dyn Host, id: WidgetId, navigation: u64, allow: bool) -> bool {
    let decided = with_web(host, id, |web| {
        let decided = web.navigations.decide(navigation, allow)?;
        Some((decided, web.view.clone()))
    });
    let Some((decided, view)) = decided.flatten() else {
        return false;
    };
    decided.carry_out(&view);
    true
}

/// `ReloadWebView`. False if `id` is no web view.
#[must_use]
pub fn reload(host: &Rc<dyn Host>, id: WidgetId) -> bool {
    let Some(failure) = with_web(&**host, id, |web| {
        web.reload();
        web.pending_failure.take()
    }) else {
        return false;
    };
    // A retry of an address that is no URL fails again: say so after letting
    // go of the state.
    report_pending(&Rc::downgrade(host), failure);
    true
}

/// `PostWebMessage`: deliver now, or once the page has loaded. False if `id`
/// is no web view.
#[must_use]
pub fn post_message(host: &dyn Host, id: WidgetId, message: String) -> bool {
    let now = with_web(host, id, |web| {
        if web.loaded && web.queued.is_empty() {
            let post = web.bridge.post(message);
            let script = web.bridge.deliver(&post)?;
            return Some((web.view.clone(), script));
        }
        if web.bridge.has_room(web.queued.iter(), &message) {
            let post = web.bridge.post(message);
            web.queued.push(post);
        }
        None
    });
    let Some(now) = now else {
        return false;
    };
    if let Some((view, script)) = now {
        evaluate(&view, &script);
    }
    true
}

//! `WidgetKind::WebView` on `WKWebView`.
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
//! `window.open` (`createWebViewWithConfiguration:`) — is asked about with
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
//! loads (WebKit's `WKNavigation` for it), never the page being left.
//!
//! **Failures.** A main-frame load that fails reports `WebViewLoadFailed`
//! with the reason its `NSError` gives ([`failure_reason`]); not one WebKit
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
//! `MacosTestDriver::page_messages`. An app never gets the handler.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::protocol::{
    Event, NavigationKind, NavigationRequest, Prop, WebViewFailure, WebViewFailureReason, WidgetId,
    DEFAULT_WEB_VIEW_RESTARTS,
};
use aluminium_web_bridge::{Bridge, Incoming, Load};
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CFRange, CFString};
use objc2_foundation::{
    NSArray, NSError, NSKeyValueObservingOptions, NSObject, NSObjectNSKeyValueObserverRegistration,
    NSObjectProtocol, NSRect, NSString, NSURLErrorFailingURLErrorKey, NSURLRequest, NSURL,
};
use objc2_web_kit::{
    WKFrameInfo, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationType, WKOpenPanelParameters, WKScriptMessage, WKScriptMessageHandler, WKUIDelegate,
    WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    WKWebViewConfiguration, WKWindowFeatures,
};

use super::app::Shared;
use super::dialog::{ScriptDialogs, WebPanel, WebRequest};
use super::widget::{NativeWidget, WidgetEntry};

/// Copy WebKit text in Foundation's native UTF-16 representation. Keep
/// valid pairs intact and use the Unicode replacement character elsewhere.
pub(super) fn page_text(text: &NSString) -> String {
    let len = text.length();
    let mut units = vec![0u16; len];
    // Swift-backed strings can declare a different range encoding for
    // getCharacters:range:. Read the UTF-16 units through Core Foundation.
    // SAFETY: NSString and CFString are toll-free bridged. The range
    // covers the immutable string and the buffer has room for every unit.
    unsafe {
        let text: &CFString = &*std::ptr::from_ref(text).cast();
        let all = CFRange {
            location: 0,
            length: len as isize,
        };
        text.characters(all, units.as_mut_ptr());
    }
    String::from_utf16_lossy(&units)
}

/// The script message handler's name: `window.webkit.messageHandlers.<it>`.
const HANDLER: &str = "aluminium";

/// The test driver's handler for what the page received (module docs).
const RECEIVED: &str = "aluminiumReceived";

/// The key path observed for title changes.
const TITLE: &str = "title";

/// A navigation held until the core decides it.
struct Held {
    /// WebKit's decision handler; `None` for `window.open`, which WebKit
    /// asks about synchronously and which is always refused to WebKit.
    handler: Option<RcBlock<dyn Fn(WKNavigationActionPolicy)>>,
    new_window: bool,
    request: Retained<NSURLRequest>,
}

/// A web view's native parts and its navigation state.
pub(super) struct WebView {
    pub(super) view: Retained<WKWebView>,
    delegate: Retained<WebDelegate>,
    controller: Retained<WKUserContentController>,
    /// Navigations waiting for `DecideNavigation`, by id.
    held: HashMap<u64, Held>,
    next_navigation: u64,
    /// URLs of main-frame loads this backend started (the app's `Url`s,
    /// and new-window requests the core allowed), oldest first. A
    /// navigation to one of them loads without asking; it also retires
    /// the older ones, which a newer load superseded.
    expected: VecDeque<String>,
    /// The navigation of the app's latest `Url` load until it finishes or
    /// fails: messages queued meanwhile are that page's.
    target: Option<Retained<WKNavigation>>,
    target_load: Load,
    /// Only an explicit app request starts a fresh dialog count on commit.
    /// A process restart can have the same bridge load kind.
    reset_dialogs_on_commit: bool,
    bridge: Bridge,
    /// A main-frame navigation has started and not yet committed.
    provisional: bool,
    /// The current page has finished loading and no load is starting:
    /// messages go straight in.
    loaded: bool,
    /// The committed document has finished loading (whatever is starting
    /// over it).
    document_ready: bool,
    /// Messages waiting for the page to finish loading, in order.
    queued: Vec<String>,
    /// How many load failures this view has reported (test driver
    /// readback: a failed load leaves no other trace a test can wait on).
    pub(super) failures_reported: u32,
    /// How many of the page's navigations the core refused, for the test
    /// kit's wait.
    pub(super) navigations_refused: u32,
    /// A failure `open` found before WebKit could (not a URL), for the
    /// caller to report once it holds no borrow of the state.
    pending_failure: Option<WebViewFailure>,
    /// What the page's bridge received, in order (test driver only; see
    /// the module docs).
    pub(super) received: Vec<String>,
    /// The `aluminiumReceived` handler is installed.
    test_driver: bool,
    /// The title last reported.
    title: String,
    /// The URL the app set last.
    pub(super) url: String,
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

thread_local! {
    /// [`CALM`], or what a test set in its place.
    static CALM_NOW: std::cell::Cell<Duration> = const { std::cell::Cell::new(CALM) };
}

/// Stand in `calm` for [`CALM`] (`None`: the real one), for tests.
pub(super) fn set_calm(calm: Option<Duration>) {
    CALM_NOW.with(|c| c.set(calm.unwrap_or(CALM)));
}

pub(super) struct DelegateIvars {
    // A page navigation keeps the same settings. Only an app load
    // replaces them, leaving any outstanding reply with its old copy.
    dialogs: std::cell::RefCell<Rc<ScriptDialogs>>,
    shared: Weak<Shared>,
    id: WidgetId,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `WebDelegate` has
    // no `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumWebViewDelegate"]
    #[ivars = DelegateIvars]
    /// One web view's navigation and UI delegate, script message handler
    /// and title observer.
    pub(super) struct WebDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for WebDelegate {}

    // SAFETY: the methods below match the protocol's signatures.
    unsafe impl WKNavigationDelegate for WebDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(
            &self,
            _web_view: &WKWebView,
            action: &WKNavigationAction,
            handler: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                handler.call((WKNavigationActionPolicy::Cancel,));
                return;
            };
            shared.navigation_action(self.ivars().id, action, Some(handler.copy()));
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start(&self, _web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.with_web(|web| {
                web.provisional = true;
                web.loaded = false;
            });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, navigation: Option<&WKNavigation>) {
            // SAFETY: a plain property read on the main thread.
            let url = unsafe { web_view.URL() }.map(|u| url_string(&u)).unwrap_or_default();
            let mut page_navigation = true;
            let bind = self.with_web(|web| {
                web.provisional = false;
                web.loaded = false;
                web.document_ready = false;
                web.failed = None;
                let load = if web.target.is_some() && web.targets(navigation) {
                    page_navigation = false;
                    if std::mem::take(&mut web.reset_dialogs_on_commit) {
                        self.ivars().dialogs.replace(Default::default());
                    }
                    std::mem::replace(&mut web.target_load, Load::Restore)
                } else {
                    Load::Page
                };
                web.bridge.commit(&url, load)
            });
            self.retire_panels(page_navigation);
            if let Some(script) = bind {
                evaluate(web_view, &script);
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
                // SAFETY: a plain property read on the main thread.
                if unsafe { web.view.isLoading() } {
                    return None;
                }
                web.loaded = web.document_ready;
                let queued = std::mem::take(&mut web.queued);
                if !web.loaded && !queued.is_empty() {
                    eprintln!(
                        "aluminium-macos: WebView: no page loaded; {} message(s) dropped",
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
            self.retire_panels(false);
            let ended = self.with_web(|web| (web.process_ended(), web.pending_failure.take()));
            let Some((lost, pending)) = ended else {
                return;
            };
            WebView::report_pending(&self.ivars().shared, pending);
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

    // SAFETY: these methods match WKUIDelegate. Each copied completion
    // block is answered once, including cancellation and view teardown.
    unsafe impl WKUIDelegate for WebDelegate {
        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(
            &self,
            _view: &WKWebView,
            parameters: &WKOpenPanelParameters,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            // SAFETY: the parameters belong to this request. Directory
            // selection is optional on earlier macOS systems.
            let (multiple, directories) = unsafe {
                (
                    parameters.allowsMultipleSelection(),
                    super::availability::responds(parameters, objc2::sel!(allowsDirectories))
                        && parameters.allowsDirectories(),
                )
            };
            self.present_panel(frame, None, WebRequest::Files {
                multiple,
                directories,
                reply: reply.copy(),
            });
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            _view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn()>,
        ) {
            self.present_panel(frame, Some(message), WebRequest::Alert(reply.copy()));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(
            &self,
            _view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn(Bool)>,
        ) {
            self.present_panel(frame, Some(message), WebRequest::Confirm(reply.copy()));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            _view: &WKWebView,
            message: &NSString,
            default: Option<&NSString>,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn(*mut NSString)>,
        ) {
            self.present_panel(frame, Some(message), WebRequest::Prompt {
                default: default.map(Retained::from).unwrap_or_else(|| NSString::from_str("")),
                reply: reply.copy(),
            });
        }

        #[unsafe(method(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(
            &self,
            _web_view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> *mut WKWebView {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.navigation_action(self.ivars().id, action, None);
            }
            // Never a new view: an allowed request loaded in this one.
            std::ptr::null_mut()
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
            // SAFETY: read the sending frame's security origin on the main thread.
            let (scheme, host, port) = unsafe {
                let origin = frame.securityOrigin();
                (page_text(&origin.protocol()), page_text(&origin.host()), origin.port())
            };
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
        // Key-value observing of the web view's `title`.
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
            if key_path.is_none_or(|k| page_text(k) != TITLE) {
                return;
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
    fn present_panel(&self, frame: &WKFrameInfo, message: Option<&NSString>, request: WebRequest) {
        // SAFETY: read the initiating frame's origin while it is live.
        let (scheme, host, port) = unsafe {
            let origin = frame.securityOrigin();
            (
                page_text(&origin.protocol()),
                page_text(&origin.host()),
                origin.port(),
            )
        };
        let title = if host.is_empty() {
            match scheme.as_str() {
                "file" => "Local file".to_owned(),
                _ => "Web page".to_owned(),
            }
        } else if port == 0 {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{port}")
        };
        let dialogs = self.ivars().dialogs.borrow().clone();
        WebPanel::present(
            &self.ivars().shared,
            self.ivars().id,
            title,
            message.map(page_text).unwrap_or_default(),
            dialogs,
            request,
        );
    }

    fn retire_panels(&self, page_navigation: bool) {
        if let Some(shared) = self.ivars().shared.upgrade() {
            shared.cancel_web_panels(self.ivars().id, page_navigation);
        }
    }

    /// What to tell the app of `error`; `None` for a load that was stopped:
    /// by a newer one, a refusal, or WebKit handing it to something else.
    fn failure(&self, error: &NSError) -> Option<WebViewFailure> {
        let (domain, code) = (page_text(&error.domain()), error.code());
        let reason = failure_reason(&domain, code)?;
        // SAFETY: Foundation's immutable constant.
        let key = unsafe { NSURLErrorFailingURLErrorKey };
        let url = error
            .userInfo()
            .objectForKey(key)
            .and_then(|url| url.downcast::<NSURL>().ok())
            .and_then(|url| url.absoluteString())
            .map(|url| page_text(&url))
            .or_else(|| self.with_web(|web| web.url.clone()))
            .unwrap_or_default();
        let words = page_text(&error.localizedDescription());
        Some(
            WebViewFailure::new(self.ivars().id, url, reason)
                .detail(format!("{words} ({domain} {code})")),
        )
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

    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars {
            shared,
            id,
            dialogs: Default::default(),
        });
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        unsafe { msg_send![super(this), init] }
    }

    /// Run `f` on this delegate's web view state, if the view still exists.
    fn with_web<T>(&self, f: impl FnOnce(&mut WebView) -> T) -> Option<T> {
        let shared = self.ivars().shared.upgrade()?;
        let mut st = shared.state.borrow_mut();
        match st.widgets.get_mut(&self.ivars().id).map(|e| &mut e.widget) {
            Some(NativeWidget::WebView(web)) => Some(f(web)),
            _ => None,
        }
    }

    fn dispatch(&self, event: impl FnOnce(WidgetId) -> Event) {
        if let Some(shared) = self.ivars().shared.upgrade() {
            let id = self.ivars().id;
            if shared.state.borrow().widgets.contains_key(&id) {
                shared.dispatch(event(id));
            }
        }
    }
}

pub(super) fn create_web_view(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
) -> NativeWidget {
    let test_driver = shared
        .upgrade()
        .is_some_and(|shared| shared.state.borrow().test_driver);
    let delegate = WebDelegate::new(mtm, shared, id);
    // SAFETY (the block): the configuration, controller and script are
    // fresh objects configured on the main thread before the view exists;
    // the handler and delegates are this module's `WebDelegate`, which the
    // `WebView` keeps alive and detaches in `destroy` (the controller holds
    // the handler strongly, the view its delegates weakly).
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
        let view = WKWebView::initWithFrame_configuration(
            WKWebView::alloc(mtm),
            NSRect::ZERO,
            &configuration,
        );
        // Web Inspector is available per view from macOS 13.3.
        if cfg!(all(debug_assertions, feature = "web-inspector"))
            && super::availability::responds(&*view, objc2::sel!(setInspectable:))
        {
            view.setInspectable(true);
        }
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        view.addObserver_forKeyPath_options_context(
            &delegate,
            &NSString::from_str(TITLE),
            NSKeyValueObservingOptions::New,
            std::ptr::null_mut(),
        );
        (view, controller)
    };
    NativeWidget::WebView(Box::new(WebView {
        view,
        delegate,
        controller,
        held: HashMap::new(),
        next_navigation: 0,
        expected: VecDeque::new(),
        target: None,
        target_load: Load::Page,
        reset_dialogs_on_commit: false,
        bridge: Bridge::default(),
        provisional: false,
        loaded: false,
        document_ready: false,
        queued: Vec::new(),
        failures_reported: 0,
        navigations_refused: 0,
        pending_failure: None,
        received: Vec::new(),
        test_driver,
        title: String::new(),
        url: String::new(),
        failed: None,
        max_restarts: DEFAULT_WEB_VIEW_RESTARTS,
        restarts: 0,
        loaded_at: None,
    }))
}

impl WebView {
    fn deliveries(&self, queued: Vec<String>) -> Vec<String> {
        queued
            .into_iter()
            .filter_map(|m| self.bridge.delivery(&m))
            .collect()
    }

    /// Load the app's `Url`.
    fn load(&mut self, url: &str) {
        self.url = url.to_string();
        self.reset_dialogs_on_commit = true;
        self.restarts = 0;
        self.failed = None;
        self.bridge.declare(url);
        self.open(url, Load::Declare);
    }

    /// Load `url` without asking the core.
    fn open(&mut self, url: &str, load: Load) {
        let Some(ns) = super::services::ns_url(url) else {
            eprintln!("aluminium-macos: WebView: not a URL: {url:?}");
            self.failed = Some((url.to_string(), load));
            // The caller may hold the state: it reports this when it no
            // longer does (`report_pending`).
            let id = self.delegate.ivars().id;
            self.failures_reported += 1;
            self.pending_failure =
                Some(WebViewFailure::new(id, url, WebViewFailureReason::Other).detail("not a URL"));
            return;
        };
        let address = url_string(&ns);
        self.expected.push_back(address.clone());
        if load == Load::Declare {
            // WebKit can return a navigation for a fragment change without
            // starting a load. Keep the current document ready in that case.
            // SAFETY: a plain property read on the main thread.
            let current = unsafe { self.view.URL() }.map(|u| url_string(&u));
            if !self.provisional
                && current.is_some_and(|u| {
                    address.split_once('#').is_some_and(|(base, _)| {
                        same_url(base, u.split('#').next().unwrap_or_default())
                    })
                })
            {
                self.start(&ns);
                return;
            }
        }
        // The page shown is on its way out: a message posted from here on
        // waits for the new page's `didFinish`, as the contract has it.
        self.loaded = false;
        self.target_load = load;
        self.target = self.start(&ns);
    }

    /// Report the failure `open` kept, if any, once the batch being
    /// applied ends. Call it holding no borrow of the state.
    fn report_pending(shared: &std::rc::Weak<Shared>, failure: Option<WebViewFailure>) {
        if let Some(failure) = failure {
            super::app_alert::report_when_idle(
                shared.clone(),
                Some(Event::WebViewLoadFailed(failure)),
            );
        }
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
            // SAFETY: a plain property read on the main thread.
            None => unsafe { self.view.URL() }
                .map(|url| url_string(&url))
                .filter(|url| !url.is_empty())
                .unwrap_or_else(|| self.url.clone()),
        };
        let load = self.retry_kind();
        // A restart continues a pending app request. A commit has
        // already consumed the reset for a page that was on screen.
        self.reset_dialogs_on_commit &= self.target.is_some();
        self.bridge.clear();
        self.provisional = false;
        self.loaded = false;
        self.document_ready = false;
        self.target = None;
        // A page that loaded and stayed up a while begins a new row; one
        // still loading (a restart that hangs) does not.
        let calm = CALM_NOW.with(std::cell::Cell::get);
        if self.loaded_at.take().is_some_and(|at| at.elapsed() >= calm) {
            self.restarts = 0;
        }
        if self.restarts < self.max_restarts {
            self.restarts += 1;
            eprintln!("aluminium-macos: WebView: the page's process ended; loading it again");
            self.open(&url, load);
            return None;
        }
        self.expected.clear();
        // For a page that is gone; never a later one's.
        self.queued.clear();
        self.failed = Some((url.clone(), load));
        Some(url)
    }

    /// `ReloadWebView`: the page shown, or the one wanted in its place.
    fn reload(&mut self) {
        self.reset_dialogs_on_commit = true;
        self.restarts = 0;
        let shown = self.target.is_none() && self.failed.is_none();
        // SAFETY: a plain property read on the main thread.
        let url = unsafe { self.view.URL() }.filter(|_| shown);
        match url {
            Some(url) => {
                self.expected.push_back(url_string(&url));
                self.loaded = false;
                // SAFETY: as above.
                self.target = unsafe { self.view.reload() };
                self.target_load = Load::Restore;
            }
            None => {
                let (url, load) = self
                    .failed
                    .take()
                    .unwrap_or_else(|| (self.url.clone(), self.retry_kind()));
                self.open(&url, load);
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

    /// Start loading `url` in the main frame; WebKit's navigation for it.
    fn start(&self, url: &NSURL) -> Option<Retained<WKNavigation>> {
        // SAFETY: loading a request on the main thread; a file URL gets
        // read access to its own directory, as a page needs for its
        // stylesheets, images and links next to it.
        unsafe {
            if url.isFileURL() {
                let directory = url
                    .URLByDeletingLastPathComponent()
                    .unwrap_or_else(|| url.retain());
                self.view
                    .loadFileURL_allowingReadAccessToURL(url, &directory)
            } else {
                self.view.loadRequest(&NSURLRequest::requestWithURL(url))
            }
        }
    }

    /// Detach everything that refers back to this backend, and cancel the
    /// navigations still held (WebKit requires every decision handler to
    /// be called once).
    pub(super) fn destroy(&mut self) {
        self.delegate.retire_panels(false);
        for (_, held) in self.held.drain() {
            if let Some(handler) = held.handler {
                handler.call((WKNavigationActionPolicy::Cancel,));
            }
        }
        // SAFETY: detaching delegates, the handler and the observer this
        // module attached, on the main thread.
        unsafe {
            self.view.stopLoading();
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.view
                .removeObserver_forKeyPath(&self.delegate, &NSString::from_str(TITLE));
            self.controller
                .removeScriptMessageHandlerForName(&NSString::from_str(HANDLER));
            if self.test_driver {
                self.controller
                    .removeScriptMessageHandlerForName(&NSString::from_str(RECEIVED));
            }
        }
    }
}

use objc2::Message;

fn evaluate(view: &WKWebView, script: &str) {
    // SAFETY: evaluating a script on the main thread, with no completion
    // handler.
    unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(script), None) };
}

/// What an `NSError` of a failed load is to the app; `None` for a load that
/// was stopped and has not failed.
fn failure_reason(domain: &str, code: isize) -> Option<WebViewFailureReason> {
    use WebViewFailureReason as R;
    // The codes are Foundation's `NSURLError...` (`NSURLError.h`) and
    // WebKit's `WKErrorDomain` predecessors (`WebKitErrors.h`).
    Some(match (domain, code) {
        ("NSURLErrorDomain", -999) => return None, // cancelled
        // Interrupted by a policy change (a refusal, a download), or
        // handled by a plug-in.
        ("WebKitErrorDomain", 102 | 204) => return None,
        ("NSURLErrorDomain", -1003 | -1006) => R::HostNotFound,
        ("NSURLErrorDomain", -1001) => R::TimedOut,
        // Cannot connect, connection lost, not connected, roaming off,
        // call active, data not allowed.
        ("NSURLErrorDomain", -1004 | -1005 | -1009 | -1018 | -1019 | -1020) => R::Unreachable,
        // No secure connection, and the certificate errors after it.
        ("NSURLErrorDomain", -1206..=-1200) => R::Certificate,
        _ => R::Other,
    })
}

/// `url`'s absolute string.
fn url_string(url: &NSURL) -> String {
    url.absoluteString()
        .map(|s| page_text(&s))
        .unwrap_or_default()
}

/// Whether two absolute URLs name the same page, as WebKit reports a
/// URL it was given: the scheme and host compared without case
/// (`http://LOCALHOST` loads as `http://localhost`), a default port
/// dropped, and an empty path as `/` (`https://host` loads as
/// `https://host/`). Paths, queries and fragments must match exactly.
fn same_url(a: &str, b: &str) -> bool {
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

/// Apply a prop that concerns web views.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let NativeWidget::WebView(web) = &mut entry.widget else {
        return;
    };
    match prop {
        Prop::Url(url) => {
            web.load(&url);
            let shared = web.delegate.ivars().shared.clone();
            WebView::report_pending(&shared, web.pending_failure.take());
        }
        Prop::MaxRestarts(max) => web.max_restarts = max,
        _ => {}
    }
}

fn kind_of(action: &WKNavigationAction, provisional: bool) -> NavigationKind {
    // SAFETY: a plain property read on the main thread.
    match unsafe { action.navigationType() } {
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

impl Shared {
    /// WebKit asks about a navigation (`handler` set) or a new window
    /// (`window.open`, no handler): let the backend's own loads and
    /// subframes through, and hold the rest for the core.
    fn navigation_action(
        self: &Rc<Self>,
        id: WidgetId,
        action: &WKNavigationAction,
        handler: Option<RcBlock<dyn Fn(WKNavigationActionPolicy)>>,
    ) {
        // SAFETY: plain property reads on the main thread.
        let (target_main, request) = unsafe {
            (
                action.targetFrame().map(|f| f.isMainFrame()),
                action.request(),
            )
        };
        // No target frame: the page wants a new window.
        let new_window = handler.is_none() || target_main.is_none();
        let allow = |handler: &Option<RcBlock<dyn Fn(WKNavigationActionPolicy)>>| {
            if let Some(handler) = handler {
                handler.call((WKNavigationActionPolicy::Allow,));
            }
        };
        if target_main == Some(false) && handler.is_some() {
            allow(&handler);
            return;
        }
        let url = request
            .URL()
            .and_then(|u| u.absoluteString())
            .map(|s| page_text(&s))
            .unwrap_or_default();
        let navigation = {
            let mut st = self.state.borrow_mut();
            let Some(NativeWidget::WebView(web)) = st.widgets.get_mut(&id).map(|e| &mut e.widget)
            else {
                drop(st);
                if let Some(handler) = handler {
                    handler.call((WKNavigationActionPolicy::Cancel,));
                }
                return;
            };
            if !new_window {
                if let Some(index) = web.expected.iter().position(|u| same_url(u, &url)) {
                    web.expected.drain(..=index);
                    drop(st);
                    allow(&handler);
                    return;
                }
            }
            web.next_navigation += 1;
            let navigation = web.next_navigation;
            let kind = kind_of(action, web.provisional);
            web.held.insert(
                navigation,
                Held {
                    handler,
                    new_window,
                    request,
                },
            );
            (navigation, kind)
        };
        let (navigation, kind) = navigation;
        self.dispatch(Event::NavigationRequested(
            NavigationRequest::new(id, navigation, url)
                .kind(kind)
                .new_window(new_window),
        ));
        // The core answers in that batch. Unanswered (the event was not
        // delivered, or the policy removed the view), it is refused.
        let unanswered = {
            let mut st = self.state.borrow_mut();
            match st.widgets.get_mut(&id).map(|e| &mut e.widget) {
                Some(NativeWidget::WebView(web)) => web.held.remove(&navigation),
                _ => None,
            }
        };
        if let Some(Held {
            handler: Some(handler),
            ..
        }) = unanswered
        {
            handler.call((WKNavigationActionPolicy::Cancel,));
        }
    }

    /// `DecideNavigation`.
    pub(super) fn decide_navigation(&self, id: WidgetId, navigation: u64, allow: bool) {
        let decided = {
            let mut st = self.state.borrow_mut();
            match st.widgets.get_mut(&id).map(|e| &mut e.widget) {
                Some(NativeWidget::WebView(web)) => {
                    let held = web.held.remove(&navigation);
                    if !allow && held.is_some() {
                        web.navigations_refused += 1;
                    }
                    // An allowed new window loads here instead: this load
                    // is the backend's own, so it is not asked about again.
                    if let Some(held) = held.as_ref().filter(|h| allow && h.new_window) {
                        if let Some(url) = held.request.URL() {
                            web.expected.push_back(url_string(&url));
                        }
                    }
                    held.map(|held| (held, web.view.clone()))
                }
                _ => None,
            }
        };
        let Some((held, view)) = decided else {
            super::violation(format_args!(
                "DecideNavigation for unknown navigation {navigation} of {id}"
            ));
            return;
        };
        if held.new_window {
            if let Some(handler) = held.handler {
                handler.call((WKNavigationActionPolicy::Cancel,));
            }
            if allow {
                // SAFETY: loading a request on the main thread.
                unsafe { view.loadRequest(&held.request) };
            }
        } else if let Some(handler) = held.handler {
            handler.call((if allow {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }

    /// `ReloadWebView`.
    pub(super) fn reload_web_view(&self, id: WidgetId) {
        let mut st = self.state.borrow_mut();
        match st.widgets.get_mut(&id).map(|e| &mut e.widget) {
            Some(NativeWidget::WebView(web)) => {
                web.reload();
                let (shared, failure) = (
                    web.delegate.ivars().shared.clone(),
                    web.pending_failure.take(),
                );
                // A retry of an address that is no URL fails again: say so
                // after letting go of the state.
                drop(st);
                WebView::report_pending(&shared, failure);
            }
            _ => {
                drop(st);
                super::violation(format_args!("ReloadWebView for non-web-view {id}"));
            }
        }
    }

    /// `PostWebMessage`: deliver now, or once the page has loaded.
    pub(super) fn post_web_message(&self, id: WidgetId, message: String) {
        let now = {
            let mut st = self.state.borrow_mut();
            match st.widgets.get_mut(&id).map(|e| &mut e.widget) {
                Some(NativeWidget::WebView(web)) if web.loaded && web.queued.is_empty() => web
                    .bridge
                    .delivery(&message)
                    .map(|script| (web.view.clone(), script)),
                Some(NativeWidget::WebView(web)) => {
                    if web.bridge.has_room(web.queued.iter(), &message) {
                        web.queued.push(message);
                    }
                    None
                }
                _ => {
                    drop(st);
                    super::violation(format_args!("PostWebMessage for non-web-view {id}"));
                    None
                }
            }
        };
        if let Some((view, message)) = now {
            evaluate(&view, &message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::same_url;
    use aluminium_web_bridge::js_string;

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

    #[test]
    fn messages_become_javascript_string_literals() {
        assert_eq!(js_string("plain"), r#""plain""#);
        assert_eq!(js_string("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(js_string("1\n2\u{2028}3"), r#""1\n2\u20283""#);
        assert_eq!(js_string("\u{1}"), r#""\u0001""#);
        assert_eq!(js_string("héllo 🌍"), "\"héllo 🌍\"");
    }
}

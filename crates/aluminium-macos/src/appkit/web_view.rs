//! `WidgetKind::WebView`: the AppKit side of `aluminium-apple-web`, which has
//! the view's state, the navigation policy, the messages, and what happens
//! when a load fails or the page's process ends; see its `web_view` module.
//! Here are the UI delegate, which asks for the page's dialogs and file
//! panels (`dialog::web`), and the way from the core's commands to it.

use std::ops::{Deref, DerefMut};
use std::rc::{Rc, Weak};

pub(super) use aluminium_apple_web::set_calm;
use aluminium_apple_web::{CommitOrigin, Host, PageOrigin, ScriptDialog, WKWebView};
use aluminium_core::protocol::{Event, Prop, WidgetId};
use block2::DynBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_web_kit::{
    WKFrameInfo, WKNavigationAction, WKOpenPanelParameters, WKUIDelegate, WKWebViewConfiguration,
    WKWindowFeatures,
};

use super::app::Shared;
use super::dialog::{FileRequest, WebRequest};
use super::widget::{NativeWidget, WidgetEntry};

/// A web view, and the UI delegate WebKit holds weakly.
pub(super) struct WebView {
    web: aluminium_apple_web::WebView,
    _ui: Retained<WebUiDelegate>,
    /// The page has its keys before the app (`Prop::WebKeys`).
    pub(super) page_first: bool,
}

impl Deref for WebView {
    type Target = aluminium_apple_web::WebView;
    fn deref(&self) -> &Self::Target {
        &self.web
    }
}

impl DerefMut for WebView {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.web
    }
}

pub(super) struct DelegateIvars {
    shared: Weak<Shared>,
    id: WidgetId,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `WebUiDelegate` has
    // no `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumWebViewUiDelegate"]
    #[ivars = DelegateIvars]
    /// One web view's UI delegate.
    pub(super) struct WebUiDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for WebUiDelegate {}

    // SAFETY: the methods below match the protocol's signatures.
    unsafe impl WKUIDelegate for WebUiDelegate {
        #[unsafe(method(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(
            &self,
            _web_view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> *mut WKWebView {
            aluminium_apple_web::new_window(&self.host(), self.ivars().id, action);
            // Never a new view: an allowed request loaded in this one.
            std::ptr::null_mut()
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(
            &self,
            _web_view: &WKWebView,
            parameters: &WKOpenPanelParameters,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            // SAFETY: the parameters belong to this request. Directory
            // selection is optional on earlier macOS systems.
            let (multiple, directories) = unsafe {
                (
                    parameters.allowsMultipleSelection(),
                    super::availability::responds(parameters, sel!(allowsDirectories))
                        && parameters.allowsDirectories(),
                )
            };
            let origin = PageOrigin::of(frame);
            self.present(WebRequest::Files(FileRequest::new(
                origin,
                multiple,
                directories,
                reply.copy(),
            )));
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn()>,
        ) {
            let id = self.ivars().id;
            let dialog = ScriptDialog::alert(&self.host(), id, frame, message, reply);
            self.present(WebRequest::Script(dialog));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn(Bool)>,
        ) {
            let id = self.ivars().id;
            let dialog = ScriptDialog::confirm(&self.host(), id, frame, message, reply);
            self.present(WebRequest::Script(dialog));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            default: Option<&NSString>,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn(*mut NSString)>,
        ) {
            let id = self.ivars().id;
            let dialog = ScriptDialog::prompt(&self.host(), id, frame, message, default, reply);
            self.present(WebRequest::Script(dialog));
        }
    }
);

impl WebUiDelegate {
    fn host(&self) -> Weak<dyn Host> {
        self.ivars().shared.clone()
    }

    /// Show `request`, or drop it, which answers it, if the view is gone.
    fn present(&self, request: WebRequest) {
        if let Some(shared) = self.ivars().shared.upgrade() {
            shared.present_web_panel(self.ivars().id, request);
        }
    }

    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { shared, id });
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        unsafe { msg_send![super(this), init] }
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
    let ui = WebUiDelegate::new(mtm, shared.clone(), id);
    let web = aluminium_apple_web::WebView::new(mtm, shared, id, test_driver, "aluminium-macos");
    // SAFETY: on the main thread; the entry keeps the delegate as long as
    // the view, and `destroy` detaches it.
    unsafe {
        web.view.setUIDelegate(Some(ProtocolObject::from_ref(&*ui)));
    }
    NativeWidget::WebView(Box::new(WebView {
        web,
        _ui: ui,
        page_first: false,
    }))
}

/// Apply a prop that concerns web views.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let NativeWidget::WebView(web) = &mut entry.widget else {
        return;
    };
    match prop {
        Prop::Url(url) => web.load(&url),
        Prop::MaxRestarts(max) => web.set_max_restarts(max),
        Prop::WebKeys(keys) => web.page_first = keys.page_first(),
        _ => {}
    }
}

impl Host for Shared {
    fn downloads_enabled(&self) -> bool {
        self.core.capabilities().web_downloads && !self.state.borrow().quit
    }

    fn can_begin_download(&self, id: WidgetId, trusted: bool) -> bool {
        let st = self.state.borrow();
        let Some(NativeWidget::WebView(view)) = st.widgets.get(&id).map(|e| &e.widget) else {
            return false;
        };
        let total = st
            .widgets
            .values()
            .map(|entry| match &entry.widget {
                NativeWidget::WebView(web) => web.download_slots_used(),
                _ => 0,
            })
            .sum();
        self.core
            .can_begin_download(id, trusted, view.download_slots_used(), total)
    }

    fn prepare_download(
        &self,
        path: &std::path::Path,
        overwrite: bool,
        size: Option<u64>,
    ) -> Result<Box<dyn aluminium_apple_web::DownloadTarget>, aluminium_apple_web::FileError> {
        let file = super::downloads::prepare(path, overwrite, size)?;
        if self.state.borrow().test_driver {
            self.state.borrow_mut().last_download_stage = file
                .url()
                .to_file_path()
                .and_then(|p| p.parent().map(std::path::Path::to_owned));
        }
        Ok(file)
    }
    fn with_web_view(&self, id: WidgetId, f: &mut dyn FnMut(&mut aluminium_apple_web::WebView)) {
        let mut st = self.state.borrow_mut();
        if let Some(NativeWidget::WebView(web)) = st.widgets.get_mut(&id).map(|e| &mut e.widget) {
            f(web);
        }
    }

    fn dispatch(self: Rc<Self>, event: Event) {
        Shared::dispatch(&self, event);
    }

    fn report_when_idle(self: Rc<Self>, event: Event) {
        super::app_alert::report_when_idle(Rc::downgrade(&self), Some(event));
    }

    fn page_replaced(self: Rc<Self>, id: WidgetId) {
        self.cancel_web_panels(id, None);
    }

    fn page_committed(self: Rc<Self>, id: WidgetId, origin: CommitOrigin) {
        self.cancel_web_panels(id, Some(origin));
    }

    fn process_ended(self: Rc<Self>, id: WidgetId) {
        self.cancel_web_panels(id, None);
    }
}

impl Shared {
    /// `DecideNavigation`.
    pub(super) fn decide_navigation(&self, id: WidgetId, navigation: u64, allow: bool) {
        if !aluminium_apple_web::decide_navigation(self, id, navigation, allow) {
            super::violation(format_args!(
                "DecideNavigation for unknown navigation {navigation} of {id}"
            ));
        }
    }

    /// `ReloadWebView`.
    pub(super) fn reload_web_view(self: &Rc<Self>, id: WidgetId) {
        let host: Rc<dyn Host> = self.clone();
        if !aluminium_apple_web::reload(&host, id) {
            super::violation(format_args!("ReloadWebView for non-web-view {id}"));
        }
    }

    /// `PostWebMessage`.
    pub(super) fn post_web_message(&self, id: WidgetId, message: String) {
        if !aluminium_apple_web::post_message(self, id, message) {
            super::violation(format_args!("PostWebMessage for non-web-view {id}"));
        }
    }
}

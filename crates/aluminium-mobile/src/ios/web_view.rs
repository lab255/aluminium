//! `WidgetKind::WebView`: the UIKit side of `aluminium-apple-web`, which has
//! the view's state, the navigation policy, the messages, and what happens
//! when a load fails or the page's process ends; see its `web_view` module.
//! Here are the UI delegate, the way from the core's commands to it, and what
//! the on-screen keyboard means while the focus is in a page.

use std::ops::{Deref, DerefMut};
use std::rc::{Rc, Weak};

use aluminium_apple_web::{CommitOrigin, Host, ScriptDialog, WKWebView};
use aluminium_core::{Event, Prop, WidgetId};
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRunLoop, NSString};
use objc2_ui_kit::{UIScrollViewContentInsetAdjustmentBehavior, UIView, UIWindow};
use objc2_web_kit::{
    WKFrameInfo, WKNavigationAction, WKUIDelegate, WKWebViewConfiguration, WKWindowFeatures,
};

use super::{NativeWidget, Shared};

/// A web view, and the UI delegate WebKit holds weakly.
pub(super) struct WebView {
    web: aluminium_apple_web::WebView,
    _ui: Retained<WebUiDelegate>,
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

struct DelegateIvars {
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
    struct WebUiDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for WebUiDelegate {}

    // Not `runOpenPanelWithParameters:`: without it WebKit shows its own menu
    // and pickers for a file input.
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

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            reply: &DynBlock<dyn Fn()>,
        ) {
            let id = self.ivars().id;
            self.present(ScriptDialog::alert(&self.host(), id, frame, message, reply));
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
            self.present(ScriptDialog::confirm(
                &self.host(),
                id,
                frame,
                message,
                reply,
            ));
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
            self.present(dialog);
        }
    }
);

impl WebUiDelegate {
    fn host(&self) -> Weak<dyn Host> {
        self.ivars().shared.clone()
    }

    fn present(&self, dialog: ScriptDialog) {
        if let Some(shared) = self.ivars().shared.upgrade() {
            shared.present_page_dialog(self.ivars().id, dialog);
        }
    }

    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { shared, id });
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) fn create(shared: &Rc<Shared>, id: WidgetId) -> NativeWidget {
    let mtm = shared.mtm;
    let ui = WebUiDelegate::new(mtm, Rc::downgrade(shared), id);
    let host: Weak<dyn Host> = Rc::<Shared>::downgrade(shared);
    let web = aluminium_apple_web::WebView::new(mtm, host, id, shared.test_driver, "uikit");
    // SAFETY: on the main thread; the entry keeps the delegate as long as
    // the view, and `destroy` detaches it.
    unsafe {
        web.view.setUIDelegate(Some(ProtocolObject::from_ref(&*ui)));
        // The core has placed the view clear of the bars; the page's scroll
        // view would count a bar it reaches under a second time.
        web.view
            .scrollView()
            .setContentInsetAdjustmentBehavior(UIScrollViewContentInsetAdjustmentBehavior::Never);
    }
    NativeWidget::WebView(Box::new(WebView { web, _ui: ui }))
}

/// Apply a prop that only web views have.
pub(super) fn apply_prop(web: &mut WebView, prop: Prop) {
    match prop {
        Prop::Url(url) => web.load(&url),
        Prop::MaxRestarts(max) => web.set_max_restarts(max),
        _ => {}
    }
}

impl Host for Shared {
    fn with_web_view(&self, id: WidgetId, f: &mut dyn FnMut(&mut aluminium_apple_web::WebView)) {
        let mut widgets = self.widgets.borrow_mut();
        if let Some(NativeWidget::WebView(web)) = widgets.get_mut(&id.0).map(|e| &mut e.native) {
            f(web);
        }
    }

    fn dispatch(self: Rc<Self>, event: Event) {
        Shared::dispatch(&self, event);
    }

    fn report_when_idle(self: Rc<Self>, event: Event) {
        self.pending_events.borrow_mut().push_back(event);
        // The batch being applied ends in a pump, which takes the event.
        if !self.dispatching.get() {
            let block = RcBlock::new(move || self.pump());
            // SAFETY: the block is made, run and released on the main thread,
            // whose run loop this is.
            unsafe { NSRunLoop::mainRunLoop().performBlock(&block) };
        }
    }

    fn page_replaced(self: Rc<Self>, id: WidgetId) {
        self.cancel_page_dialogs(id, None);
    }

    fn page_committed(self: Rc<Self>, id: WidgetId, origin: CommitOrigin) {
        self.cancel_page_dialogs(id, Some(origin));
    }

    fn process_ended(self: Rc<Self>, id: WidgetId) {
        self.cancel_page_dialogs(id, None);
    }
}

impl Shared {
    /// `DecideNavigation`.
    pub(super) fn decide_navigation(&self, id: WidgetId, navigation: u64, allow: bool) {
        let held = aluminium_apple_web::decide_navigation(self, id, navigation, allow);
        debug_assert!(held, "DecideNavigation for unknown {navigation} of {id}");
    }

    /// `ReloadWebView`.
    pub(super) fn reload_web_view(self: &Rc<Self>, id: WidgetId) {
        let host: Rc<dyn Host> = self.clone();
        let there = aluminium_apple_web::reload(&host, id);
        debug_assert!(there, "ReloadWebView for non-web-view {id}");
    }

    /// `PostWebMessage`.
    pub(super) fn post_web_message(&self, id: WidgetId, message: String) {
        let there = aluminium_apple_web::post_message(self, id, message);
        debug_assert!(there, "PostWebMessage for non-web-view {id}");
    }

    /// The web view whose page the focus is in, if it is in one. The keyboard
    /// then covers no part of a window: WebKit moves its page for it,
    /// and a window made shorter as well would move the page twice.
    pub(super) fn focus_in_a_page(&self) -> Option<Retained<WKWebView>> {
        // Each window has a first responder; the key one's has the focus.
        Some(self.focused_page_in(UIWindow::isKeyWindow)?.1)
    }

    /// The web view with the first responder of a window that `which` takes.
    pub(super) fn focused_page_in(
        &self,
        which: impl Fn(&UIWindow) -> bool,
    ) -> Option<(WidgetId, Retained<WKWebView>)> {
        let widgets = self.widgets.borrow();
        widgets.iter().find_map(|(&id, entry)| match &entry.native {
            NativeWidget::WebView(web) => {
                let focused = which(&*web.view.window()?) && holds_focus(&web.view);
                focused.then(|| (WidgetId(id), web.view.clone()))
            }
            _ => None,
        })
    }
}

/// Whether `view` or a view in it is the first responder. In a web view it is
/// one of WebKit's own.
pub(super) fn holds_focus(view: &UIView) -> bool {
    view.isFirstResponder() || view.subviews().iter().any(|v| holds_focus(&v))
}

/// The focus has come from a native field, for which the keyboard had made the
/// view shorter: WebKit has moved the page for that size, and moves it for the
/// new one only when asked.
pub(super) fn reveal_focus(view: Retained<WKWebView>) {
    let block = RcBlock::new(move || {
        let script = "document.activeElement?.scrollIntoView({block: 'nearest'})";
        // SAFETY: on the main thread, with no completion handler.
        unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(script), None) };
    });
    // After this layout pass, in which the view gets its new size.
    // SAFETY: the block is made, run and released on the main thread, whose
    // run loop this is.
    unsafe { NSRunLoop::mainRunLoop().performBlock(&block) };
}

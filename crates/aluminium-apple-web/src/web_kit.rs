//! `WKWebView`, on macOS and iOS.
//!
//! `objc2-web-kit` 0.3 declares the class for macOS only, where its
//! superclass is `NSView`. For iOS it is declared here, over `UIView`, with
//! the methods the backends use under the names and signatures the binding
//! gives them, so shared code reads the same on both. When the binding covers
//! iOS, this file becomes one `pub use`.
//!
//! The binding also leaves out, on iOS, the delegate methods that mention a
//! web view. They need no declaration: `define_class!` implements a protocol
//! method from its selector and Rust signature, and in debug builds objc2
//! checks both against the system's protocol when the class is registered.

use objc2::rc::Retained;
#[cfg(target_os = "ios")]
use objc2::MainThreadOnly;
use objc2::{sel, MainThreadMarker};
#[cfg(target_os = "ios")]
use objc2_core_foundation::CGRect;
use objc2_foundation::NSObjectProtocol;
use objc2_web_kit::WKWebViewConfiguration;

#[cfg(target_os = "macos")]
pub use objc2_web_kit::WKWebView;

#[cfg(target_os = "ios")]
pub use ios::WKWebView;

/// A web view with no size yet. In debug builds on iOS the first one checks
/// the declaration below against the system's class.
///
/// Web Inspector can attach only with the `web-inspector` feature, in a build
/// with debug assertions, from macOS 13.3 and iOS 16.4 on.
pub fn new_web_view(
    mtm: MainThreadMarker,
    configuration: &WKWebViewConfiguration,
) -> Retained<WKWebView> {
    #[cfg(all(target_os = "ios", debug_assertions))]
    {
        static CHECKED: std::sync::Once = std::sync::Once::new();
        CHECKED.call_once(ios::check_declaration);
    }
    #[cfg(target_os = "macos")]
    let view = history::new(mtm, configuration);
    #[cfg(target_os = "ios")]
    // SAFETY: the designated initializer, on the main thread.
    let view = unsafe {
        let view = WKWebView::alloc(mtm);
        WKWebView::initWithFrame_configuration(view, CGRect::default(), configuration)
    };
    if cfg!(all(debug_assertions, feature = "web-inspector"))
        && view.respondsToSelector(sel!(setInspectable:))
    {
        // SAFETY: the system has the method; on the main thread.
        unsafe { view.setInspectable(true) };
    }
    view
}

#[cfg(target_os = "macos")]
mod history {
    //! A page's edits in an undo manager of the web view's own. WebKit puts
    //! them in the window's otherwise, where an Undo with the focus elsewhere
    //! (in a dialog over the page) takes them back.

    use std::ffi::c_void;

    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{define_class, ffi, msg_send, MainThreadMarker, MainThreadOnly};
    use objc2_core_foundation::CGRect;
    use objc2_foundation::{NSObjectProtocol, NSUndoManager};
    use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

    /// Its address is the key of the associated undo manager.
    static KEY: u8 = 0;

    fn key() -> *const c_void {
        (&raw const KEY).cast()
    }

    define_class!(
        // The undo manager is an associated object, not an ivar: WebKit asks
        // for it in the view's `dealloc`, when ivars are gone.
        // SAFETY: WKWebView has no subclassing requirements beyond its
        // designated initializer; no `Drop` impl.
        #[unsafe(super = WKWebView)]
        #[thread_kind = MainThreadOnly]
        #[name = "AluminiumWebView"]
        struct AluWebView;

        // SAFETY: `NSObjectProtocol` has no safety requirements.
        unsafe impl NSObjectProtocol for AluWebView {}

        impl AluWebView {
            // SAFETY: overrides the NSResponder method with the same
            // signature; the manager is returned autoreleased.
            #[unsafe(method_id(undoManager))]
            fn undo_manager(&self) -> Option<Retained<NSUndoManager>> {
                let me: *const Self = self;
                // SAFETY: the object is alive, and only `new` sets this key,
                // to an undo manager.
                unsafe {
                    let manager = ffi::objc_getAssociatedObject(me.cast(), key());
                    Retained::retain(manager.cast_mut().cast())
                }
            }
        }
    );

    pub(super) fn new(
        mtm: MainThreadMarker,
        configuration: &WKWebViewConfiguration,
    ) -> Retained<WKWebView> {
        let this = AluWebView::alloc(mtm).set_ivars(());
        let manager = NSUndoManager::new(mtm);
        // SAFETY: WKWebView's designated initializer on the main thread; then
        // the view is alive and keeps the manager.
        unsafe {
            let frame = CGRect::default();
            let view: Retained<AluWebView> =
                msg_send![super(this), initWithFrame: frame, configuration: configuration];
            let to: *const AluWebView = &*view;
            let value: *const NSUndoManager = &*manager;
            ffi::objc_setAssociatedObject(
                to.cast_mut().cast::<AnyObject>(),
                key(),
                value.cast_mut().cast::<AnyObject>(),
                ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
            view.into_super()
        }
    }
}

#[cfg(target_os = "ios")]
mod ios {
    use block2::DynBlock;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{extern_class, extern_conformance, extern_methods, sel, ClassType, MainThreadOnly};
    use objc2_core_foundation::CGRect;
    use objc2_foundation::{NSError, NSString, NSURLRequest, NSURL};
    use objc2_ui_kit::{UIResponder, UIScrollView, UIView};
    use objc2_web_kit::{WKNavigation, WKNavigationDelegate, WKUIDelegate, WKWebViewConfiguration};

    extern_class!(
        /// [Apple's documentation](https://developer.apple.com/documentation/webkit/wkwebview?language=objc)
        #[unsafe(super(UIView, UIResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[derive(Debug, PartialEq, Eq, Hash)]
        pub struct WKWebView;
    );

    extern_conformance!(
        unsafe impl NSObjectProtocol for WKWebView {}
    );

    /// Declares the methods, and [`check_declaration`] over the same list, so
    /// that a method cannot be added without its check.
    macro_rules! methods {
        ($(
            [$($sel:tt)*] $family:ident $check:ty => $ret:ty;
            fn $name:ident($($arg:tt)*) $(-> $out:ty)?;
        )*) => {
            #[allow(non_snake_case, clippy::missing_safety_doc)] // the binding's
            impl WKWebView {
                extern_methods!($(
                    #[unsafe(method($($sel)*))]
                    #[unsafe(method_family = $family)]
                    pub unsafe fn $name($($arg)*) $(-> $out)?;
                )*);
            }

            /// Panic unless the system's class has every method declared
            /// above with the types declared.
            pub fn check_declaration() {
                $(
                    let sel = sel!($($sel)*);
                    if let Err(e) = WKWebView::class().verify_sel::<$check, $ret>(sel) {
                        panic!("WKWebView's {sel} is not as declared: {e}");
                    }
                )*
            }
        };
    }

    type Done = Option<&'static DynBlock<dyn Fn(*mut AnyObject, *mut NSError)>>;
    type Object = *mut AnyObject;

    methods! {
        [initWithFrame:configuration:] init (CGRect, &WKWebViewConfiguration) => Object;
        fn initWithFrame_configuration(
            this: Allocated<Self>,
            frame: CGRect,
            configuration: &WKWebViewConfiguration,
        ) -> Retained<Self>;

        [setNavigationDelegate:] none (Object,) => ();
        fn setNavigationDelegate(
            &self,
            delegate: Option<&ProtocolObject<dyn WKNavigationDelegate>>,
        );

        [setUIDelegate:] none (Object,) => ();
        fn setUIDelegate(&self, delegate: Option<&ProtocolObject<dyn WKUIDelegate>>);

        [loadRequest:] none (&NSURLRequest,) => Object;
        fn loadRequest(&self, request: &NSURLRequest) -> Option<Retained<WKNavigation>>;

        [loadFileURL:allowingReadAccessToURL:] none (&NSURL, &NSURL) => Object;
        fn loadFileURL_allowingReadAccessToURL(
            &self,
            url: &NSURL,
            read_access_url: &NSURL,
        ) -> Option<Retained<WKNavigation>>;

        [title] none () => Object;
        fn title(&self) -> Option<Retained<NSString>>;

        [URL] none () => Object;
        fn URL(&self) -> Option<Retained<NSURL>>;

        [backForwardList] none () => Object;
        fn backForwardList(&self) -> Retained<objc2_web_kit::WKBackForwardList>;

        [isLoading] none () => Bool;
        fn isLoading(&self) -> bool;

        [reload] none () => Object;
        fn reload(&self) -> Option<Retained<WKNavigation>>;

        [stopLoading] none () => ();
        fn stopLoading(&self);

        [scrollView] none () => Object;
        fn scrollView(&self) -> Retained<UIScrollView>;

        [setInspectable:] none (Bool,) => ();
        fn setInspectable(&self, inspectable: bool);

        [evaluateJavaScript:completionHandler:] none (&NSString, Done) => ();
        fn evaluateJavaScript_completionHandler(
            &self,
            script: &NSString,
            done: Option<&DynBlock<dyn Fn(*mut AnyObject, *mut NSError)>>,
        );
    }
}

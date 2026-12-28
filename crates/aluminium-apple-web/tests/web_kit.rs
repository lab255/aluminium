//! The shared web view against the system's WebKit, on macOS and iOS, in a
//! host that has nothing but the view: loads, navigations refused and
//! allowed, messages both ways, a reload and a failure.
//!
//! `cargo test -p aluminium-apple-web` runs it on a Mac (outside a sandbox:
//! WebKit starts processes); `tests/simulator.sh` runs it in a simulator.

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn main() {}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn main() {
    // One test, which a filter that does not match its name skips, as in the
    // suites libtest runs.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        return println!("web_kit: test");
    }
    let mut filters = args.iter().filter(|a| !a.starts_with('-')).peekable();
    if filters.peek().is_some() && !filters.any(|f| "web_kit".contains(f.as_str())) {
        return println!("test result: ok. 0 passed; web_kit filtered out");
    }
    apple::run();
    println!("test result: ok. web_kit passed");
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple {
    use std::cell::{Cell, RefCell};
    use std::rc::{Rc, Weak};
    use std::time::{Duration, Instant};

    use aluminium_apple_web::{
        decide_navigation, new_window, post_message, reload, CommitOrigin, Host, WKWebView, WebView,
    };
    use aluminium_core::protocol::{Event, NavigationKind, NavigationRequest, WidgetId};
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_foundation::{
        NSDate, NSDefaultRunLoopMode, NSObject, NSObjectProtocol, NSRunLoop, NSString,
    };
    use objc2_web_kit::{
        WKNavigationAction, WKUIDelegate, WKWebViewConfiguration, WKWindowFeatures,
    };

    const ID: WidgetId = WidgetId(1);

    /// A backend with one widget, and the core's part of the policy.
    #[derive(Default)]
    struct OneView {
        web: RefCell<Option<WebView>>,
        allow: Cell<bool>,
        events: RefCell<Vec<Event>>,
        commits: RefCell<Vec<CommitOrigin>>,
        origins_seen: Cell<usize>,
        navigated: Cell<usize>,
        ended: Cell<u32>,
    }

    impl Host for OneView {
        fn with_web_view(&self, id: WidgetId, f: &mut dyn FnMut(&mut WebView)) {
            assert_eq!(id, ID);
            if let Some(web) = self.web.borrow_mut().as_mut() {
                f(web);
            }
        }

        fn dispatch(self: Rc<Self>, event: Event) {
            if let Event::NavigationRequested(request) = &event {
                let allow = self.allow.get();
                assert!(decide_navigation(&*self, ID, request.navigation, allow));
            }
            if matches!(event, Event::WebViewNavigated { .. }) {
                self.navigated.set(self.navigated.get() + 1);
                assert_eq!(self.navigated.get(), self.commits.borrow().len());
            }
            self.events.borrow_mut().push(event);
        }

        fn report_when_idle(self: Rc<Self>, event: Event) {
            self.events.borrow_mut().push(event);
        }

        fn page_committed(self: Rc<Self>, id: WidgetId, origin: CommitOrigin) {
            // Nothing is borrowed, and the core has not heard yet.
            assert!(id == ID && self.web.try_borrow_mut().is_ok());
            assert_eq!(self.navigated.get(), self.commits.borrow().len());
            self.commits.borrow_mut().push(origin);
        }

        fn process_ended(self: Rc<Self>, id: WidgetId) {
            assert!(id == ID && self.web.try_borrow_mut().is_ok());
            self.ended.set(self.ended.get() + 1);
        }
    }

    impl OneView {
        /// The first event `pick` takes, once there is one; it and those
        /// before it are gone then.
        fn next<T>(&self, what: &str, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                {
                    let mut events = self.events.borrow_mut();
                    let found = events
                        .iter()
                        .enumerate()
                        .find_map(|(i, e)| Some((i, pick(e)?)));
                    if let Some((i, found)) = found {
                        events.drain(..=i);
                        return found;
                    }
                }
                let seen = self.events.borrow();
                assert!(Instant::now() < deadline, "timed out: {what}: {seen:?}");
                drop(seen);
                // SAFETY: Foundation's immutable constant.
                let mode = unsafe { NSDefaultRunLoopMode };
                NSRunLoop::currentRunLoop()
                    .runMode_beforeDate(mode, &NSDate::dateWithTimeIntervalSinceNow(0.02));
            }
        }

        fn title(&self, want: &str) {
            self.next(want, |e| match e {
                Event::WebViewTitleChanged { title, .. } if title == want => Some(()),
                _ => None,
            });
        }

        fn arrived(&self, want: &str) {
            self.next(want, |e| match e {
                Event::WebViewNavigated { url, .. } if url.contains(want) => Some(()),
                _ => None,
            });
        }

        fn request(&self) -> NavigationRequest {
            self.next("a request", |e| match e {
                Event::NavigationRequested(request) => Some(request.clone()),
                _ => None,
            })
        }

        fn message(&self) -> String {
            self.next("a message", |e| match e {
                Event::WebViewMessage { message, .. } => Some(message.clone()),
                _ => None,
            })
        }

        fn with<T>(&self, f: impl FnOnce(&mut WebView) -> T) -> T {
            f(self.web.borrow_mut().as_mut().expect("the view"))
        }

        /// Who asked for the pages committed since the last call.
        fn origins(&self) -> Vec<CommitOrigin> {
            let new = self.commits.borrow()[self.origins_seen.get()..].to_vec();
            self.origins_seen.set(self.origins_seen.get() + new.len());
            new
        }

        /// End the process of the page, as a crash does.
        fn end_process(&self) {
            extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            const SIGKILL: i32 = 9;
            let view = self.with(|web| web.view.clone());
            // SAFETY: WebKit's own test hook, a getter returning a `pid_t`.
            let pid: i32 = unsafe { msg_send![&*view, _webProcessIdentifier] };
            assert!(pid > 0, "no content process");
            // SAFETY: a plain system call, for WebKit's process of this view.
            assert_eq!(unsafe { kill(pid, SIGKILL) }, 0);
        }

        fn script(&self, source: &str) {
            let view = self.with(|web| web.view.clone());
            // SAFETY: on the main thread, with no completion handler.
            unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str(source), None) };
        }
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements.
        #[unsafe(super = NSObject)]
        #[thread_kind = MainThreadOnly]
        #[name = "AluminiumAppleWebTestUiDelegate"]
        #[ivars = Weak<dyn Host>]
        struct Ui;

        // SAFETY: no requirements.
        unsafe impl NSObjectProtocol for Ui {}

        // SAFETY: the signature is the protocol's.
        unsafe impl WKUIDelegate for Ui {
            #[unsafe(method(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
            fn create_web_view(
                &self,
                _view: &WKWebView,
                _configuration: &WKWebViewConfiguration,
                action: &WKNavigationAction,
                _features: &WKWindowFeatures,
            ) -> *mut WKWebView {
                new_window(self.ivars(), ID, action);
                std::ptr::null_mut()
            }
        }
    );

    /// A page that answers each message, and says when it can.
    const PAGE: &str = "<!doctype html><title>NAME</title><p>NAME</p><script>\
        window.aluminium.onmessage = m => window.aluminium.postMessage('NAME got ' + m);\
        </script>";

    pub fn run() {
        let mtm = MainThreadMarker::new().expect("the main thread");
        let dir = std::env::temp_dir().join(format!("alu-apple-web-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let url = |name: &str| format!("file://{}/{name}.html", dir.display());
        for name in ["one", "two"] {
            std::fs::write(dir.join(format!("{name}.html")), PAGE.replace("NAME", name)).unwrap();
        }

        let host = Rc::new(OneView::default());
        let shared: Rc<dyn Host> = host.clone();
        let web = WebView::new(mtm, Rc::downgrade(&shared), ID, true, "test");
        let ui = Ui::alloc(mtm).set_ivars(Rc::downgrade(&shared));
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        let ui: Retained<Ui> = unsafe { msg_send![super(ui), init] };
        // SAFETY: on the main thread; `ui` outlives the view's use of it.
        unsafe { web.view.setUIDelegate(Some(ProtocolObject::from_ref(&*ui))) };
        host.web.replace(Some(web));

        // The app's own load is not asked about. A message sent before the
        // page is there waits for it, and the page answers.
        host.with(|web| web.load(&url("one")));
        assert!(post_message(&*host, ID, "hello".into()));
        assert_eq!(host.message(), "one got hello");
        assert_eq!(host.with(|web| web.received().to_vec()), ["hello"]);
        let asked = |e: &Event| matches!(e, Event::NavigationRequested(_));
        assert!(!host.events.borrow().iter().any(asked));

        // Half of a UTF-16 pair is replaced, and the text around it stays.
        host.script(r"document.title = 'title\ud800🌎'");
        host.title("title\u{fffd}🌎");
        host.script(r"aluminium.postMessage('post\udc00🌎')");
        assert_eq!(host.message(), "post\u{fffd}🌎");

        // The page's navigation is, and a refusal keeps the page.
        host.script("location.href = 'two.html'");
        let request = host.request();
        assert_eq!((request.url, request.new_window), (url("two"), false));
        assert_eq!(request.kind, NavigationKind::Other);
        assert_eq!(host.with(|web| web.navigations_refused()), 1);
        assert!(post_message(&*host, ID, "still".into()));
        assert_eq!(host.message(), "one got still");

        // Allowed, it loads. This document is not the one the app declared.
        assert_eq!(host.origins(), [CommitOrigin::App]);
        host.allow.set(true);
        host.script("location.href = 'two.html'");
        host.request();
        host.title("two");

        // An allowed new window loads in the same view, asked about once.
        host.script("window.open('one.html')");
        let request = host.request();
        assert_eq!((request.url, request.new_window), (url("one"), true));
        host.title("one");
        assert!(!host.events.borrow().iter().any(asked));

        assert_eq!(host.origins(), [CommitOrigin::Page; 2]);

        // A new address for the app's page, and that page again.
        host.with(|web| web.load(&url("two")));
        assert!(post_message(&*host, ID, "1".into()));
        assert_eq!(host.message(), "two got 1");
        assert!(reload(&shared, ID));
        assert!(post_message(&*host, ID, "2".into()));
        assert_eq!(host.message(), "two got 2");

        assert_eq!(host.origins(), [CommitOrigin::App; 2]);

        // A page whose process ends is loaded again.
        host.events.borrow_mut().clear();
        host.end_process();
        host.arrived("two");
        assert_eq!(
            (host.origins(), host.ended.get()),
            (vec![CommitOrigin::Restart], 1)
        );
        // The app's request on the way when that happens is still the app's.
        // The answer says that the restarted page has loaded.
        assert!(post_message(&*host, ID, "3".into()));
        assert_eq!(host.message(), "two got 3");
        host.with(|web| web.load(&url("one")));
        host.end_process();
        assert!(post_message(&*host, ID, "4".into()));
        assert_eq!(host.message(), "one got 4");
        assert_eq!(
            (host.origins(), host.ended.get()),
            (vec![CommitOrigin::App], 2)
        );

        // An address with characters that WebKit's URL must escape.
        host.with(|web| web.load("data:text/html,<title>a b</title>\"x\""));
        host.title("a b");

        // A page that is not there.
        host.with(|web| web.load(&url("missing")));
        let failed = host.next("the failure", |e| match e {
            Event::WebViewLoadFailed(failure) => Some(failure.clone()),
            _ => None,
        });
        assert_eq!((failed.id, failed.url), (ID, url("missing")));
        assert_eq!(host.with(|web| web.failures_reported()), 1);

        let mut web = host.web.take().unwrap();
        web.destroy();
        assert!(!post_message(&*host, ID, "gone".into()));
        assert!(!decide_navigation(&*host, ID, 1, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

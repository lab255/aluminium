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
        decide_navigation, new_web_view, new_window, post_message, reload, when_answered,
        CommitOrigin, Host, ScriptDialog, WKWebView, WebView,
    };
    use aluminium_core::protocol::{
        Event, NavigationKind, NavigationRequest, WidgetId, DEFAULT_WEB_VIEW_RESTARTS,
    };
    use block2::DynBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, ProtocolObject};
    use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_foundation::{
        NSDate, NSDefaultRunLoopMode, NSObject, NSObjectProtocol, NSRunLoop, NSString, NSURL,
    };
    use objc2_web_kit::{
        WKFrameInfo, WKNavigationAction, WKUIDelegate, WKWebViewConfiguration, WKWindowFeatures,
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
        #[track_caller]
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

        /// Turn the run loop for `seconds`.
        fn turn(&self, seconds: f64) {
            let end = Instant::now() + Duration::from_secs_f64(seconds);
            while Instant::now() < end {
                // SAFETY: Foundation's immutable constant.
                let mode = unsafe { NSDefaultRunLoopMode };
                NSRunLoop::currentRunLoop()
                    .runMode_beforeDate(mode, &NSDate::dateWithTimeIntervalSinceNow(0.02));
            }
        }

        #[track_caller]
        fn title(&self, want: &str) {
            self.next(want, |e| match e {
                Event::WebViewTitleChanged { title, .. } if title == want => Some(()),
                _ => None,
            });
        }

        #[track_caller]
        fn arrived(&self, want: &str) {
            self.next(want, |e| match e {
                Event::WebViewNavigated { url, .. } if url.contains(want) => Some(()),
                _ => None,
            });
        }

        #[track_caller]
        fn request(&self) -> NavigationRequest {
            self.next("a request", |e| match e {
                Event::NavigationRequested(request) => Some(request.clone()),
                _ => None,
            })
        }

        #[track_caller]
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

            /// The user says OK to every dialog that is shown.
            #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
            fn confirm(
                &self,
                _view: &WKWebView,
                message: &NSString,
                frame: &WKFrameInfo,
                reply: &DynBlock<dyn Fn(Bool)>,
            ) {
                let dialog = ScriptDialog::confirm(self.ivars(), ID, frame, message, reply);
                if dialog.admit() {
                    dialog.answer(true, None);
                }
            }
        }
    );

    /// A page that answers each message, and says when it can.
    const PAGE: &str = "<!doctype html><title>NAME</title><p>NAME</p><script>\
        window.aluminium.onmessage = m => window.aluminium.postMessage('NAME got ' + m);\
        </script>";

    /// The page can open dialogs and gets the app's messages.
    #[track_caller]
    fn at_work(host: &Rc<OneView>, text: &str) {
        assert!(post_message(&**host, ID, text.into()));
        assert_eq!(host.message(), format!("one got {text}"));
        // In a turn of its own, as a page's would be.
        host.script("setTimeout(() => aluminium.postMessage('said ' + confirm('Now?')), 0)");
        assert_eq!(host.message(), "said true");
    }

    /// The app asks for a page, and then for a part of the one shown before
    /// the other has come. WebKit stops the first load and reports nothing.
    /// The page is once a file and once of the slow one's site.
    fn loads_that_come_to_nothing(host: &Rc<OneView>, file: &str) {
        // Has `/one`, and answers for the rest once `answer` is set, with a
        // page that must not be seen.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let slow = format!("http://{}/", server.local_addr().unwrap());
        let answer = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let go = answer.clone();
        std::thread::spawn(move || {
            for mut stream in server.incoming().flatten() {
                let go = go.clone();
                std::thread::spawn(move || {
                    use std::io::{Read, Write};
                    let mut request = [0; 4096];
                    let read = stream.read(&mut request).unwrap_or(0);
                    let one = request[..read].starts_with(b"GET /one");
                    while !one && !go.load(std::sync::atomic::Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    let page = PAGE.replace("NAME", if one { "one" } else { "slow" });
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
                         Connection: close\r\n\r\n{page}"
                    );
                });
            }
        });
        for home in [file, &format!("{slow}one")] {
            replaced_by_a_fragment(host, home, &slow);
        }

        // The page took another address, and then went elsewhere. Its first
        // address with a fragment is a new load, not a part of the page.
        let one = format!("{slow}one");
        host.with(|web| web.load(&one));
        at_work(host, "before it moved");
        host.events.borrow_mut().clear();
        host.origins();
        host.script("history.pushState(0, '', '/other'); location.href = '/slow'");
        host.request();
        host.turn(0.2);
        host.with(|web| web.load(&format!("{one}#part")));
        at_work(host, "a new load");
        assert_eq!(host.origins(), [CommitOrigin::App]);
        // And the address it took, with a fragment, is a part of it.
        host.script("history.pushState(0, '', '/other')");
        at_work(host, "moved");
        host.with(|web| web.load(&format!("{slow}other#part")));
        at_work(host, "a part of it");
        assert_eq!(host.origins(), []);

        // None of the pages replaced comes after all.
        answer.store(true, std::sync::atomic::Ordering::SeqCst);
        host.turn(0.5);
        at_work(host, "at the end");
    }

    fn replaced_by_a_fragment(host: &Rc<OneView>, home: &str, slow: &str) {
        let shared: Rc<dyn Host> = host.clone();
        host.with(|web| web.load(home));
        at_work(host, "home");

        // On its way already, and in the same batch.
        for (i, wait) in [0.5, 0.0].into_iter().enumerate() {
            host.with(|web| web.load(slow));
            host.turn(wait);
            host.with(|web| web.load(&format!("{home}#slow{i}")));
            at_work(host, "after a slow page");
        }

        assert!(reload(&shared, ID));
        host.with(|web| web.load(&format!("{home}#reloaded")));
        at_work(host, "after a reload");

        // While the load is on its way, no dialog.
        host.with(|web| web.load(slow));
        host.turn(0.2);
        host.script("setTimeout(() => aluminium.postMessage('said ' + confirm('Now?')), 0)");
        assert_eq!(host.message(), "said false");
        host.with(|web| web.load(&format!("{home}#again")));
        at_work(host, "again");

        // A script is not a page: refused as an address, never run.
        for script in ["javascript:document.title='ran'", " JAVA\nSCRIPT:void 0"] {
            host.with(|web| web.load(script));
            let failed = host.next("the refusal", |e| match e {
                Event::WebViewLoadFailed(failure) => Some(failure.clone()),
                _ => None,
            });
            assert_eq!((&*failed.url, &*failed.detail), (script, "not a URL"));
            host.script("setTimeout(() => aluminium.postMessage('said ' + confirm('Now?')), 0)");
            assert_eq!(host.message(), "said true");
        }
        host.with(|web| web.load(&format!("{home}#after")));
        at_work(host, "after a script");
        let titles =
            |e: &Event| matches!(e, Event::WebViewTitleChanged { title, .. } if title == "ran");
        assert!(!host.events.borrow().iter().any(titles));
    }

    /// What waits for one page is not for the page the app asks for next,
    /// unless that is of the same site.
    fn a_new_address_drops_what_waits(host: &Rc<OneView>, one: &str, two: &str) {
        // Has `/one` and the first half of `/part`, and no answer for others.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut stream in server.incoming().flatten() {
                // Of its own: a connection can come long before its request.
                std::thread::spawn(move || {
                    use std::io::{Read, Write};
                    let mut request = [0; 4096];
                    let read = stream.read(&mut request).unwrap_or(0);
                    let whole = request[..read].starts_with(b"GET /one");
                    if whole || request[..read].starts_with(b"GET /part") {
                        let page = PAGE.replace("NAME", if whole { "site" } else { "part" });
                        let length = page.len() + if whole { 0 } else { 100 };
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
                             Connection: close\r\nContent-Length: {length}\r\n\r\n{page}"
                        );
                    }
                    // Until the browser lets go of it.
                    while stream.read(&mut request).is_ok_and(|read| read > 0) {}
                });
            }
        });
        let slow = format!("{site}/slow");
        let part = format!("{site}/part");
        let same = format!("{site}/one");
        let fragment = format!("{one}#next");

        /// What becomes of the first page before the app asks for the next.
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Then {
            JustAsked,
            OnItsWay,
            Committed,
            ProcessEnded,
        }
        use Then::*;
        let mut results = Vec::new();
        let mut wanted = Vec::new();
        for (first, then, next, name, kept) in [
            (&*slow, JustAsked, two, "two", false),
            (&slow, OnItsWay, two, "two", false),
            (&part, Committed, two, "two", false),
            (&part, ProcessEnded, two, "two", false),
            // The page shown, which ends the load without a new document.
            (&slow, OnItsWay, &fragment, "one", false),
            (&slow, OnItsWay, &same, "site", true),
            (&part, ProcessEnded, &same, "site", true),
        ] {
            host.with(|web| web.load(one));
            at_work(host, "before");
            host.events.borrow_mut().clear();
            host.with(|web| web.load(first));
            match then {
                JustAsked => {}
                OnItsWay => host.turn(0.3),
                Committed | ProcessEnded => host.arrived("/part"),
            }
            assert!(post_message(&**host, ID, "for the first".into()));
            if then == ProcessEnded {
                host.end_process();
                // Loaded again, with the message still waiting.
                host.arrived("/part");
            }
            host.with(|web| web.load(next));
            for text in ["for the next", "end"] {
                assert!(post_message(&**host, ID, text.into()));
            }
            let mut got = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while got.last() != Some(&format!("{name} got end")) && Instant::now() < deadline {
                host.turn(0.02);
                got.extend(host.events.borrow_mut().drain(..).filter_map(|e| match e {
                    Event::WebViewMessage { message, .. } => Some(message),
                    _ => None,
                }));
            }
            results.push((first, then, next, got));
            let texts = ["for the first", "for the next", "end"];
            let texts = texts[usize::from(!kept)..].iter();
            let texts = texts.map(|t| format!("{name} got {t}")).collect();
            wanted.push((first, then, next, texts));
        }
        assert_eq!(results, wanted);
    }

    /// WebKit can say that nothing loads before a load of the app's has
    /// begun. That is not its end: the page is still the app's, and gets
    /// its messages.
    fn loads_that_begin_late(host: &Rc<OneView>, one: &str, two: &str) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // Accepted by the system, never answered.
        let slow = format!("http://{}/", server.local_addr().unwrap());
        for first in [None, Some(one), Some(&*slow)] {
            for _ in 0..5 {
                host.with(|web| web.load(one));
                at_work(host, "before");
                host.origins();
                if let Some(first) = first {
                    host.with(|web| web.load(first));
                }
                host.with(|web| web.load(two));
                assert!(post_message(&**host, ID, "late".into()));
                assert_eq!(host.message(), "two got late", "after {first:?}");
                assert_eq!(host.origins().last(), Some(&CommitOrigin::App));
            }
        }

        // The same with the main thread busy for longer than a load may
        // take to begin, from the moment WebKit says that nothing loads.
        let pass = || {
            // SAFETY: Foundation's immutable constant.
            let mode = unsafe { NSDefaultRunLoopMode };
            let now = NSDate::dateWithTimeIntervalSinceNow(0.0);
            NSRunLoop::currentRunLoop().runMode_beforeDate(mode, &now);
        };
        for passes in [0, 1, 1, 1, 2, 2, 3] {
            host.with(|web| web.load(one));
            at_work(host, "before");
            host.origins();
            host.with(|web| web.load(&slow));
            host.with(|web| web.load(two));
            assert!(post_message(&**host, ID, "late".into()));
            let view = host.with(|web| web.view.clone());
            let deadline = Instant::now() + Duration::from_secs(1);
            // SAFETY: a plain property read on the main thread.
            while unsafe { view.isLoading() } && Instant::now() < deadline {
                pass();
            }
            (0..passes).for_each(|_| pass());
            std::thread::sleep(Duration::from_millis(1200));
            assert_eq!(host.message(), "two got late", "busy after {passes}");
            assert_eq!(host.origins(), [CommitOrigin::App]);
        }

        // And where the page shown is busy again once it has heard of the
        // load, for longer than all the looks take: WebKit says that nothing
        // loads, and begins the load when the page is free.
        for first in [None, Some(&*slow)] {
            host.with(|web| web.load(one));
            at_work(host, "before");
            host.origins();
            host.script(
                "function busy(ms) { const t = Date.now(); while (Date.now() - t < ms); }
                aluminium.postMessage('busy'); busy(300);",
            );
            assert_eq!(host.message(), "busy");
            if let Some(first) = first {
                host.with(|web| web.load(first));
            }
            host.with(|web| web.load(two));
            host.script("setTimeout(busy, 0, 4000)");
            assert!(post_message(&**host, ID, "late".into()));
            assert_eq!(host.message(), "two got late", "busy page, after {first:?}");
            assert_eq!(host.origins().last(), Some(&CommitOrigin::App));
        }

        // Where the page goes to a fragment of itself just then, WebKit may
        // drop the app's load without a word. That holds up nothing: the
        // page shown is the app's again when the app says so.
        for before in [true, false] {
            host.with(|web| web.load(one));
            at_work(host, "before");
            if before {
                host.script("location.hash = 'page'");
            }
            host.with(|web| web.load(&format!("{one}?next")));
            if !before {
                host.script("location.hash = 'page'");
            }
            at_work(host, "whichever page won");
        }
        host.events.borrow_mut().clear();
    }

    /// Load `two` over `one`, which is busy: the look whether that load
    /// begins gets no answer for `busy` milliseconds.
    fn look_at_a_busy_page(host: &Rc<OneView>, one: &str, two: &str, busy: u32) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let slow = format!("http://{}/", server.local_addr().unwrap());
        host.with(|web| web.load(one));
        at_work(host, "before");
        host.script(
            "function busy(ms) { const t = Date.now(); while (Date.now() - t < ms); }
            aluminium.postMessage('busy'); busy(300);",
        );
        assert_eq!(host.message(), "busy");
        host.events.borrow_mut().clear();
        host.origins();
        let looks = host.with(|web| web.looks());
        host.with(|web| web.load(&slow));
        host.with(|web| web.load(two));
        host.script(&format!("setTimeout(busy, 0, {busy})"));
        assert!(post_message(&**host, ID, "late".into()));
        // Longer than ten looks at a page that answers would take.
        let deadline = Instant::now() + Duration::from_secs(5);
        while host.with(|web| web.looks()) == looks {
            assert!(Instant::now() < deadline, "no look");
            host.turn(0.01);
        }
        // However often WebKit says so meanwhile, it stays the only one.
        let (view, key) = (
            host.with(|web| web.view.clone()),
            NSString::from_str("loading"),
        );
        for _ in 0..5 {
            // SAFETY: `NSObject`'s methods for announcing a change.
            let _: () = unsafe { msg_send![&*view, willChangeValueForKey: &*key] };
            // SAFETY: as above.
            let _: () = unsafe { msg_send![&*view, didChangeValueForKey: &*key] };
            host.turn(0.05);
        }
        host.turn(1.25);
        assert_eq!(host.with(|web| web.looks()), looks + 1, "still open");
        assert_eq!(host.origins(), []);
    }

    /// The page's process ends while a look waits for it: the message is
    /// the new page's, once.
    fn a_process_that_ends_during_a_look(host: &Rc<OneView>, one: &str, two: &str) {
        look_at_a_busy_page(host, one, two, 20000);
        let ended = host.ended.get();
        host.end_process();
        assert_eq!(host.message(), "two got late");
        host.turn(1.5);
        let again = |e: &Event| matches!(e, Event::WebViewMessage { .. });
        assert!(!host.events.borrow().iter().any(again));
        assert_eq!(
            (host.ended.get(), host.origins()),
            (ended + 1, vec![CommitOrigin::App])
        );
    }

    /// The view goes away while a look waits for its page. The answer comes
    /// all the same, and finds nothing to do.
    fn a_view_that_goes_during_a_look(host: &Rc<OneView>, one: &str, two: &str) {
        look_at_a_busy_page(host, one, two, 3000);
        host.events.borrow_mut().clear();
        let mut web = host.web.take().unwrap();
        let view = web.view.clone();
        web.destroy();
        drop(web);
        // Answered after the look, which was asked first.
        let answered = Rc::new(Cell::new(false));
        let now = answered.clone();
        when_answered(&view, move || now.set(true));
        host.turn(0.1);
        assert!(!answered.get(), "the look is still open");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !answered.get() {
            assert!(Instant::now() < deadline, "no answer");
            host.turn(0.02);
        }
        host.turn(0.5);
        assert!(host.events.borrow().is_empty() && host.origins().is_empty());
    }

    /// A look does not make a page one the user has been active in. In a
    /// view with nothing else of ours, because the binding, a script, does.
    fn a_look_is_no_user(mtm: MainThreadMarker, host: &OneView, dir: &std::path::Path) {
        // Says so at each change of fragment, and then goes to one itself.
        // (Its timers would hardly run: the view is in no window.)
        let page = "<!doctype html><title>?</title><script>
            const say = () => {
                const user = navigator.userActivation;
                document.title = location.hash + ' ' + (user.hasBeenActive || user.isActive);
            };
            say();
            onhashchange = () => {
                if (location.hash.startsWith('#own')) return;
                say();
                location.hash = 'own' + location.hash.slice(1);
            };
            </script>";
        std::fs::write(dir.join("watch.html"), page).unwrap();
        let address = format!("file://{}/watch.html", dir.display());
        // SAFETY: a plain call on the main thread.
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        let view = new_web_view(mtm, &configuration);
        let active = |step: usize| {
            let url = NSURL::URLWithString(&NSString::from_str(&format!("{address}#{step}")));
            let url = url.unwrap();
            // SAFETY: plain calls on the main thread.
            unsafe { view.loadFileURL_allowingReadAccessToURL(&url, &url) };
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                // SAFETY: as above.
                let title = unsafe { view.title() }.map(|t| t.to_string());
                let title = title.unwrap_or_default();
                if let Some(active) = title.strip_prefix(&format!("#{step} ")) {
                    return active == "true";
                }
                assert!(Instant::now() < deadline, "step {step}: {title:?}");
                host.turn(0.01);
            }
        };
        assert!(!active(0), "before a look");
        for step in 1..=10 {
            let answered = Rc::new(Cell::new(false));
            let now = answered.clone();
            when_answered(&view, move || now.set(true));
            assert!(!answered.get(), "the page was not asked");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !answered.get() {
                assert!(Instant::now() < deadline, "no answer");
                host.turn(0.005);
            }
            assert!(!active(step), "a look made the page active");
        }
        // The page would have seen it: a script does.
        // SAFETY: as above.
        unsafe { view.evaluateJavaScript_completionHandler(&NSString::from_str("0"), None) };
        assert!(active(11), "a script no longer counts");
    }

    /// A page whose process ended is gone: its address with a fragment is a
    /// new load, which is the app's, and not a part of it.
    fn a_fragment_of_a_page_that_is_gone(host: &Rc<OneView>, one: &str) {
        for (i, restarts) in [1, 0, 1, 0].into_iter().enumerate() {
            host.with(|web| web.load(one));
            at_work(host, "before");
            host.with(|web| web.set_max_restarts(restarts));
            let ended = host.ended.get();
            host.end_process();
            let deadline = Instant::now() + Duration::from_secs(10);
            while host.ended.get() == ended {
                assert!(Instant::now() < deadline, "the process did not end");
                host.turn(0.0001);
            }
            host.origins();
            host.with(|web| web.load(&format!("{one}#gone{i}")));
            at_work(host, "in the new one");
            assert_eq!(host.origins(), [CommitOrigin::App], "restarts: {restarts}");
            // And now it is one again.
            host.with(|web| web.load(&format!("{one}#part{i}")));
            at_work(host, "in a part of it");
            assert_eq!(host.origins(), []);
        }
        host.with(|web| web.set_max_restarts(DEFAULT_WEB_VIEW_RESTARTS));
        host.events.borrow_mut().clear();
    }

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

        loads_that_come_to_nothing(&host, &url("one"));
        a_new_address_drops_what_waits(&host, &url("one"), &url("two"));
        loads_that_begin_late(&host, &url("one"), &url("two"));
        a_fragment_of_a_page_that_is_gone(&host, &url("one"));
        a_process_that_ends_during_a_look(&host, &url("one"), &url("two"));
        a_look_is_no_user(mtm, &host, &dir);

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
        // Two of them are the ends of a process that stayed ended.
        assert_eq!(host.with(|web| web.failures_reported()), 7);

        a_view_that_goes_during_a_look(&host, &url("one"), &url("two"));
        assert!(!post_message(&*host, ID, "gone".into()));
        assert!(!decide_navigation(&*host, ID, 1, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

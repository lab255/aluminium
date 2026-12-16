//! Native tests for phase 5b-5's web view failures on WebView2
//! (`web_view.rs`): a load that fails is reported once with its reason, a
//! stopped one is not, a page whose browser ends is loaded again as often
//! as `max_restarts` says and then reported, and a reload brings it back.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WebViewFailure, WebViewFailureReason, WidgetId, WidgetKind};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start};
use super::tests_web_view::{end_browser, file_url, pages, runtime, WAIT};

type Failures = Rc<RefCell<Vec<WebViewFailure>>>;
type Action = Rc<RefCell<Option<Box<dyn FnMut()>>>>;

struct Web {
    driver: Win32TestDriver,
    id: WidgetId,
    url: Signal<String>,
    handle: WebViewHandle,
    failures: Failures,
    action: Action,
    dir: std::path::PathBuf,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A web view showing `a.html`, restarting at most `restarts` times
/// (`None`: the default), whose links the app refuses when `refuse`.
fn open(restarts: Option<u32>, refuse: bool) -> Web {
    let dir = pages();
    let url = signal(file_url(&dir, "a.html"));
    let failures = Failures::default();
    let handle = WebViewHandle::new();
    let action = Action::default();
    let (f, h, a) = (failures.clone(), handle.clone(), action.clone());
    let app = App::new().window(
        Window::new("Web", move || {
            let (f, a) = (f.clone(), a.clone());
            let mut web = WebView::new(move || url.get())
                .handle(&h)
                .on_load_failed(move |failure| f.borrow_mut().push(failure));
            if let Some(n) = restarts {
                web = web.max_restarts(n);
            }
            if refuse {
                web = web.on_navigation(|_| false);
            }
            Column::new()
                .child(Button::new("Run").on_click(move || {
                    if let Some(f) = a.borrow_mut().as_mut() {
                        f();
                    }
                }))
                .child(web.height(240.0))
                .into()
        })
        .size(480.0, 360.0),
    );
    let mut driver = start(app);
    let id = nth(&driver, WidgetKind::WebView, 0);
    assert_eq!(driver.wait_for_web_page(id, WAIT), Ok(()));
    let mut web = Web {
        driver,
        id,
        url,
        handle,
        failures,
        action,
        dir,
    };
    web.wait_at("a.html");
    web
}

impl Web {
    fn wait_at(&mut self, name: &str) {
        let id = self.id;
        let at = self.driver.pump_until(WAIT, |d| {
            d.web_view_idle(id) && d.web_view_url(id).is_some_and(|u| u.ends_with(name))
        });
        assert!(at, "not at {name}: {:?}", self.driver.web_view_url(id));
    }

    /// Run `f` from a click on "Run", as an app's handler.
    fn run(&mut self, f: impl FnMut() + 'static) {
        *self.action.borrow_mut() = Some(Box::new(f));
        let button = nth(&self.driver, WidgetKind::Button, 0);
        self.driver.perform(button, NativeAction::Click);
        self.driver.pump(std::time::Duration::from_millis(50));
    }

    fn go(&mut self, to: String) {
        let url = self.url;
        self.run(move || url.set(to.clone()));
    }

    fn reload(&mut self) {
        let handle = self.handle.clone();
        self.run(move || assert!(handle.reload()));
    }

    /// Wait for `n` failures in all.
    fn failures(&mut self, n: usize) -> Vec<WebViewFailure> {
        let failures = self.failures.clone();
        self.driver
            .pump_until(WAIT, |_| failures.borrow().len() >= n);
        self.failures.borrow().clone()
    }
}

#[test]
fn a_load_that_fails_is_reported_once_with_its_reason() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut web = open(None, false);
    // Nothing listens on a port just let go. (Not a well-known one:
    // Chromium refuses restricted ports, such as the discard port, as
    // unsafe before trying them.)
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("its address").port();
        format!("http://127.0.0.1:{port}/")
    };
    web.go(closed.clone());
    let got = web.failures(1);
    assert_eq!(got.len(), 1, "{got:?}");
    // WebView2 names some refusals `UNKNOWN` (status 0), which is
    // `Other`: it is reported either way.
    assert!(
        matches!(
            got[0].reason,
            WebViewFailureReason::Unreachable | WebViewFailureReason::Other
        ),
        "{got:?}"
    );
    assert_eq!(got[0].url, closed);
    // `.invalid` never resolves (RFC 2606).
    web.go("https://aluminium.invalid/".into());
    let got = web.failures(2);
    assert!(
        matches!(
            got[1].reason,
            WebViewFailureReason::HostNotFound | WebViewFailureReason::Unreachable
        ),
        "{got:?}"
    );
    let missing = file_url(&web.dir, "missing.html");
    web.go(missing.clone());
    let got = web.failures(3);
    assert_eq!(got[2].reason, WebViewFailureReason::Other, "{got:?}");
    // A page that loads is no failure.
    web.go(file_url(&web.dir, "b.html"));
    web.wait_at("b.html");
    web.driver.pump(std::time::Duration::from_millis(500));
    assert_eq!(web.failures.borrow().len(), 3);
}

/// A reload after a failure loads the address that failed.
#[test]
fn a_reload_after_a_failure_tries_the_address_again() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut web = open(None, false);
    let late = file_url(&web.dir, "late.html");
    web.go(late);
    assert_eq!(web.failures(1).len(), 1);
    std::fs::write(
        web.dir.join("late.html"),
        "<!doctype html><title>late</title>",
    )
    .unwrap();
    web.reload();
    web.wait_at("late.html");
}

/// A navigation the app refuses was stopped, not failed.
#[test]
fn a_refused_navigation_is_no_failure() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut web = open(None, true);
    let id = web.id;
    let _ = web
        .driver
        .evaluate_js(id, "location.href = 'b.html'; 1", WAIT);
    web.driver.pump(std::time::Duration::from_secs(2));
    assert!(
        web.failures.borrow().is_empty(),
        "{:?}",
        web.failures.borrow()
    );
    assert!(web
        .driver
        .web_view_url(id)
        .is_some_and(|u| u.ends_with("a.html")));
}

/// The browser that shows the page ends: the page comes back as often in a
/// row as the app allows, then the view reports `ProcessEnded`, and a
/// reload brings the page back with a new allowance.
#[test]
fn a_page_whose_browser_ends_is_loaded_again_as_often_as_the_app_says() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    for allowed in [0u32, 1] {
        let mut web = open(Some(allowed), false);
        let id = web.id;
        for _ in 0..allowed {
            let before = super::web_view::restarts(&web.driver.session().shared, id);
            assert!(end_browser() > 0, "no browser process");
            let again = web.driver.pump_until(WAIT, |d| {
                super::web_view::restarts(&d.session().shared, id) > before
            });
            assert!(again, "allowed {allowed}: not started again");
            web.wait_at("a.html");
            assert!(web.failures.borrow().is_empty(), "allowed {allowed}");
        }
        assert!(end_browser() > 0, "no browser process");
        let got = web.failures(1);
        assert_eq!(got.len(), 1, "allowed {allowed}: {got:?}");
        assert_eq!(got[0].reason, WebViewFailureReason::ProcessEnded);
        assert!(got[0].url.ends_with("a.html"), "{got:?}");
        web.reload();
        assert_eq!(web.driver.wait_for_web_page(id, WAIT), Ok(()));
        web.wait_at("a.html");
        assert_eq!(web.failures.borrow().len(), 1, "allowed {allowed}");
    }
}

/// A reload and an automatic restart (of the page's process and of the
/// browser) are the app's and the toolkit's own loads: a policy that
/// refuses everything is never asked about them, and each loads the page.
#[test]
fn a_reload_and_a_restart_are_never_put_to_the_apps_policy() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut web = open(Some(3), true);
    let id = web.id;
    let refused = |w: &Web| w.driver.web_view_navigations_refused(id);
    web.reload();
    assert_eq!(web.driver.wait_for_web_page(id, WAIT), Ok(()));
    web.wait_at("a.html");
    assert_eq!(refused(&web), 0, "the reload was put to the policy");

    let before = super::web_view::restarts(&web.driver.session().shared, id);
    assert!(
        super::web_view::crash_page(&web.driver.session().shared, id),
        "Page.crash"
    );
    let again = web.driver.pump_until(WAIT, |d| {
        super::web_view::restarts(&d.session().shared, id) > before
    });
    assert!(again, "the page's process did not end");
    web.wait_at("a.html");
    assert_eq!(refused(&web), 0, "the page's restart was put to the policy");

    let before = super::web_view::restarts(&web.driver.session().shared, id);
    assert!(end_browser() > 0, "no browser process");
    let again = web.driver.pump_until(WAIT, |d| {
        super::web_view::restarts(&d.session().shared, id) > before
    });
    assert!(again, "not started again");
    assert_eq!(web.driver.wait_for_web_page(id, WAIT), Ok(()));
    web.wait_at("a.html");
    assert_eq!(
        refused(&web),
        0,
        "the browser's restart was put to the policy"
    );
    assert!(
        web.failures.borrow().is_empty(),
        "{:?}",
        web.failures.borrow()
    );
}

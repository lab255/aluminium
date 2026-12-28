//! Native tests for web views on WebView2 (`web_view.rs`): the `Url` prop,
//! the navigation policy decided through the core, new windows denied
//! unless allowed (and then loaded in place), title changes, messages both
//! ways, and keyboard focus in the page.
//!
//! Pages are local files or loopback HTTP responses.
//! Links are clicked with real mouse input at the link's position. Where
//! the WebView2 runtime is absent the tests check that the capability is
//! off and stop, except on CI, where the runtime is expected (the hosted
//! Windows images carry it).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Mutation, NavigationKind, NavigationRequest, Prop, WidgetId, WidgetKind,
};

use super::driver::Win32TestDriver;
use super::tests::{native, nth, serial, start};

/// The backend's own worst case for a page (every start missing its
/// deadlines, then the load): a wait this long ends because the page
/// loaded or the view gave up and said why.
pub(super) const WAIT: Duration = Win32TestDriver::WEB_PAGE_WAIT;

/// Whether the tests can run: the runtime is installed. Without it the
/// capability must be off, and on CI its absence is a failure.
pub(super) fn runtime() -> bool {
    let available = super::web_view::runtime_available();
    if !available {
        assert!(
            std::env::var_os("CI").is_none(),
            "the WebView2 runtime is missing on CI"
        );
        assert!(!super::capabilities().web_view, "no runtime, no web views");
        eprintln!("skipped: no WebView2 runtime");
    }
    available
}

/// A page with a same-window link, a `target="_blank"` link, a field, and
/// a script answering messages with `"<name>:<message>"`.
fn page(name: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{name}</title>
<style>body {{ margin: 0; font: 16px sans-serif; }} a {{ display: block; padding: 8px; }}</style>
</head><body>
<a id="same" href="b.html">to b</a>
<a id="blank" href="b.html" target="_blank">b in a new window</a>
<input id="field" style="margin: 8px">
<script>
  window.clicks = 0;
  document.addEventListener("click", function () {{ window.clicks += 1; }});
  window.aluminium.onmessage = function (m) {{ window.aluminium.postMessage("{name}:" + m); }};
</script>
</body></html>"#
    )
}

/// A directory of pages, which goes with this: also when the test fails, before
/// or after the page has loaded.
pub(super) struct Pages(PathBuf);

impl std::ops::Deref for Pages {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh directory holding `a.html`, `b.html` and `c.html`.
pub(super) fn pages() -> Pages {
    let dir = std::env::temp_dir().join(format!(
        "aluminium-web-view-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let dir = Pages(dir);
    std::fs::create_dir_all(&*dir).expect("temp dir");
    for name in ["a", "b", "c"] {
        std::fs::write(dir.join(format!("{name}.html")), page(name)).expect("page");
    }
    std::fs::write(
        dir.join("untitled.html"),
        "<!doctype html><html><body>No title</body></html>",
    )
    .expect("page");
    dir
}

pub(super) fn file_url(dir: &Path, name: &str) -> String {
    let path = dir.join(name).display().to_string().replace('\\', "/");
    format!("file:///{path}")
}

/// WebView2's JSON for a script's string result, as the string.
fn unquote(json: &str) -> String {
    let Some(inner) = json.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return json.to_string();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

type Action = Rc<RefCell<Option<Box<dyn FnMut()>>>>;
type Policy = Rc<dyn Fn(&NavigationRequest) -> bool>;

#[derive(Default)]
struct Seen {
    requests: RefCell<Vec<(String, NavigationKind, bool)>>,
    navigated: RefCell<Vec<String>>,
    titles: RefCell<Vec<String>>,
    messages: RefCell<Vec<String>>,
}

struct Page {
    driver: Win32TestDriver,
    action: Action,
    seen: Rc<Seen>,
    url: Signal<String>,
    handle: WebViewHandle,
    id: WidgetId,
    dir: Pages,
}

/// A window with a "Run" button and a web view showing `a.html`, with
/// `policy` as its navigation handler (`None`: no handler at all, the
/// default policy).
fn open(policy: Option<Policy>) -> Page {
    let dir = pages();
    let url = signal(file_url(&dir, "a.html"));
    let action: Action = Rc::default();
    let seen = Rc::new(Seen::default());
    let handle = WebViewHandle::new();
    let (a, s, h) = (action.clone(), seen.clone(), handle.clone());
    let app = App::new().window(
        Window::new("Web", move || {
            let a = a.clone();
            let (s1, s2, s3, s4) = (s.clone(), s.clone(), s.clone(), s.clone());
            let mut web = WebView::new(move || url.get())
                .handle(&h)
                .on_navigated(move |u| s2.navigated.borrow_mut().push(u))
                .on_title_changed(move |t| s3.titles.borrow_mut().push(t))
                .on_message(move |m| s4.messages.borrow_mut().push(m));
            if let Some(policy) = policy.clone() {
                web = web.on_navigation(move |r| {
                    s1.requests
                        .borrow_mut()
                        .push((r.url.clone(), r.kind, r.new_window));
                    policy(r)
                });
            }
            Column::new()
                .child(Button::new("Run").on_click(move || {
                    if let Some(f) = a.borrow_mut().as_mut() {
                        f();
                    }
                }))
                .child(web)
                .into()
        })
        .size(480.0, 360.0),
    );
    let driver = start(app);
    let id = nth(&driver, WidgetKind::WebView, 0);
    let mut page = Page {
        driver,
        action,
        seen,
        url,
        handle,
        id,
        dir,
    };
    page.wait_loaded("a.html");
    page
}

impl Page {
    fn js(&mut self, script: &str) -> String {
        let json = self
            .driver
            .evaluate_js(self.id, script, WAIT)
            .unwrap_or_else(|e| panic!("{script}: {e}"));
        unquote(&json)
    }

    /// Wait until the page at `name` has loaded, its script has run, and
    /// the app has heard of it.
    fn wait_loaded(&mut self, name: &str) {
        let id = self.id;
        let loaded = self.driver.pump_until(WAIT, |d| {
            d.web_view_idle(id) && d.web_view_url(id).is_some_and(|u| u.ends_with(name))
        });
        assert!(
            loaded,
            "{name} did not load: {:?}",
            self.driver.web_view_url(id)
        );
        let mut ready = self.js("document.readyState");
        for _ in 0..100 {
            if ready == "complete" {
                break;
            }
            self.driver.pump(Duration::from_millis(50));
            ready = self.js("document.readyState");
        }
        assert_eq!(ready, "complete");
        let seen = self.seen.clone();
        let navigated = self.driver.pump_until(WAIT, |_| {
            seen.navigated.borrow().iter().any(|u| u.ends_with(name))
        });
        assert!(navigated, "no WebViewNavigated for {name}");
    }

    fn run(&mut self, f: impl FnMut() + 'static) {
        *self.action.borrow_mut() = Some(Box::new(f));
        let button = nth(&self.driver, WidgetKind::Button, 0);
        self.driver.perform(button, NativeAction::Click);
        self.driver.pump(Duration::from_millis(50));
    }

    /// Click `#element` (again, as a user would) until `done` holds.
    fn click_until(&mut self, element: &str, mut done: impl FnMut(&mut Self) -> bool) {
        for _ in 0..4 {
            self.driver
                .web_click(self.id, element)
                .unwrap_or_else(|e| panic!("click #{element}: {e}"));
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while std::time::Instant::now() < deadline {
                if done(self) {
                    return;
                }
                self.driver.pump(Duration::from_millis(20));
            }
        }
        panic!("clicking #{element} had no effect");
    }

    fn url(&self) -> String {
        self.driver.web_view_url(self.id).unwrap_or_default()
    }

    fn top_level_windows(&self) -> usize {
        self.driver.windows().len()
    }

    fn settle(&mut self, time: Duration) {
        self.driver.pump(time);
    }
}

#[test]
fn the_capability_follows_the_runtime() {
    // As every entry point does first: the capabilities ask comctl32.
    let _styles = super::comctl::VisualStyles::activate().expect("comctl32");
    assert_eq!(
        super::capabilities().web_view,
        super::web_view::runtime_available()
    );
}

#[test]
fn a_web_view_loads_its_url_and_reports_the_navigation_and_title() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    assert!(p.url().starts_with("file:///") && p.url().ends_with("/a.html"));
    let seen = p.seen.clone();
    assert!(
        p.driver.pump_until(WAIT, |_| seen
            .titles
            .borrow()
            .last()
            .is_some_and(|t| t == "a")),
        "titles: {:?}",
        p.seen.titles.borrow()
    );
    assert_eq!(p.js("typeof window.aluminium.postMessage"), "function");
}

/// A wait that runs out says so, and how far WebView2 had come.
#[test]
fn a_wait_for_a_page_that_runs_out_says_how_far_it_had_come() {
    if !runtime() {
        return;
    }
    let _serial = serial();
    let window = Window::new("Web", || WebView::new(|| "about:blank".to_string()).into());
    // Not `start`, which pumps: no answer of WebView2's may have arrived.
    let app = native(App::new().window(window.size(320.0, 240.0)));
    let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
    let id = nth(&driver, WidgetKind::WebView, 0);
    let error = driver.wait_for_web_page(id, Duration::ZERO).unwrap_err();
    assert!(
        error.contains("no page after") && error.contains("WebView2 is still"),
        "{error}"
    );
    assert_eq!(driver.wait_for_web_page(id, WAIT), Ok(()));
}

/// The processes of `name` this process started, as the system lists them.
pub(super) fn children(name: &str) -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut found = Vec::new();
    // SAFETY: the snapshot is closed below; the entry is valid for writes
    // and says its size.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).expect("a process list");
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if entry.th32ParentProcessID == std::process::id() && exe.eq_ignore_ascii_case(name) {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// End the browser processes this process started, as a crash does.
pub(super) fn end_browser() -> usize {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    let browsers = children("msedgewebview2.exe");
    for id in &browsers {
        // SAFETY: a process this one started; the handle is closed.
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, *id) {
                let _ = TerminateProcess(process, 1);
                let _ = CloseHandle(process);
            }
        }
    }
    browsers.len()
}

/// WebView2 refuses the controller when its browser exits while it makes
/// one; the view starts again and loads its page.
#[test]
fn a_browser_that_dies_while_the_view_is_made_is_started_again() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    // An earlier test's browser may still be exiting.
    let quiet = std::time::Instant::now() + WAIT;
    while !children("msedgewebview2.exe").is_empty() && std::time::Instant::now() < quiet {
        std::thread::sleep(Duration::from_millis(50));
    }
    let window = Window::new("Web", || WebView::new(|| "about:blank".to_string()).into());
    let app = native(App::new().window(window.size(320.0, 240.0)));
    let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
    let id = nth(&driver, WidgetKind::WebView, 0);
    // WebView2 replaces a browser that dies at once by itself: end each one
    // until it gives up on the controller.
    let refused = driver.pump_until(WAIT, |d| {
        if super::web_view::restarts(&d.session().shared, id) > 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(60));
        end_browser();
        false
    });
    assert!(refused, "WebView2 never refused the controller");
    assert_eq!(driver.wait_for_web_page(id, WAIT), Ok(()));
}

/// A page whose browser exits comes back at the URL it had gone to.
#[test]
fn a_browser_that_dies_under_a_page_brings_the_page_back() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| true)));
    p.click_until("same", |p| p.url().ends_with("b.html"));
    p.wait_loaded("b.html");
    assert!(end_browser() > 0, "no browser process");
    let id = p.id;
    let again = p.driver.pump_until(WAIT, |d| {
        super::web_view::restarts(&d.session().shared, id) > 0
    });
    assert!(again, "the view did not notice");
    p.wait_loaded("b.html");
    assert_eq!(p.js("typeof window.aluminium.postMessage"), "function");
}

#[test]
fn a_new_url_loads_in_place_without_asking() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| false)));
    let windows = p.top_level_windows();
    let (url, b) = (p.url, file_url(&p.dir, "b.html"));
    p.run(move || url.set(b.clone()));
    p.wait_loaded("b.html");
    assert!(
        p.seen.requests.borrow().is_empty(),
        "the app's own Url is not asked about: {:?}",
        p.seen.requests.borrow()
    );
    assert_eq!(p.top_level_windows(), windows);
}

#[test]
fn a_clicked_link_is_asked_about_and_a_refusal_keeps_the_page() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|r| !r.url.ends_with("b.html"))));
    p.click_until("same", |p| !p.seen.requests.borrow().is_empty());
    let (url, kind, new_window) = p.seen.requests.borrow()[0].clone();
    assert!(url.ends_with("/b.html"), "{url}");
    assert_eq!(kind, NavigationKind::LinkActivated);
    assert!(!new_window);
    p.settle(Duration::from_millis(500));
    assert!(p.url().ends_with("/a.html"), "refused: {}", p.url());
    assert_eq!(p.js("document.title"), "a");
}

#[test]
fn an_allowed_link_navigates() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| true)));
    p.click_until("same", |p| p.url().ends_with("/b.html"));
    p.wait_loaded("b.html");
    assert_eq!(p.js("document.title"), "b");
    assert_eq!(p.seen.requests.borrow().len(), 1);
}

/// A page's own script setting `location` (with no user gesture behind
/// it) is asked about as `Other`.
#[test]
fn a_script_navigation_is_asked_about_as_other() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| false)));
    std::fs::write(
        p.dir.join("jump.html"),
        "<!doctype html><title>jump</title>\
         <script>setTimeout(function () { location.href = 'c.html'; }, 200);</script>",
    )
    .expect("jump.html");
    let (url, jump) = (p.url, file_url(&p.dir, "jump.html"));
    p.run(move || url.set(jump.clone()));
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| !seen.requests.borrow().is_empty()),
        "the script's navigation was not asked about"
    );
    let (url, kind, new_window) = p.seen.requests.borrow()[0].clone();
    assert!(url.ends_with("/c.html"), "{url}");
    assert_eq!(kind, NavigationKind::Other);
    assert!(!new_window);
    p.settle(Duration::from_millis(500));
    assert!(p.url().ends_with("/jump.html"), "refused: {}", p.url());
}

#[test]
fn binding_and_delivering_a_message_do_not_activate_the_page() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let activation = "[navigator.userActivation.isActive, navigator.userActivation.hasBeenActive]";
    assert_eq!(p.js(activation), "[false,false]");
    p.js(&format!(
        "aluminium.onmessage = () => aluminium.postMessage(JSON.stringify({activation})); 'ok'"
    ));
    p.post("hello");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    assert_eq!(p.messages(), ["[false,false]"]);
    assert_eq!(p.js(activation), "[false,false]");
}

#[test]
fn without_a_policy_links_navigate_and_new_windows_are_denied() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let windows = p.top_level_windows();
    p.click_until("blank", |p| p.js("window.clicks") != "0");
    p.js("window.open('b.html'), 'opened'");
    p.settle(Duration::from_millis(800));
    assert!(p.url().ends_with("/a.html"), "denied: {}", p.url());
    assert_eq!(p.top_level_windows(), windows);
    p.click_until("same", |p| p.url().ends_with("/b.html"));
    p.wait_loaded("b.html");
}

#[test]
fn an_allowed_new_window_loads_in_the_same_web_view() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| true)));
    let windows = p.top_level_windows();
    p.click_until("blank", |p| p.url().ends_with("/b.html"));
    p.wait_loaded("b.html");
    assert_eq!(p.top_level_windows(), windows);
    let requests = p.seen.requests.borrow().clone();
    assert!(
        requests
            .iter()
            .any(|(u, _, new_window)| u.ends_with("/b.html") && *new_window),
        "asked as a new window: {requests:?}"
    );
    // `window.open` from script, back to a.
    p.js("window.open('a.html'), 'opened'");
    p.wait_loaded("a.html");
    assert_eq!(p.top_level_windows(), windows);
}

#[test]
fn a_script_title_change_is_reported() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    p.driver
        .web_set_page_title(p.id, "Changed")
        .expect("set the title");
    let seen = p.seen.clone();
    assert!(
        p.driver.pump_until(WAIT, |_| seen
            .titles
            .borrow()
            .last()
            .is_some_and(|t| t == "Changed")),
        "titles: {:?}",
        p.seen.titles.borrow()
    );
}

#[path = "../../../aluminium-web-bridge/tests/common/mod.rs"]
mod bridge_tests;

impl bridge_tests::Browser for Page {
    fn load(&mut self, address: String) {
        let url = self.url;
        self.run(move || url.set(address.clone()));
    }
    fn script(&mut self, js: &str) {
        self.js(js);
    }
    fn post(&mut self, text: &'static str) {
        let handle = self.handle.clone();
        self.run(move || assert!(handle.post_message(text)));
    }
    fn reload(&mut self) {
        let handle = self.handle.clone();
        self.run(move || assert!(handle.reload()));
    }
    fn idle(&self) -> bool {
        self.driver.web_view_idle(self.id)
    }
    fn failed(&self) -> bool {
        self.driver.web_view_failures_reported(self.id) > 0
    }
    fn pump(&mut self) {
        self.driver.pump(Duration::from_millis(20));
    }
    fn loaded(&mut self, name: &str) {
        self.wait_loaded(&format!("/{name}"));
    }
    fn messages(&self) -> Vec<String> {
        self.seen.messages.borrow().clone()
    }
    fn received(&self) -> Vec<String> {
        self.driver.page_messages(self.id).unwrap()
    }
}

#[test]
fn a_crash_before_commit_retries_the_apps_load() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let id = p.id;
    let site = bridge_tests::Site::new();
    p.load(site.url("interrupted"));
    let first = site.request(&mut p, "interrupted");
    p.post("waiting");
    assert!(super::web_view::declaring(&p.driver.session().shared, id));
    assert_eq!(super::web_view::queued(&p.driver.session().shared, id), 1);
    assert!(end_browser() > 0, "no browser process");
    assert!(p.driver.pump_until(WAIT, |d| {
        super::web_view::restarts(&d.session().shared, id) > 0
    }));
    drop(first);
    let retry = site.request(&mut p, "interrupted");
    assert!(super::web_view::declaring(&p.driver.session().shared, id));
    assert_eq!(super::web_view::queued(&p.driver.session().shared, id), 1);
    bridge_tests::respond(retry, &bridge_tests::html("interrupted"));
    p.wait_loaded("/interrupted");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| seen.messages.borrow().len() >= 2));
    assert_eq!(p.messages(), ["interrupted", "interrupted:waiting"]);
}

#[test]
fn a_refused_declaration_keeps_messages_from_the_previous_page() {
    let _serial = serial();
    if runtime() {
        bridge_tests::refused(&mut open(Some(Rc::new(|_| true))));
    }
}

#[test]
fn a_204_keeps_messages_from_the_previous_page() {
    let _serial = serial();
    if runtime() {
        bridge_tests::no_content(&mut open(Some(Rc::new(|_| true))));
    }
}

#[test]
fn a_split_page_can_send_before_its_image_loads() {
    let _serial = serial();
    if runtime() {
        bridge_tests::stalled_image(&mut open(Some(Rc::new(|_| true))));
    }
}

#[test]
fn a_split_response_exchanges_messages() {
    let _serial = serial();
    if runtime() {
        bridge_tests::split_response(&mut open(None));
    }
}

#[test]
fn messages_wait_across_sign_in() {
    let _serial = serial();
    if runtime() {
        bridge_tests::sign_in(&mut open(None));
    }
}

#[test]
fn the_page_can_save_until_commit() {
    let _serial = serial();
    if runtime() {
        bridge_tests::leaving(&mut open(None));
    }
}

#[test]
fn a_failed_page_navigation_remains_a_page_on_reload() {
    let _serial = serial();
    if runtime() {
        bridge_tests::failed_page(&mut open(None));
    }
}

#[test]
fn a_failed_declaration_can_be_reloaded() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let (url, missing) = (p.url, file_url(&p.dir, "missing.html"));
    p.run(move || url.set(missing.clone()));
    let id = p.id;
    assert!(p
        .driver
        .pump_until(WAIT, |d| d.web_view_failures_reported(id) == 1));
    std::fs::write(p.dir.join("missing.html"), page("retry")).unwrap();
    let handle = p.handle.clone();
    p.run(move || assert!(handle.reload()));
    p.wait_loaded("missing.html");
    p.js("aluminium.postMessage('retried'), 'ok'");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    assert_eq!(*p.seen.messages.borrow(), ["retried"]);
}

const DATA: &str = "data:text/html,hello";

/// Start each negative case with a working two-way exchange.
fn declared_document(address: &str) -> Page {
    declare_in(open(Some(Rc::new(|_| true))), address)
}

fn declare_in(mut p: Page, address: &str) -> Page {
    use bridge_tests::Browser;
    p.load(address.to_owned());
    p.wait_loaded(address);
    assert_eq!(p.js("location.href"), address);
    assert!(p.seen.requests.borrow().is_empty());
    p.js("aluminium.postMessage('from page'), 'ok'");
    p.post("from app");
    let id = p.id;
    let seen = p.seen.clone();
    assert!(p.driver.pump_until(WAIT, |d| {
        !seen.messages.borrow().is_empty() && d.page_messages(id).is_some_and(|m| !m.is_empty())
    }));
    assert_eq!(p.received(), ["from app"]);
    assert_eq!(p.messages(), ["from page"]);
    p.seen.navigated.borrow_mut().clear();
    p
}

fn check_replacement(p: &mut Page, address: &str) {
    use bridge_tests::Browser;
    // A reload has the same URL. Require a new commit before inspecting it.
    let seen = p.seen.clone();
    assert!(
        p.driver.pump_until(Duration::from_secs(10), |_| {
            seen.navigated.borrow().iter().any(|url| url == address)
        }),
        "expected {address}, saw {:?}",
        seen.navigated.borrow()
    );
    p.wait_loaded(address);
    assert_eq!(p.js("location.href"), address);
    assert_eq!(
        p.js("aluminium.postMessage('from replacement'), 'ok'"),
        "ok"
    );
    p.post("for replacement");
    p.settle(Duration::from_millis(300));
    assert_eq!(p.js("window.__aluminiumDocument === '!'"), "true");
    assert_eq!(p.received(), ["from app"]);
    assert_eq!(p.messages(), ["from page"]);
}

#[test]
fn the_app_can_exchange_messages_with_its_data_document() {
    let _serial = serial();
    if runtime() {
        declared_document(DATA);
    }
}

#[test]
fn a_blank_page_after_data_does_not_inherit_its_grant() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = declared_document(DATA);
    p.driver
        .web_navigate(p.id, "about:blank")
        .expect("navigate");
    check_replacement(&mut p, "about:blank");
}

#[test]
fn another_data_page_does_not_inherit_the_grant() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    // Chromium blocks a script assigning a new top-level data URL. Give
    // the page a different data URL in its history to navigate to instead.
    let mut p = open(Some(Rc::new(|_| true)));
    let earlier = "data:text/html,earlier";
    p.load(earlier.to_owned());
    p.wait_loaded(earlier);
    let mut p = declare_in(p, DATA);
    p.js("setTimeout(() => history.back(), 0); 'ok'");
    check_replacement(&mut p, earlier);
    assert_eq!(p.seen.requests.borrow()[0].0, earlier);
}

fn page_reload_ends_grant(address: &str) {
    use bridge_tests::Browser;
    let mut p = declared_document(address);
    p.js("setTimeout(() => location.reload(), 0); 'ok'");
    check_replacement(&mut p, address);
    assert_eq!(p.seen.requests.borrow()[0].0, address);
    p.seen.navigated.borrow_mut().clear();
    p.reload();
    check_replacement(&mut p, address);
    assert_eq!(p.seen.requests.borrow().len(), 1);
}

#[test]
fn a_data_page_reload_ends_the_grant() {
    let _serial = serial();
    if runtime() {
        page_reload_ends_grant(DATA);
    }
}

#[test]
fn a_declared_blank_page_exchanges_messages_until_it_reloads() {
    let _serial = serial();
    if runtime() {
        page_reload_ends_grant("about:blank");
    }
}

#[test]
fn messages_stay_with_the_declared_document() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    p.driver
        .web_navigate(p.id, "about:blank")
        .expect("navigate");
    p.wait_loaded("about:blank");
    p.js("window.aluminium.postMessage('from blank'); 'ok'");
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("from app")));
    p.settle(Duration::from_millis(300));
    assert_eq!(p.driver.page_messages(p.id), Some(Vec::new()));
    assert!(p.seen.messages.borrow().is_empty());
}

#[test]
fn messages_travel_both_ways_in_order() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    p.driver
        .web_post_from_page(p.id, "from page")
        .expect("post from the page");
    let handle = p.handle.clone();
    p.run(move || {
        for m in ["one", "two \"quoted\"", "three\nlines"] {
            assert!(handle.post_message(m));
        }
    });
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| seen.messages.borrow().len() >= 4),
        "messages: {:?}",
        p.seen.messages.borrow()
    );
    assert_eq!(
        *p.seen.messages.borrow(),
        ["from page", "a:one", "a:two \"quoted\"", "a:three\nlines"]
    );
    // What the page took, logged by the driver as its page API received it.
    assert_eq!(
        p.driver.page_messages(p.id).expect("a web view"),
        ["one", "two \"quoted\"", "three\nlines"]
    );
}

#[test]
fn a_message_sent_with_a_new_url_waits_for_the_new_page() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let (url, b, handle) = (p.url, file_url(&p.dir, "b.html"), p.handle.clone());
    // An effect made now is newer than the web view's `Url` effect, so in
    // the batch that changes the URL its message follows `SetProp(Url)`,
    // before WebView2 has started the load.
    p.run(move || {
        let handle = handle.clone();
        effect(move || {
            if url.get().ends_with("/b.html") {
                assert!(handle.post_message("hello"));
            }
        });
    });
    p.run(move || url.set(b.clone()));
    p.wait_loaded("b.html");
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()),
        "the message was lost"
    );
    assert_eq!(
        *p.seen.messages.borrow(),
        ["b:hello"],
        "the message waited for b instead of going to the page on its way out"
    );
}

/// A load that fails (a missing file) drops the messages queued for it;
/// they never reach the page the app loads next. (WebView2 shows its
/// error page in place of the old one, which has no host script.)
#[test]
fn a_failed_load_drops_the_messages_queued_for_it() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let (url, missing, handle) = (p.url, file_url(&p.dir, "missing.html"), p.handle.clone());
    // As in `a_message_sent_with_a_new_url_waits_for_the_new_page`: an
    // effect newer than the `Url` effect posts after `SetProp(Url)`, so
    // the message waits for the load (a message posted before it would
    // rightly go to the page still shown).
    p.run(move || {
        let handle = handle.clone();
        effect(move || {
            if url.get().ends_with("/missing.html") {
                assert!(handle.post_message("for the missing page"));
            }
        });
    });
    p.run(move || url.set(missing.clone()));
    let id = p.id;
    assert!(
        p.driver.pump_until(WAIT, |d| d.web_view_idle(id)),
        "the failed load never finished"
    );
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("after the failure")));
    let (url, b) = (p.url, file_url(&p.dir, "b.html"));
    p.run(move || url.set(b.clone()));
    p.wait_loaded("b.html");
    p.settle(Duration::from_millis(500));
    assert!(
        p.seen.messages.borrow().is_empty(),
        "queued messages outlived the failed load: {:?}",
        p.seen.messages.borrow()
    );
    // b itself still talks.
    let handle = p.handle.clone();
    p.run(move || assert!(handle.post_message("to b")));
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    assert_eq!(*p.seen.messages.borrow(), ["b:to b"]);
}

/// Two `Url`s set in quick succession (before WebView2 asks about the
/// first) both count as the app's own: the second loads, and the policy
/// that refuses every navigation is never asked.
#[test]
fn two_quick_url_changes_load_the_second_without_asking() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| false)));
    let (b, c, id) = (file_url(&p.dir, "b.html"), file_url(&p.dir, "c.html"), p.id);
    for url in [b, c] {
        p.driver
            .apply_mutations(vec![Mutation::SetProp {
                id,
                prop: Prop::Url(url),
            }])
            .expect("apply");
    }
    p.wait_loaded("c.html");
    assert_eq!(p.js("document.title"), "c");
    assert!(
        p.seen.requests.borrow().is_empty(),
        "the app's own loads were asked about: {:?}",
        p.seen.requests.borrow()
    );
}

/// Keyboard focus moved into the web view stays there, so typing reaches
/// a field in the page. (The backend used to take focus back to the
/// window, as the core does not treat web views as focusable.)
#[test]
fn typing_reaches_a_field_in_the_page() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    p.driver.perform(p.id, NativeAction::Focus);
    p.driver.pump(Duration::from_millis(300));
    p.js("document.getElementById('field').focus(), 'ok'");
    p.driver.pump(Duration::from_millis(300));
    assert_eq!(p.js("document.activeElement.id"), "field");
    p.driver.type_text("hi").expect("type");
    let mut value = String::new();
    for _ in 0..50 {
        value = p.js("document.getElementById('field').value");
        if value == "hi" {
            break;
        }
        p.driver.pump(Duration::from_millis(50));
    }
    assert_eq!(value, "hi", "the keys reached the page's field");
}

#[test]
fn a_web_view_is_a_web_area_to_accessibility() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let p = open(None);
    let tree = p.driver.a11y_tree().expect("the UI Automation dump");
    assert!(
        tree.lines().any(|l| l.trim_start().starts_with("web-area")),
        "no web-area role in\n{tree}"
    );
}

/// Messages wait for the load they were posted for: when the app sets a
/// second URL before the first has loaded, the second page gets only its
/// own message (the first's went with the superseded load).
#[test]
fn a_superseding_navigation_does_not_deliver_messages_for_the_previous_one() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let (b, c, id) = (file_url(&p.dir, "b.html"), file_url(&p.dir, "c.html"), p.id);
    for (url, message) in [(b, "for B"), (c, "for C")] {
        p.driver
            .apply_mutations(vec![
                Mutation::SetProp {
                    id,
                    prop: Prop::Url(url),
                },
                Mutation::PostWebMessage {
                    id,
                    message: message.into(),
                },
            ])
            .expect("apply");
    }
    p.wait_loaded("c.html");
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()),
        "C's message was lost"
    );
    p.settle(Duration::from_millis(300));
    assert_eq!(*p.seen.messages.borrow(), ["c:for C"]);
}

/// A new fragment is a same-document navigation (WebView2 raises no
/// `NavigationStarting`): it still retires the app's request, and a
/// message posted with it reaches the page.
#[test]
fn a_fragment_change_delivers_the_messages_posted_with_it() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let (section, id) = (format!("{}#section", file_url(&p.dir, "a.html")), p.id);
    p.driver
        .apply_mutations(vec![
            Mutation::SetProp {
                id,
                prop: Prop::Url(section),
            },
            Mutation::PostWebMessage {
                id,
                message: "after the fragment".into(),
            },
        ])
        .expect("apply");
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()),
        "the message waited for a load that never comes"
    );
    assert_eq!(*p.seen.messages.borrow(), ["a:after the fragment"]);
    assert!(p.url().ends_with("/a.html#section"), "{}", p.url());
    assert!(p.driver.web_view_idle(id), "no request left pending");
}

/// The app's own URL is recognised however it is written: with dot
/// segments the browser resolves, a policy that refuses everything is
/// still not asked.
#[test]
fn the_apps_url_with_dot_segments_loads_without_asking() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| false)));
    let (url, b) = (p.url, file_url(&p.dir, "sub/../b.html"));
    p.run(move || url.set(b.clone()));
    p.wait_loaded("b.html");
    assert!(
        p.seen.requests.borrow().is_empty(),
        "the app's own load was asked about: {:?}",
        p.seen.requests.borrow()
    );
}

/// Moving the window tells WebView2 (`NotifyParentWindowPositionChanged`),
/// so the page's accessibility bounds and dialogs follow it.
#[test]
fn moving_the_window_tells_the_web_view() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let before = p
        .driver
        .web_view_position_notices(p.id)
        .expect("a web view");
    let window = p
        .driver
        .window_hwnd(aluminium_core::protocol::WindowId(1))
        .expect("window");
    let rect = super::tests::screen_rect(window);
    // SAFETY: moving a live window of this thread.
    unsafe {
        SetWindowPos(
            window,
            None,
            rect.left + 40,
            rect.top + 30,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .expect("move");
    p.settle(Duration::from_millis(200));
    let after = p.driver.web_view_position_notices(p.id).unwrap();
    assert!(after > before, "not told of the move ({before} -> {after})");
}

#[test]
fn a_message_queued_for_a_fragment_precedes_one_from_on_navigated() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let section = format!("{url}#section");
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let received = seen.clone();
    let handle = WebViewHandle::new();
    let mut driver = start(App::new().window(Window::new("Fragment order", move || {
        let received = received.clone();
        let sender = handle.clone();
        WebView::new(url.clone())
            .handle(&handle)
            .on_navigated(move |url| {
                if url.ends_with("#section") {
                    assert!(sender.post_message("from callback"));
                }
            })
            .on_message(move |message| received.borrow_mut().push(message))
            .into()
    })));
    let id = nth(&driver, WidgetKind::WebView, 0);
    assert!(driver.pump_until(WAIT, |d| d.web_view_idle(id)));
    driver
        .apply_mutations(vec![
            Mutation::SetProp {
                id,
                prop: Prop::Url(section),
            },
            Mutation::PostWebMessage {
                id,
                message: "before callback".into(),
            },
        ])
        .unwrap();
    assert!(driver.pump_until(WAIT, |_| seen.borrow().len() >= 2));
    assert_eq!(*seen.borrow(), ["a:before callback", "a:from callback"]);
}

/// WebView2 reports a page with no `<title>` as titled with its URL;
/// that is no title change (as on AppKit and in the reference), and a
/// title the page sets afterwards is.
#[test]
fn a_page_without_a_title_reports_no_title_change() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let (url, untitled) = (p.url, file_url(&p.dir, "untitled.html"));
    p.seen.titles.borrow_mut().clear();
    p.run(move || url.set(untitled.clone()));
    p.wait_loaded("untitled.html");
    p.driver.pump(Duration::from_millis(300));
    assert!(
        p.seen.titles.borrow().is_empty(),
        "titles: {:?}",
        p.seen.titles.borrow()
    );
    p.driver
        .web_set_page_title(p.id, "Named")
        .expect("set the title");
    let seen = p.seen.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| seen.titles.borrow().iter().any(|t| t == "Named")),
        "titles: {:?}",
        p.seen.titles.borrow()
    );
}

/// The ways a start can go wrong, held back or refused by the backend's
/// test hooks: deadlines, late answers and giving up.
mod starts {
    use super::super::web_view::{self, test_hooks};
    use super::*;

    /// Two web views (the second shown when `second` turns true) at
    /// `a.html` and `b.html` of a fresh directory, and a "Run" button.
    struct Two {
        driver: Win32TestDriver,
        action: Action,
        messages: Rc<RefCell<Vec<String>>>,
        first_url: Signal<String>,
        second: Signal<bool>,
        handle: WebViewHandle,
        dir: Pages,
    }

    fn two(second_at_once: bool) -> Two {
        let dir = pages();
        let first_url = signal(file_url(&dir, "a.html"));
        let second = signal(second_at_once);
        let b = file_url(&dir, "b.html");
        let action: Action = Rc::default();
        let messages: Rc<RefCell<Vec<String>>> = Rc::default();
        let handle = WebViewHandle::new();
        let (a, m, h) = (action.clone(), messages.clone(), handle.clone());
        let app = App::new().window(
            Window::new("Web", move || {
                let (a, m, b) = (a.clone(), m.clone(), b.clone());
                Column::new()
                    .child(Button::new("Run").on_click(move || {
                        if let Some(f) = a.borrow_mut().as_mut() {
                            f();
                        }
                    }))
                    .child(
                        WebView::new(move || first_url.get())
                            .handle(&h)
                            .on_message(move |text| m.borrow_mut().push(text))
                            .height(120.0),
                    )
                    .child(Dyn::new(move || {
                        if second.get() {
                            let b = b.clone();
                            WebView::new(move || b.clone()).height(120.0).into()
                        } else {
                            Text::new("no second view").into()
                        }
                    }))
                    .into()
            })
            .size(480.0, 360.0),
        );
        let driver = Win32TestDriver::new(native(app)).expect("start the Win32 backend");
        Two {
            driver,
            action,
            messages,
            first_url,
            second,
            handle,
            dir,
        }
    }

    impl Two {
        fn view(&self, n: usize) -> WidgetId {
            nth(&self.driver, WidgetKind::WebView, n)
        }

        fn restarts(&self, id: WidgetId) -> u32 {
            web_view::restarts(&self.driver.session().shared, id)
        }

        fn page_object(&self, id: WidgetId) -> Option<usize> {
            use windows::core::Interface;
            web_view::webview(&self.driver.session().shared, id).map(|w| w.as_raw() as usize)
        }

        fn run(&mut self, f: impl FnMut() + 'static) {
            *self.action.borrow_mut() = Some(Box::new(f));
            let button = nth(&self.driver, WidgetKind::Button, 0);
            self.driver.perform(button, NativeAction::Click);
            self.driver.pump(Duration::from_millis(50));
        }

        /// Pump until `done`, at most `time`.
        fn until(&mut self, time: Duration, done: impl FnMut(&Win32TestDriver) -> bool) -> bool {
            self.driver.pump_until(time, done)
        }
    }

    /// The time a held-back start has before it fails.
    const SHORT: Duration = Duration::from_secs(2);

    /// A step WebView2 never answers in time is a failed start: the view
    /// starts again, and the late answer, when it comes, is dropped.
    #[test]
    fn a_controller_that_comes_too_late_is_a_failed_start_and_is_dropped() {
        let _serial = serial();
        if !runtime() {
            return;
        }
        test_hooks::withhold(0, 1, SHORT);
        let mut t = two(false);
        let id = t.view(0);
        assert!(
            t.until(SHORT * 4, |d| web_view::restarts(&d.session().shared, id)
                > 0),
            "the missed deadline did not start the view again"
        );
        assert_eq!(t.driver.wait_for_web_page(id, WAIT), Ok(()));
        assert_eq!(t.restarts(id), 1);
        let page = t.page_object(id);
        assert_eq!(test_hooks::deliver_held(), 1, "the late answer");
        t.driver.pump(Duration::from_millis(500));
        assert_eq!(
            t.page_object(id),
            page,
            "the late controller replaced the page"
        );
        assert_eq!(t.restarts(id), 1);
        assert!(t.driver.web_view_idle(id));
        assert_eq!(t.driver.evaluate_js(id, "1 + 1", WAIT), Ok("2".into()));
    }

    /// The same for the environment, which both views wait for: each has
    /// failed a start, and the late environment starts neither again.
    #[test]
    fn an_environment_that_comes_too_late_is_a_failed_start_and_is_dropped() {
        let _serial = serial();
        if !runtime() {
            return;
        }
        test_hooks::withhold(1, 0, SHORT);
        let mut t = two(true);
        let (a, b) = (t.view(0), t.view(1));
        let restarted = |d: &Win32TestDriver| {
            let shared = &d.session().shared;
            web_view::restarts(shared, a) > 0 && web_view::restarts(shared, b) > 0
        };
        assert!(
            t.until(SHORT * 4, restarted),
            "the missed deadline did not start the views again"
        );
        assert_eq!(t.driver.wait_for_web_page(a, WAIT), Ok(()));
        assert_eq!(t.driver.wait_for_web_page(b, WAIT), Ok(()));
        let pages = (t.page_object(a), t.page_object(b));
        assert_eq!(test_hooks::deliver_held(), 1, "the late answer");
        t.driver.pump(Duration::from_secs(1));
        assert_eq!((t.page_object(a), t.page_object(b)), pages);
        assert_eq!((t.restarts(a), t.restarts(b)), (1, 1));
        assert!(t.driver.web_view_idle(a) && t.driver.web_view_idle(b));
    }

    /// A pause timer that outlives its pause (the view has its page by
    /// then) starts nothing: only a view that is pausing starts again.
    #[test]
    fn a_stale_timer_does_not_start_a_ready_view_again() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_TIMER};
        let _serial = serial();
        if !runtime() {
            return;
        }
        let mut t = two(false);
        let id = t.view(0);
        assert_eq!(t.driver.wait_for_web_page(id, WAIT), Ok(()));
        let page = t.page_object(id);
        let host = t.driver.hwnd(id).expect("host");
        for timer in [1usize, 2] {
            // SAFETY: posting to a live window of this thread.
            unsafe { PostMessageW(Some(host), WM_TIMER, WPARAM(timer), LPARAM(0)) }.unwrap();
        }
        t.driver.pump(Duration::from_secs(3));
        assert_eq!(t.page_object(id), page, "a stale timer replaced the page");
        assert_eq!(t.restarts(id), 0);
        assert!(t.driver.web_view_idle(id));
    }

    /// A view that gave up holds no messages, is not woken by another
    /// view's environment, and starts again, with a new allowance, for a
    /// new URL; the messages from before are gone.
    #[test]
    fn a_view_that_gave_up_waits_for_a_new_url() {
        let _serial = serial();
        if !runtime() {
            return;
        }
        test_hooks::refuse(web_view::RETRIES + 1);
        let mut t = two(false);
        let a = t.view(0);
        let gave_up = |d: &Win32TestDriver| web_view::gave_up(&d.session().shared, a);
        assert!(t.until(WAIT, gave_up), "the view did not give up");
        assert_eq!(t.restarts(a), web_view::RETRIES);
        let handle = t.handle.clone();
        t.run(move || {
            handle.post_message("while blank");
        });
        assert_eq!(web_view::queued(&t.driver.session().shared, a), 0, "held");

        // Another view's environment does not wake it.
        let second = t.second;
        t.driver.core().handle().setter(&second).set(true);
        t.driver.pump(Duration::from_millis(100));
        let b = t.view(1);
        assert_eq!(t.driver.wait_for_web_page(b, WAIT), Ok(()));
        t.driver.pump(Duration::from_secs(1));
        assert!(gave_up(&t.driver), "another view's environment woke it");
        assert_eq!(t.page_object(a), None);

        // A new URL starts it again.
        let c = file_url(&t.dir, "c.html");
        let first_url = t.first_url;
        t.driver.core().handle().setter(&first_url).set(c);
        assert!(
            t.until(Duration::from_secs(5), |d| !gave_up(d)),
            "the new URL did not start it"
        );
        assert_eq!(t.driver.wait_for_web_page(a, WAIT), Ok(()));
        assert!(t
            .driver
            .web_view_url(a)
            .is_some_and(|u| u.ends_with("c.html")));
        let handle = t.handle.clone();
        t.run(move || {
            handle.post_message("now");
        });
        let messages = t.messages.clone();
        assert!(t.until(WAIT, |_| !messages.borrow().is_empty()));
        t.driver.pump(Duration::from_millis(300));
        assert_eq!(
            *t.messages.borrow(),
            ["c:now"],
            "a message from before came"
        );
    }
}

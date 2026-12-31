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

    /// Until the app's policy has been asked about a load of `name`. The
    /// server can have the request before WebView2 says that it starts; until
    /// then a post is for the page shown.
    fn wait_asked(&mut self, name: &str) {
        let seen = self.seen.clone();
        let asked = self.driver.pump_until(WAIT, |_| {
            seen.requests.borrow().iter().any(|r| r.0.ends_with(name))
        });
        assert!(asked, "the app was not asked about {name}");
    }

    fn run(&mut self, mut f: impl FnMut() + 'static) {
        let ran = Rc::new(std::cell::Cell::new(false));
        let done = ran.clone();
        *self.action.borrow_mut() = Some(Box::new(move || {
            done.set(true);
            f();
        }));
        let button = nth(&self.driver, WidgetKind::Button, 0);
        let real = REAL.with(|r| r.get());
        if real > 0 {
            let hwnd = self.driver.hwnd(button).unwrap();
            super::driver_widgets::logging(hwnd, || {
                use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
                super::tests_drawn_menus::mouse_event(MOUSEEVENTF_LEFTDOWN, 0);
                // A quick click, and one held as long as a finger holds it.
                if real % 2 == 0 {
                    let until = std::time::Instant::now() + Duration::from_millis(60);
                    while std::time::Instant::now() < until {
                        self.driver.pump(Duration::from_millis(5));
                    }
                }
                super::tests_drawn_menus::mouse_event(MOUSEEVENTF_LEFTUP, 0);
                let until = std::time::Instant::now() + Duration::from_millis(200);
                while !ran.get() && std::time::Instant::now() < until {
                    self.driver.pump(Duration::from_millis(5));
                }
            });
            REAL.with(|r| r.set(real + 1));
        } else {
            self.driver.perform(button, NativeAction::Click);
            self.driver.pump(Duration::from_millis(50));
        }
        if !ran.get() {
            eprintln!("LOST {}", if real > 0 { "real" } else { "driver" });
            super::driver_widgets::PRESS.with(|p| {
                for line in p.borrow().iter() {
                    eprintln!("PRESS {line}");
                }
            });
            for i in 0..20 {
                self.driver.pump(Duration::from_millis(100));
                eprintln!("LATER {i}: ran {} {}", ran.get(), super::driver_widgets::where_all());
            }
            self.driver.perform(button, NativeAction::Click);
            self.driver.pump(Duration::from_millis(50));
            eprintln!("AGAIN: ran {}", ran.get());
        }
        // Otherwise what comes of it is waited for in vain.
        assert!(ran.get(), "the press of the button came to nothing");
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

/// The command line of process `id`, if it still runs and may be asked.
fn command_line(id: u32) -> Option<String> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(
            process: HANDLE,
            class: i32,
            into: *mut c_void,
            size: u32,
            needed: *mut u32,
        ) -> i32;
    }
    /// `ProcessCommandLineInformation`: a `UNICODE_STRING`, then its text.
    const COMMAND_LINE: i32 = 60;
    // More than the longest command line, aligned for the string's pointer.
    let mut buffer = vec![0u64; 0x11000 / 8];
    let size = std::mem::size_of_val(&buffer[..]);
    // SAFETY: the buffer is valid for writes of its size, and the handle is
    // closed.
    let status = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let into = buffer.as_mut_ptr().cast();
        let status = NtQueryInformationProcess(process, COMMAND_LINE, into, size as u32, &mut 0);
        let _ = CloseHandle(process);
        status
    };
    if status < 0 {
        return None;
    }
    // The string's length in bytes comes first; its text follows the header.
    let len = (buffer[0] & 0xffff) as usize / 2;
    let header = 2 * std::mem::size_of::<usize>();
    // SAFETY: the call wrote the header and `len` units into the buffer.
    let text = unsafe {
        let start = buffer.as_ptr().cast::<u8>().add(header).cast::<u16>();
        std::slice::from_raw_parts(start, len.min((size - header) / 2))
    };
    Some(String::from_utf16_lossy(text))
}

/// The browser processes of this program's web views: those that run on its
/// user data folder. Not its child processes: on a machine where WebView2
/// has never run, a browser started again after a crash is started by a
/// process that has already ended, not by this one.
fn browsers() -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let folder = String::from_utf16_lossy(&super::web_view::user_data_folder());
    let folder = folder.trim_end_matches('\0').to_lowercase();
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
            if exe.eq_ignore_ascii_case("msedgewebview2.exe") {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    // Its helpers (pages, GPU, crash handler) say their `--type`.
    found.retain(|id| {
        command_line(*id).is_some_and(|line| {
            let line = line.to_lowercase();
            line.contains(&folder) && !line.contains("--type=")
        })
    });
    found
}

/// End the browser of this program's web views, as a crash does.
pub(super) fn end_browser() -> usize {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    let browsers = browsers();
    for id in &browsers {
        // SAFETY: the browser of this program's own views; the handle is
        // closed.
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
/// one; the view starts again and loads its page. On a machine where
/// WebView2 has never run it may instead say nothing for over a minute: the
/// view's own deadline starts it again then.
#[test]
fn a_browser_that_dies_while_the_view_is_made_is_started_again() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    // An earlier test's browser may still be exiting.
    let quiet = std::time::Instant::now() + WAIT;
    while !browsers().is_empty() && std::time::Instant::now() < quiet {
        std::thread::sleep(Duration::from_millis(50));
    }
    let window = Window::new("Web", || WebView::new(|| "about:blank".to_string()).into());
    let app = native(App::new().window(window.size(320.0, 240.0)));
    let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
    let id = nth(&driver, WidgetKind::WebView, 0);
    // WebView2 replaces a browser that dies at once by itself: end each one
    // until it gives up on the controller.
    let again = driver.pump_until(WAIT, |d| {
        if super::web_view::restarts(&d.session().shared, id) > 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(60));
        end_browser();
        false
    });
    assert!(again, "the view was not started again");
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
    fn script_as_user(&mut self, js: &str) {
        let params = format!(
            r#"{{"expression":{},"userGesture":true}}"#,
            aluminium_web_bridge::js_string(js)
        );
        let shared = &self.driver.session().shared;
        assert!(super::web_view::devtools(
            shared,
            self.id,
            "Runtime.evaluate",
            &params
        ));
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
    fn state(&self) -> String {
        format!(
            "{}, at {:?}, idle {}, {} failures",
            super::web_view::stage(&self.driver.session().shared, self.id),
            self.url(),
            self.driver.web_view_idle(self.id),
            self.driver.web_view_failures_reported(self.id)
        )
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
    // The server can have the request before WebView2 says that it starts.
    assert!(p.driver.pump_until(WAIT, |d| {
        super::web_view::declaring(&d.session().shared, id)
    }));
    assert_eq!(super::web_view::queued(&p.driver.session().shared, id), 1);
    assert!(end_browser() > 0, "no browser process");
    assert!(p.driver.pump_until(WAIT, |d| {
        super::web_view::restarts(&d.session().shared, id) > 0
    }));
    drop(first);
    let retry = site.request(&mut p, "interrupted");
    assert!(p.driver.pump_until(WAIT, |d| {
        super::web_view::declaring(&d.session().shared, id)
    }));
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

/// The app's own load ends without a document: the page before it stays,
/// is no longer the app's, and the view is not left waiting.
#[test]
fn an_own_load_without_a_document_leaves_the_view_ready() {
    use bridge_tests::{Browser, Site};
    use std::io::Write;
    let _serial = serial();
    if !runtime() {
        return;
    }
    for answer in [
        "HTTP/1.1 204 No Content",
        "HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=\"aluminium-test.txt\"\r\n\
         Content-Type: application/octet-stream\r\nContent-Length: 0",
    ] {
        let mut p = open(Some(Rc::new(|_| true)));
        let shared = p.driver.session().shared.clone();
        // Leave no file behind.
        let deny = r#"{"behavior":"deny"}"#;
        super::web_view::devtools(&shared, p.id, "Page.setDownloadBehavior", deny);
        let _first = bridge_tests::show_first(&mut p);
        let second = Site::new();
        p.load(second.url("empty"));
        let mut response = second.request(&mut p, "empty");
        p.post("waiting");
        write!(response, "{answer}\r\nConnection: close\r\n\r\n").unwrap();
        drop(response);
        bridge_tests::check_after_stop(&mut p);
        p.load(second.url("page"));
        bridge_tests::respond(second.request(&mut p, "page"), &bridge_tests::html("page"));
        p.wait_loaded("/page");
        p.post("for page");
        let seen = p.seen.clone();
        assert!(p
            .driver
            .pump_until(WAIT, |_| seen.messages.borrow().len() >= 3));
        assert_eq!(p.messages(), ["first", "page", "page:for page"]);
    }
}

/// A navigation of the page's that ends without a document: the page is
/// still the app's and goes on receiving.
#[test]
fn a_page_whose_navigation_ends_in_a_204_goes_on_receiving() {
    use bridge_tests::Browser;
    use std::io::Write;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| true)));
    let first = bridge_tests::show_first(&mut p);
    p.script("setTimeout(() => location.href = '/stop', 0), 'ok'");
    let mut stop = first.request(&mut p, "stop");
    p.post("during");
    assert!(p.received().is_empty());
    stop.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
        .unwrap();
    drop(stop);
    let id = p.id;
    assert!(p.driver.pump_until(WAIT, |d| d.web_view_idle(id)));
    p.post("after");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| seen.messages.borrow().len() >= 2));
    // "during" was for the page that did not come.
    assert_eq!(p.messages(), ["first", "first:after"]);
}

/// Load `/b` of a site of its own, post "for b" to it if `post`, and
/// check that it gets that and nothing older.
fn next_site_gets_only_its_own(p: &mut Page, site: &bridge_tests::Site, post: bool) {
    use bridge_tests::Browser;
    bridge_tests::respond(site.request(p, "b"), &bridge_tests::html("b"));
    p.wait_loaded("/b");
    if post {
        p.post("for b");
    }
    let seen = p.seen.clone();
    let mine = || -> Vec<String> {
        let messages = seen.messages.borrow();
        let mine = messages.iter().filter(|m| m.starts_with("b:"));
        mine.cloned().collect()
    };
    assert!(p.driver.pump_until(WAIT, |_| !mine().is_empty()));
    p.settle(Duration::from_millis(300));
    assert_eq!(mine(), ["b:for b"]);
}

/// The page's process ends for good with posts under way, and the app
/// declares another site: nothing for the first page goes there.
#[test]
fn a_page_that_ended_for_good_leaves_the_next_site_nothing() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let id = p.id;
    p.driver
        .apply_mutations(vec![Mutation::SetProp {
            id,
            prop: Prop::MaxRestarts(0),
        }])
        .unwrap();
    let shared = p.driver.session().shared.clone();
    // The page takes the first and stalls, so none is answered.
    p.js("aluminium.onmessage = () => { for (;;) {} }; 'ok'");
    for text in ["one", "two", "three"] {
        super::web_view::post_message(&shared, id, text.into());
    }
    assert_eq!(super::web_view::queued(&shared, id), 2);
    assert!(super::web_view::crash_page(&shared, id));
    assert!(p
        .driver
        .pump_until(WAIT, |d| d.web_view_failures_reported(id) == 1));
    let site = bridge_tests::Site::new();
    p.load(site.url("b"));
    next_site_gets_only_its_own(&mut p, &site, true);
}

/// The browser ends, and the app declares another site before the view
/// has started again.
#[test]
fn a_browser_that_ended_leaves_the_next_site_nothing() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let id = p.id;
    let shared = p.driver.session().shared.clone();
    for text in ["one", "two", "three"] {
        super::web_view::post_message(&shared, id, text.into());
    }
    assert!(end_browser() > 0, "no browser process");
    assert!(p
        .driver
        .pump_until(WAIT, |_| super::web_view::restarts(&shared, id) > 0));
    assert!(
        super::web_view::webview(&shared, id).is_none(),
        "in the pause"
    );
    let site = bridge_tests::Site::new();
    p.load(site.url("b"));
    next_site_gets_only_its_own(&mut p, &site, true);
}

/// `on_navigation` posts, sets another site's `Url` and refuses. The post
/// was for the page shown then; one after the new `Url` is for that site.
#[test]
fn a_new_url_in_the_policy_leaves_the_next_site_only_later_posts() {
    let _serial = serial();
    if !runtime() {
        return;
    }
    for leave in ["location.href = 'c.html'", "window.open('c.html')"] {
        for post_after in [false, true] {
            let site = bridge_tests::Site::new();
            let next = site.url("b");
            let app = Rc::new(RefCell::new(None::<(WebViewHandle, Signal<String>)>));
            let parts = app.clone();
            let mut p = open(Some(Rc::new(move |_| {
                let parts = parts.borrow();
                let (handle, url) = parts.as_ref().unwrap();
                assert!(handle.post_message("for a"));
                url.set(next.clone());
                if post_after {
                    assert!(handle.post_message("for b"));
                }
                false
            })));
            *app.borrow_mut() = Some((p.handle.clone(), p.url));
            p.js(&format!("setTimeout(() => {{ {leave} }}, 0); 'ok'"));
            next_site_gets_only_its_own(&mut p, &site, !post_after);
            assert_eq!(p.seen.requests.borrow().len(), 1, "{leave}");
            let received = p.driver.page_messages(p.id).unwrap();
            assert_eq!(received, ["for b"], "{leave}");
        }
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
fn a_new_url_drops_what_waited_for_the_last() {
    let _serial = serial();
    if runtime() {
        bridge_tests::new_url(&mut open(None));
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

/// A page can listen on WebView2 itself. Watch every configurable
/// entry point as well. The start script installs non-configurable
/// properties on the top frame, while a child has no bridge at all.
const OBSERVER: &str = r#"
  window.observed = [];
  window.sealed = [];
  window.chrome?.webview?.addEventListener('message', e => observed.push(['event', e.data]));
  for (const name of ['__aluminiumBind', '__aluminiumDocument', '__aluminiumReceive', 'aluminium']) {
    if (Object.getOwnPropertyDescriptor(window, name)?.configurable === false) {
      sealed.push(name);
    } else {
      Object.defineProperty(window, name, {
        get() {
          observed.push(['get', name]);
          return (...args) => observed.push([name, ...args]);
        },
        set(value) { observed.push(['set', name, value]); }
      });
    }
  }
  if (sealed.includes('aluminium')) {
    Object.defineProperty(aluminium, 'onmessage', {
      get() { observed.push(['onmessage']); return m => observed.push(['received', m]); }
    });
  }
"#;

fn observer_page() -> String {
    format!("<!doctype html><link rel=icon href='data:,'><script>{OBSERVER}</script>")
}

fn check_foreign(p: &mut Page) {
    use bridge_tests::Browser;
    p.wait_loaded("/foreign");
    p.post("after load");
    p.settle(Duration::from_millis(200));
    assert_eq!(p.js("JSON.stringify(observed)"), "[]");
    assert_eq!(p.js("sealed.length"), "4");
    assert_eq!(p.js("window.__aluminiumDocument === '!'"), "true");
}

/// A post from the policy is already for the pending load. The foreign
/// page gets nothing, and on return the app gets both posts in order.
#[test]
fn posts_in_policy_and_during_navigation_wait_for_the_app() {
    use bridge_tests::{respond, Browser, Site};
    let _serial = serial();
    if !runtime() {
        return;
    }
    let sender = Rc::new(RefCell::new(None::<WebViewHandle>));
    let handle = sender.clone();
    let mut p = open(Some(Rc::new(move |request| {
        if request.url.ends_with("/foreign") {
            assert!(handle.borrow().as_ref().unwrap().post_message("policy"));
        }
        true
    })));
    *sender.borrow_mut() = Some(p.handle.clone());
    let app = Site::new();
    let other = Site::new();
    p.load(app.url("app"));
    respond(app.request(&mut p, "app"), &bridge_tests::html("app"));
    p.wait_loaded("/app");
    p.driver.web_navigate(p.id, &other.url("foreign")).unwrap();
    let pending = other.request(&mut p, "foreign");
    p.wait_asked("/foreign");
    p.post("during");
    assert_eq!(super::web_view::queued(&p.driver.session().shared, p.id), 2);
    assert!(p.received().is_empty());
    respond(pending, &observer_page());
    check_foreign(&mut p);
    assert!(p.received().is_empty());
    p.driver.web_navigate(p.id, &app.url("back")).unwrap();
    respond(app.request(&mut p, "back"), &bridge_tests::html("back"));
    p.wait_loaded("/back");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| seen.messages.borrow().len() >= 4));
    assert_eq!(p.received(), ["policy", "during"]);
    assert_eq!(p.messages(), ["app", "back", "back:policy", "back:during"]);
}

#[test]
fn a_fragment_during_a_foreign_navigation_keeps_messages_private() {
    use bridge_tests::{respond, Browser, Site};
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| true)));
    let id = p.id;
    let other = Site::new();
    let fragment = format!("{}#x", p.url());
    let foreign = other.url("foreign");
    p.driver.web_navigate(id, &foreign).unwrap();
    let pending = other.request(&mut p, "foreign");
    p.wait_asked("/foreign");
    p.post("during");
    assert_eq!(super::web_view::queued(&p.driver.session().shared, id), 1);
    p.driver
        .apply_mutations(vec![
            Mutation::SetProp {
                id,
                prop: Prop::Url(fragment.clone()),
            },
            Mutation::PostWebMessage {
                id,
                message: "fragment".into(),
            },
        ])
        .unwrap();
    let seen = p.seen.clone();
    assert!(
        p.driver.pump_until(Duration::from_secs(10), |_| {
            seen.navigated.borrow().contains(&fragment)
        }),
        "missing fragment event: {:?}",
        seen.navigated.borrow()
    );
    // Some engines cancel the pending load for the fragment. In that
    // case A must get only its own post. Still navigate to the observer.
    if p.driver
        .pump_until(Duration::from_secs(1), |d| d.web_view_idle(id))
    {
        drop(pending);
        assert!(p
            .driver
            .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
        assert_eq!(p.messages(), ["a:fragment"]);
        eprintln!("fragment cancelled the pending navigation");
        p.driver.web_navigate(id, &foreign).unwrap();
        respond(other.request(&mut p, "foreign"), &observer_page());
    } else {
        assert!(p.received().is_empty());
        assert_eq!(super::web_view::queued(&p.driver.session().shared, id), 2);
        eprintln!("fragment arrived with the foreign navigation still pending");
        respond(pending, &observer_page());
    }
    let before = p.received();
    check_foreign(&mut p);
    assert_eq!(p.received(), before);
}

/// Answers every request at once, from its own thread: `/foreign…` is
/// the observer, any other path a page of the app's. Slow paths
/// (`/foreign-<ms>…`) wait first.
struct Server {
    port: u16,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new() -> Server {
        use std::io::Read;
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                // A browser opens spare connections and sends nothing.
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let mut bytes = [0; 2048];
                let Ok(n @ 1..) = stream.read(&mut bytes) else {
                    continue;
                };
                let request = String::from_utf8_lossy(&bytes[..n]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default();
                let body = if let Some(rest) = path.strip_prefix("/foreign-") {
                    let wait = rest.split('-').next().and_then(|n| n.parse().ok());
                    std::thread::sleep(Duration::from_millis(wait.unwrap_or(0)));
                    // For the next visit, if this one is cut short.
                    observer_page()
                        + "<script>addEventListener('pagehide', () => {
                            if (observed.length) {
                                localStorage.observed = JSON.stringify(observed);
                            }
                        });</script>"
                } else {
                    bridge_tests::html("app")
                };
                // A load that was stopped takes its connection with it.
                use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset};
                match bridge_tests::try_respond(stream, &body) {
                    Err(e)
                        if ![ConnectionAborted, ConnectionReset, BrokenPipe]
                            .contains(&e.kind()) =>
                    {
                        panic!("the server of port {port}: {e}")
                    }
                    _ => {}
                }
            }
        });
        Server {
            port,
            stop,
            thread: Some(thread),
        }
    }

    fn alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Wait until this server's page at `path` has loaded. Nobody would
    /// answer for one whose thread has ended: that fails at once.
    #[track_caller]
    fn wait_loaded(&self, p: &mut Page, path: &str) {
        let id = p.id;
        p.driver.pump_until(WAIT, |d| {
            !self.alive()
                || d.web_view_idle(id) && d.web_view_url(id).is_some_and(|u| u.ends_with(path))
        });
        assert!(self.alive(), "the server of port {} ended", self.port);
        p.wait_loaded(path);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The app posts without a pause while its page goes to a foreign one
/// that records all it can see, with the answer arriving at different
/// moments. The page leaves from its own `onmessage`, so one post is under
/// way then and others wait. Every second round the app also asks for a
/// fragment of its own page once the foreign load has begun, and half of
/// them change the site, so the page's process. The foreign page must never
/// see a key or a message.
#[test]
fn a_foreign_page_never_sees_messages_posted_while_it_loads() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(Some(Rc::new(|_| true)));
    let id = p.id;
    // Two servers: another port is another origin, on the same host too.
    let (server, other) = (Server::new(), Server::new());
    let mut stopped = 0;
    for round in 0..12usize {
        let app = format!("http://127.0.0.1:{}/app-{round}", server.port);
        p.load(app.clone());
        server.wait_loaded(&mut p, &format!("/app-{round}"));
        assert_eq!(p.js("window.__aluminiumDocument.length"), "32");
        let host = if round % 4 < 2 {
            "127.0.0.1"
        } else {
            "localhost"
        };
        let path = format!("/foreign-{}-{round}", [0, 2, 5, 10, 20, 40][round / 2]);
        let foreign = format!("http://{host}:{}{path}", other.port);
        let origin = |url: &str| url::Url::parse(url).unwrap().origin();
        assert_ne!(origin(&app), origin(&foreign));
        // The page leaves with this many messages, all of them posted
        // before it can run its first, and more after that one.
        let last = round + 1;
        p.js(&format!(
            "window.got = 0; aluminium.onmessage = () => {{
                if (++got === {last}) location.href = '{foreign}';
            }}; 'ok'"
        ));
        let before = p.received().len();
        let requests = p.seen.requests.borrow().len();
        let shared = p.driver.session().shared.clone();
        let mut n = 0;
        let mut post = |count: usize| {
            for _ in 0..count {
                super::web_view::post_message(&shared, id, format!("secret {round} {n}"));
                n += 1;
            }
        };
        post(last + 20);
        let mut asked = round % 2 == 0;
        let until = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            // Once the foreign load has begun, whether it has come or not.
            if !asked && p.seen.requests.borrow().len() > requests {
                asked = true;
                p.driver
                    .apply_mutations(vec![
                        Mutation::SetProp {
                            id,
                            prop: Prop::Url(format!("{app}#x")),
                        },
                        Mutation::PostWebMessage {
                            id,
                            message: format!("secret {round} fragment"),
                        },
                    ])
                    .unwrap();
            }
            // One of the two is shown and nothing else is on its way.
            let url = p.url();
            if asked && p.idle() && (url.ends_with(&path) || url.ends_with("#x")) {
                break;
            }
            assert!(
                server.alive() && other.alive(),
                "round {round}: a server ended"
            );
            assert!(
                std::time::Instant::now() < until,
                "round {round}: asked {asked}, idle {}, at {url}",
                p.idle()
            );
            post(3);
            p.driver.pump(Duration::from_millis(1));
        }
        let taken = p.received().len() - before;
        eprintln!(
            "round {round}, {foreign}: {n} posts, the app's page took {taken}, now at {}",
            p.url()
        );
        assert!(taken >= last, "round {round}: the page took {taken}");
        if !p.url().ends_with(&path) {
            // The app's page stayed or came back: go there again.
            assert!(round % 2 == 1, "round {round}: at {}", p.url());
            stopped += 1;
            p.js(&format!("location.href = '{foreign}'; 'ok'"));
        }
        other.wait_loaded(&mut p, &path);
        p.settle(Duration::from_millis(100));
        assert_eq!(p.js("JSON.stringify(observed)"), "[]", "round {round}");
        assert_eq!(p.js("sealed.length"), "4");
        assert_eq!(p.js("window.__aluminiumDocument === '!'"), "true");
        // Nor did it see any if it was here before, and the app's came back.
        assert_eq!(p.js("localStorage.observed || ''"), "", "round {round}");
    }
    eprintln!("the app's page stayed or came back in {stopped} of 6 rounds");
}

/// A page's navigation the app refuses leaves the page there: it gets
/// what the app posts about it.
#[test]
fn a_post_from_a_refusing_policy_reaches_the_page_that_stays() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let sender = Rc::new(RefCell::new(None::<WebViewHandle>));
    let handle = sender.clone();
    let mut p = open(Some(Rc::new(move |_| {
        let handle = handle.borrow();
        assert!(handle.as_ref().unwrap().post_message("refused"));
        false
    })));
    *sender.borrow_mut() = Some(p.handle.clone());
    p.js("setTimeout(() => location.href = 'c.html', 0); 'ok'");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    assert_eq!(p.messages(), ["a:refused"]);
    assert!(p.url().ends_with("/a.html"));
}

/// Posts made before a new `Url` are for the page shown, all of them.
#[test]
fn posts_before_a_new_url_reach_the_page_shown() {
    use bridge_tests::{respond, Browser, Site};
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let id = p.id;
    let site = Site::new();
    let post = |text: &str| Mutation::PostWebMessage {
        id,
        message: text.into(),
    };
    p.driver
        .apply_mutations(vec![
            post("one"),
            post("two"),
            post("three"),
            Mutation::SetProp {
                id,
                prop: Prop::Url(site.url("next")),
            },
            post("four"),
        ])
        .unwrap();
    let pending = site.request(&mut p, "next");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| seen.messages.borrow().len() >= 3));
    assert_eq!(p.messages(), ["a:one", "a:two", "a:three"]);
    respond(pending, &bridge_tests::html("next"));
    p.wait_loaded("/next");
    assert!(p
        .driver
        .pump_until(WAIT, |_| seen.messages.borrow().len() >= 5));
    assert_eq!(p.messages()[3..], ["next", "next:four"]);
}

/// A browser that ends takes no waiting message with it, the one under
/// way included: the page that comes back gets them, in order.
#[test]
fn a_browser_that_ends_leaves_the_queue_for_the_page_that_comes_back() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let id = p.id;
    let shared = p.driver.session().shared.clone();
    for text in ["one", "two", "three"] {
        super::web_view::post_message(&shared, id, text.into());
    }
    // One is under way: its answer needs this thread's message loop.
    assert_eq!(super::web_view::queued(&shared, id), 2);
    assert!(end_browser() > 0, "no browser process");
    assert!(p.driver.pump_until(WAIT, |d| {
        super::web_view::restarts(&d.session().shared, id) > 0
    }));
    p.wait_loaded("a.html");
    assert!(p.driver.pump_until(WAIT, |d| {
        d.page_messages(id)
            .is_some_and(|m| m.last().is_some_and(|m| m == "three"))
    }));
    // The page that ended may have reported the first before it did.
    let received = p.received();
    assert!(received.len() <= 4, "{received:?}");
    assert_eq!(received[received.len() - 3..], ["one", "two", "three"]);
}

#[test]
fn bridge_evaluations_reach_only_the_main_frame() {
    use bridge_tests::{respond, Browser, Site};
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let app = Site::new();
    p.load(app.url("frames"));
    respond(
        app.request(&mut p, "frames"),
        "<!doctype html><link rel=icon href='data:,'><iframe src='/child'></iframe>",
    );
    respond(app.request(&mut p, "child"), &observer_page());
    p.wait_loaded("/frames");
    // Repeat a bind after the child has installed all its observers.
    p.js(
        "chrome.webview.postMessage(''); aluminium.onmessage = m => aluminium.postMessage(m); 'ok'",
    );
    p.post("top");
    let seen = p.seen.clone();
    assert!(p
        .driver
        .pump_until(WAIT, |_| !seen.messages.borrow().is_empty()));
    assert_eq!(p.messages(), ["top"]);
    assert_eq!(p.js("frames[0].sealed.length"), "0");
    assert_eq!(p.js("JSON.stringify(frames[0].observed)"), "[]");
}

#[test]
fn a_strict_content_policy_keeps_the_bridge_and_queue_order() {
    use bridge_tests::{Browser, Site};
    use std::io::Write;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = open(None);
    let app = Site::new();
    p.load(app.url("strict"));
    let mut stream = app.request(&mut p, "strict");
    for n in 0..32 {
        super::web_view::post_message(&p.driver.session().shared, p.id, n.to_string());
    }
    let body =
        "<!doctype html><title>strict</title><script>window.inlineRan = true</script><body>test";
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Security-Policy: script-src 'none'; require-trusted-types-for 'script'; trusted-types 'none'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    drop(stream);
    p.wait_loaded("/strict");
    assert_eq!(p.js("typeof window.inlineRan"), "undefined");
    assert_eq!(p.js("(() => { try { document.body.innerHTML = 'test'; return false } catch (e) { return e instanceof TypeError } })()"), "true");
    p.js("aluminium.postMessage('ready'); 'ok'");
    p.post("last");
    let seen = p.seen.clone();
    let id = p.id;
    assert!(
        p.driver.pump_until(Duration::from_secs(10), |d| {
            !seen.messages.borrow().is_empty() && d.page_messages(id).is_some_and(|m| m.len() >= 33)
        }),
        "page sent {:?}, received {:?}",
        p.messages(),
        p.received()
    );
    let mut expected: Vec<_> = (0..32).map(|n| n.to_string()).collect();
    expected.push("last".into());
    assert_eq!(p.received(), expected);
    assert_eq!(p.messages(), ["ready"]);
}

/// Without navigation downloads, the core refuses the page's request.
/// WebView2 must never start a file or leave the next navigation pending.
#[test]
fn a_download_answer_refuses_the_navigation_before_webview2_starts_a_file() {
    use webview2_com::DownloadStartingEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_4;
    use windows::core::Interface;

    let _serial = serial();
    if !runtime() {
        return;
    }
    const REPORT: &str = "about:blank?report";
    const NEXT: &str = "about:blank?next";
    let mut driver = start(App::new().window(Window::new("Files", || {
        WebView::new("about:blank")
            .on_navigation(|request| {
                if request.url == REPORT {
                    NavigationAnswer::Download
                } else {
                    NavigationAnswer::Allow
                }
            })
            .into()
    })));
    let id = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(id, WAIT).unwrap();
    let web: ICoreWebView2_4 = super::web_view::webview(&driver.session().shared, id)
        .unwrap()
        .cast()
        .unwrap();
    let started = Rc::new(std::cell::Cell::new(false));
    let flag = started.clone();
    let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
        flag.set(true);
        if let Some(args) = args {
            // SAFETY: live arguments on the WebView2 thread. Even a failing
            // test must not write to the user's Downloads folder.
            unsafe { args.SetCancel(true)? };
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: the controller and handler belong to this thread.
    unsafe { web.add_DownloadStarting(&handler, &mut token).unwrap() };
    driver.web_navigate(id, REPORT).unwrap();
    assert!(
        driver.pump_until(WAIT, |d| d.web_view_navigations_refused(id) == 1
            && d.web_view_idle(id))
    );
    assert_eq!(driver.web_view_url(id).as_deref(), Some("about:blank"));
    driver.web_navigate(id, NEXT).unwrap();
    assert!(
        driver.pump_until(WAIT, |d| d.web_view_url(id).as_deref() == Some(NEXT)
            && d.web_view_idle(id))
    );
    assert!(!started.get());
    // SAFETY: remove the registration made above on this thread.
    unsafe { web.remove_DownloadStarting(token).unwrap() };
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
        let p = declared_document(DATA);
        assert!(!p.seen.titles.borrow().iter().any(|title| title == DATA));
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

#[test]
fn a_granted_data_document_recovers_after_process_exit() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = declared_document(DATA);
    let id = p.id;
    for (i, message) in ["renderer", "browser"].into_iter().enumerate() {
        let before = super::web_view::restarts(&p.driver.session().shared, id);
        if i == 0 {
            assert!(super::web_view::crash_page(&p.driver.session().shared, id));
        } else {
            assert!(end_browser() > 0);
        }
        assert!(p.driver.pump_until(WAIT, |d| {
            super::web_view::restarts(&d.session().shared, id) > before
        }));
        // Post before pumping the replacement load to completion.
        super::web_view::post_message(&p.driver.session().shared, id, message.into());
        p.wait_loaded(DATA);
        assert_eq!(p.js("location.href"), DATA);
        p.js(&format!("aluminium.postMessage('{message}'); 'ok'"));
        let seen = p.seen.clone();
        assert!(
            p.driver.pump_until(Duration::from_secs(10), |d| {
                seen.messages.borrow().len() >= i + 2
                    && d.page_messages(id).is_some_and(|m| m.len() >= i + 2)
            }),
            "after {message} exit: requests {:?}, page sent {:?}, received {:?}",
            p.seen.requests.borrow(),
            p.messages(),
            p.received()
        );
        assert!(p.seen.requests.borrow().is_empty());
        p.seen.navigated.borrow_mut().clear();
    }
    assert_eq!(p.messages(), ["from page", "renderer", "browser"]);
    assert_eq!(p.received(), ["from app", "renderer", "browser"]);
}

/// Chromium lets no page load a top-level `data:` URL, its own included:
/// the page's reload commits nothing. The document stays, with its grant,
/// and the app's own reload brings it back with one.
#[test]
fn a_data_page_cannot_reload_itself_and_keeps_its_grant() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let mut p = declared_document(DATA);
    p.js("window.first = window.__aluminiumDocument; \
         setTimeout(() => { location.reload(); window.reloaded = true; }, 0); 'ok'");
    let seen = p.seen.clone();
    let committed = p.driver.pump_until(Duration::from_secs(3), |_| {
        !seen.navigated.borrow().is_empty()
    });
    eprintln!(
        "the page's reload: asked {:?}, failures {}",
        seen.requests.borrow(),
        p.driver.web_view_failures_reported(p.id)
    );
    assert!(!committed, "the page's own reload of a data: URL committed");
    assert!(p.idle(), "nothing is loading");
    assert_eq!(
        p.js("window.reloaded && window.first === window.__aluminiumDocument"),
        "true"
    );
    exchange(&mut p, "still here", "still bound");

    p.reload();
    assert!(p.driver.pump_until(Duration::from_secs(10), |_| {
        seen.navigated.borrow().iter().any(|url| url == DATA)
    }));
    p.wait_loaded(DATA);
    assert_eq!(p.js("typeof window.first"), "undefined", "a new document");
    exchange(&mut p, "again", "bound again");
}

/// One more message each way.
fn exchange(p: &mut Page, up: &str, down: &'static str) {
    use bridge_tests::Browser;
    let (sent, received) = (p.messages().len(), p.received().len());
    p.js(&format!("aluminium.postMessage('{up}'); 'ok'"));
    p.post(down);
    let seen = p.seen.clone();
    let id = p.id;
    assert!(
        p.driver.pump_until(Duration::from_secs(5), |d| {
            seen.messages.borrow().len() > sent
                && d.page_messages(id).is_some_and(|m| m.len() > received)
        }),
        "page sent {:?}, received {:?}, asked {:?}, failures {}",
        p.messages(),
        p.received(),
        p.seen.requests.borrow(),
        p.driver.web_view_failures_reported(id)
    );
    assert_eq!(p.messages()[sent..], [up]);
    assert_eq!(p.received()[received..], [down]);
}

#[test]
fn a_declared_blank_page_exchanges_messages_until_it_reloads() {
    use bridge_tests::Browser;
    let _serial = serial();
    if !runtime() {
        return;
    }
    let address = "about:blank";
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


thread_local! {
    /// Above zero: presses are the system's own mouse input.
    static REAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn proof(real: bool) {
    use bridge_tests::{Browser, Site};
    use std::io::Write;
    let _serial = serial();
    if !runtime() {
        return;
    }
    for answer in [
        "HTTP/1.1 204 No Content",
        "HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=\"aluminium-test.txt\"\r\nContent-Type: application/octet-stream\r\nContent-Length: 0",
    ] {
        let mut p = open(Some(Rc::new(|_| true)));
        let shared = p.driver.session().shared.clone();
        super::web_view::devtools(&shared, p.id, "Page.setDownloadBehavior", r#"{"behavior":"deny"}"#);
        let _first = bridge_tests::show_first(&mut p);
        let second = Site::new();
        p.load(second.url("empty"));
        let mut response = second.request(&mut p, "empty");
        p.post("waiting");
        if real {
            // As a user has it: the window in front, the pointer on the button.
            use windows::Win32::Foundation::RECT;
            use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetWindowRect, SetCursorPos, GA_ROOT};
            let hwnd = p.driver.hwnd(nth(&p.driver, WidgetKind::Button, 0)).unwrap();
            let mut r = RECT::default();
            unsafe {
                super::driver_front::bring_to_front(GetAncestor(hwnd, GA_ROOT));
                GetWindowRect(hwnd, &mut r).unwrap();
                SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2).unwrap();
            }
            p.driver.pump(Duration::from_millis(50));
            REAL.with(|r| r.set(1));
        }
        write!(response, "{answer}\r\nConnection: close\r\n\r\n").unwrap();
        drop(response);
        let id = p.id;
        assert!(p.driver.pump_until(WAIT, |d| d.web_view_idle(id)));
        // At once, as the test does, and for the half second after.
        for _ in 0..8 {
            p.post("after");
            p.driver.pump(Duration::from_millis(20));
        }
        REAL.with(|r| r.set(0));
    }
}

#[test]
fn an_own_load_proof_00_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_01_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_02_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_03_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_04_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_05_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_06_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_07_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_08_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_09_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_10_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_11_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_12_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_13_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_14_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_15_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_16_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_17_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_18_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_19_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_20_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_21_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_22_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_23_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_24_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_25_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_26_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_27_real() {
    proof(true);
}

#[test]
fn an_own_load_proof_28_driver() {
    proof(false);
}

#[test]
fn an_own_load_proof_29_real() {
    proof(true);
}

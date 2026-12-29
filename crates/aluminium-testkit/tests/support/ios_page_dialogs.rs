//! A page's `alert`, `confirm` and `prompt` on the UIKit backend, run after
//! the `web-view` and `web-view-failure` scenarios in the simulator. WebKit ends the process if a
//! dialog's completion block is dropped without a call or called twice, so
//! every case here checks that too.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{HeuristicMeasurer, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_mobile::{IosTestDriver, PageDialogSnapshot};
use aluminium_testkit::visual::Image;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSString, NSURL};
use objc2_ui_kit::{UIContentSizeCategoryAccessibilityLarge, UIContentSizeCategoryLarge};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);
const WINDOW: WindowId = WindowId(1);
const OFFER: &str = "Prevent this page from showing more dialogs";

/// A request for `/held` is waiting: false lets it go.
static HELD: AtomicBool = AtomicBool::new(false);

/// The address of a server on the loopback interface that answers every
/// request with an empty page.
fn site(host: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            // Each on its own: WebKit opens connections it does not use yet.
            std::thread::spawn(move || {
                let mut request = [0; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                if request[..read].starts_with(b"GET /held") {
                    HELD.store(true, Ordering::SeqCst);
                    while HELD.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 14\r\n\
                  Connection: close\r\n\r\n<p>A page</p>\n",
                );
            });
        }
    });
    format!("http://{host}:{port}")
}

extern "C" {
    fn kill(process: i32, signal: i32) -> i32;
}

/// How a page goes while its view's window has a dialog.
#[derive(Clone, Copy, Debug)]
enum End {
    Process,
    View,
}

struct Page {
    driver: IosTestDriver,
    id: WidgetId,
    /// The web view below it, for [`Page::open_two`].
    other: Option<WidgetId>,
    url: Signal<String>,
    there: Signal<bool>,
    hidden: Signal<bool>,
    presses: Signal<u32>,
    /// What the app does when its "Change" button is pressed.
    action: Rc<RefCell<Box<dyn FnMut()>>>,
}

impl Page {
    #[track_caller]
    fn open(address: &str) -> Self {
        Self::open_with(address, None)
    }

    /// One web view with a page of `address`, and one with a page of `other`.
    #[track_caller]
    fn open_two(address: &str, other: &str) -> (Self, WidgetId) {
        let mut page = Self::open_with(address, Some(other.to_owned()));
        let id = page.other.expect("a second web view");
        page.wait_loaded_in(id, other);
        (page, id)
    }

    #[track_caller]
    fn open_with(address: &str, other: Option<String>) -> Self {
        let hidden = signal(false);
        let (url, there) = (signal(address.to_owned()), signal(true));
        let presses = signal(0);
        let action: Rc<RefCell<Box<dyn FnMut()>>> = Rc::new(RefCell::new(Box::new(|| {})));
        let run = action.clone();
        let app = App::new().window(Window::new("Page", move || {
            let run = run.clone();
            let other = other.clone();
            let page = Column::new()
                .child(
                    Button::new("Press")
                        .role(ButtonRole::Default)
                        .on_click(move || presses.update(|n| *n += 1)),
                )
                .child(Button::new("Change").on_click(move || (run.borrow_mut())()))
                .child(show(
                    move || there.get(),
                    move || {
                        let web = WebView::new(move || url.get()).grow();
                        let page = Column::new().child(web).grow();
                        page.hidden(move || hidden.get()).into()
                    },
                ));
            match other {
                Some(other) => page.child(WebView::new(other).grow()).into(),
                None => page.into(),
            }
        }));
        let driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
        let mut web = driver.widget_ids();
        web.retain(|&id| driver.snapshot(id).unwrap().kind == WidgetKind::WebView);
        web.sort_by(|&a, &b| {
            let top = |id| driver.snapshot(id).unwrap().frame.y;
            top(a).total_cmp(&top(b))
        });
        let id = web[0];
        let mut page = Self {
            driver,
            id,
            other: web.get(1).copied(),
            url,
            there,
            hidden,
            presses,
            action,
        };
        page.wait_loaded(address);
        page
    }

    #[track_caller]
    fn wait_loaded(&mut self, address: &str) {
        self.wait_loaded_in(self.id, address);
    }

    #[track_caller]
    fn wait_loaded_in(&mut self, id: WidgetId, address: &str) {
        assert!(
            self.driver.pump_until(WAIT, |d| {
                d.web_view_url(id)
                    .is_some_and(|url| url.starts_with(address))
                    && d.web_view_loading(id) == Some(false)
            }),
            "{address} did not load: at {:?}, loading {:?}",
            self.driver.web_view_url(id),
            self.driver.web_view_loading(id)
        );
    }

    fn js(&mut self, script: &str) -> String {
        self.js_in(self.id, script)
    }

    #[track_caller]
    fn js_in(&mut self, id: WidgetId, script: &str) -> String {
        self.driver.evaluate_js(id, script, WAIT).unwrap()
    }

    /// Have the page of `id` evaluate `script`, which opens a dialog.
    fn request(&mut self, id: WidgetId, script: &str) {
        self.js_in(
            id,
            &format!(
                "window.said = 'waiting', \
                 setTimeout(() => window.said = String({script}), 0), 'ok'"
            ),
        );
    }

    /// Have the page evaluate `script`, and wait for the dialog it opens.
    #[track_caller]
    fn ask(&mut self, script: &str) -> PageDialogSnapshot {
        self.ask_in(self.id, script)
    }

    #[track_caller]
    fn ask_in(&mut self, id: WidgetId, script: &str) -> PageDialogSnapshot {
        self.request(id, script);
        assert!(
            self.driver
                .pump_until(WAIT, |d| d.page_dialog(WINDOW).is_some()),
            "no dialog for {script}"
        );
        self.driver.page_dialog(WINDOW).unwrap()
    }

    /// Have the web view show a page of `address`, which needs no server.
    #[track_caller]
    fn become_page_of(&mut self, address: &str) {
        let view = self.driver.view(self.id).unwrap();
        let (page, base) = (
            NSString::from_str("<p>A page</p>"),
            NSString::from_str(address),
        );
        let base = NSURL::URLWithString(&base).unwrap();
        // SAFETY: WKWebView's method; it returns an object or nil.
        let _: Option<Retained<AnyObject>> =
            unsafe { msg_send![&view, loadHTMLString: &*page, baseURL: &*base] };
        self.wait_loaded(address);
    }

    /// Accessibility Large, or the default text size, for the window.
    fn set_large_text(&mut self, large: bool) {
        let window = self.driver.view(self.id).unwrap().window().unwrap();
        // SAFETY: UIKit's constants, and its methods from iOS 17 on.
        unsafe {
            let size = match large {
                true => UIContentSizeCategoryAccessibilityLarge,
                false => UIContentSizeCategoryLarge,
            };
            let traits: Retained<AnyObject> = msg_send![&window, traitOverrides];
            let _: () = msg_send![&traits, setPreferredContentSizeCategory: size];
        }
    }

    /// Until a dialog has arrived.
    fn settle(&mut self) {
        self.run_for(Duration::from_secs(1));
    }

    fn run_for(&mut self, time: Duration) {
        let end = Instant::now() + time;
        self.driver.pump_until(WAIT, |_| Instant::now() > end);
    }

    /// Press `button`; what the script came to.
    fn answer(&mut self, button: &str, text: Option<&str>) -> String {
        self.answer_in(self.id, button, text)
    }

    fn answer_in(&mut self, id: WidgetId, button: &str, text: Option<&str>) -> String {
        self.driver
            .answer_page_dialog(WINDOW, button, text)
            .unwrap();
        self.js_in(id, "window.said")
    }

    /// Have the app run `change`.
    fn change(&mut self, change: impl FnMut() + 'static) {
        *self.action.borrow_mut() = Box::new(change);
        let button = self.button("Change");
        self.driver.perform(button, NativeAction::Click);
    }

    fn button(&self, title: &str) -> WidgetId {
        let ids = self.driver.widget_ids();
        let button = ids.into_iter().find(|&id| {
            let widget = self.driver.snapshot(id);
            widget.is_some_and(|w| w.text.as_deref() == Some(title))
        });
        button.unwrap()
    }

    /// End the page of the first web view: its process, or the view.
    fn end(&mut self, end: End) {
        match end {
            End::Process => {
                let process = |id| {
                    let view = self.driver.view(id).unwrap();
                    // SAFETY: a getter of WKWebView's, in tests only.
                    let process: i32 = unsafe { msg_send![&view, _webProcessIdentifier] };
                    process
                };
                let mine = process(self.id);
                assert!(mine > 0 && Some(mine) != self.other.map(process));
                // SAFETY: ends a process WebKit started for this app.
                assert_eq!(unsafe { kill(mine, 9) }, 0);
            }
            End::View => {
                let there = self.there;
                self.change(move || there.set(false));
            }
        }
    }

    /// Give the page of the first web view the focus, as a touch would.
    #[track_caller]
    fn focus_page(&mut self) {
        let view = self.driver.view(self.id).unwrap();
        // SAFETY: UIResponder's method, on the main thread.
        let _: bool = unsafe { msg_send![&view, becomeFirstResponder] };
        assert!(self.driver.page_has_focus());
    }

    #[track_caller]
    fn wait_uncovered(&mut self) {
        assert!(
            self.driver.pump_until(WAIT, |d| {
                d.page_dialog(WINDOW).is_none() && !d.is_covered(WINDOW)
            }),
            "still up: {:?}",
            self.driver.page_dialog(WINDOW)
        );
    }
}

pub fn run() {
    answers();
    a_changed_or_long_default();
    the_third_offers_to_stop();
    going_away();
    taken_down_by_uikit(End::Process);
    taken_down_by_uikit(End::View);
    a_long_wait_for_its_turn();
    focus();
    a_rebuild_moves_what_the_user_is_in();
}

/// How a dialog says who asks: after another scenario, for the time it takes.
pub fn run_who_asks() {
    who_asks_stays_in_sight();
    hosts_are_shown_whole();
    marks_stay_off_who_asks();
}

/// A message of any length leaves who asks above the field, which has the
/// focus, in a small window half under the keyboard too.
fn who_asks_stays_in_sight() {
    let site = site("127.0.0.1");
    let mut page = Page::open(&site);
    page.ask("prompt('Short')");
    let up = |d: &IosTestDriver| d.keyboard_top(WINDOW).is_some();
    assert!(page.driver.pump_until(WAIT, up), "no keyboard");
    let keyboard = page.driver.keyboard_top(WINDOW).unwrap();
    page.answer("Cancel", None);
    page.wait_uncovered();
    // The third of them has the offer to stop, and so the most buttons.
    for (width, height, text) in [
        (400.0, 500.0, "'word '.repeat(1000)"),
        (844.0, 390.0, r"'line\n'.repeat(1000)"),
        (400.0, 500.0, r"'line\n'.repeat(1000)"),
        (844.0, 390.0, "'word '.repeat(1000)"),
    ] {
        page.driver.resize_window(WINDOW, width, height).unwrap();
        page.driver.move_window(WINDOW, keyboard + 200.0 - height);
        let shown = page.ask(&format!("prompt({text}, 'text')"));
        assert!(shown.message.ends_with(&format!("\n\nAsked by\n{site}")));
        // And scrolled to its field.
        page.settle();
        assert_eq!(
            (
                page.driver.page_dialog_origin_in_sight(WINDOW),
                up(&page.driver)
            ),
            (Some(true), true),
            "{text} at {width} x {height}"
        );
        assert_eq!(page.answer("OK", None), "text");
        page.wait_uncovered();
    }
}

/// Both places show the whole host that asks, on several lines, and whole
/// labels of its end if even that is not enough. The buttons stay in reach.
fn hosts_are_shown_whole() {
    let mut page = Page::open(&site("127.0.0.1"));
    page.ask("prompt('Short')");
    let up = |d: &IosTestDriver| d.keyboard_top(WINDOW).is_some();
    assert!(page.driver.pump_until(WAIT, up), "no keyboard");
    let keyboard = page.driver.keyboard_top(WINDOW).unwrap();
    page.answer("Cancel", None);
    page.wait_uncovered();
    let [a, b, c, d] = [("a", 63), ("b", 63), ("c", 63), ("d", 61)].map(|(x, n)| x.repeat(n));
    let long = format!("https://{a}.{b}.{c}.{d}");
    let many = format!("https://{}evil.test", "bank.example.".repeat(18));
    for large in [false, true] {
        page.set_large_text(large);
        for address in [
            "https://evilabank.example",
            "https://login-mybank.example",
            "https://evil-firstbank.example",
            "https://xn--mybnk-xqa.example",
            "https://[2001:db8:1234:5678:9abc:def0:1111:2222]:8443",
            &long,
            &many,
        ] {
            page.become_page_of(address);
            for (width, height) in [(400.0, 500.0), (844.0, 390.0), (400.0, 700.0)] {
                if height > 600.0 && !(large && address.contains("evil")) {
                    continue;
                }
                page.driver.resize_window(WINDOW, width, height).unwrap();
                page.driver.move_window(WINDOW, keyboard + 200.0 - height);
                let shown = page.ask(r"prompt('line\n'.repeat(1000))");
                let line = shown.message.split("\n\nAsked by\n").last().unwrap();
                for text in [&*shown.title, line] {
                    let text = text.replace('\n', "");
                    match text.split_once('…') {
                        None => assert_eq!(text, address),
                        Some((scheme, end)) => {
                            assert!(address.len() > 200, "{text}");
                            assert_eq!(scheme, "https://");
                            assert!(end.starts_with('.') && end.matches('.').count() >= 3);
                            assert!(address.ends_with(end), "{text}");
                        }
                    }
                }
                // It arrives, and scrolls to its field when the keyboard comes.
                page.driver.pump_until(WAIT, |d| {
                    up(d) && d.page_dialog_origin_end_in_sight(WINDOW) == Some(true)
                });
                page.run_for(Duration::from_millis(300));
                let what = format!("{line:?} at {width} x {height}, large: {large}");
                let driver = &page.driver;
                assert!(up(driver));
                assert_eq!(
                    driver.page_dialog_buttons_in_reach(WINDOW),
                    Some(true),
                    "{what}"
                );
                assert_eq!(
                    driver.page_dialog_origin_end_in_sight(WINDOW),
                    Some(true),
                    "{what}"
                );
                // Three labels or an IP address can take more lines than there
                // is space for.
                let space = if height < 450.0 { 1 } else { 4 };
                if line.lines().count() <= space {
                    assert_eq!(
                        driver.page_dialog_origin_in_sight(WINDOW),
                        Some(true),
                        "{what}"
                    );
                } else {
                    assert!(address == long || address.contains('['), "{what}");
                }
                if address.contains("evil-firstbank") {
                    // The text is large only where there is space for it.
                    assert_eq!(line.contains('\n'), height > 600.0, "{what}");
                }
                assert_eq!(page.answer("Cancel", None), "null");
                page.wait_uncovered();
            }
        }
    }
}

/// However many marks a page stacks on a character, the lines that say who
/// asks look the same.
fn marks_stay_off_who_asks() {
    let pictures = |marks: &str| {
        let mut page = Page::open(&site("127.0.0.1"));
        // The same address for all, without a port that differs.
        page.become_page_of("https://page.test");
        page.ask(&format!("prompt(('x' + {marks} + ' ').repeat(9))"));
        page.settle();
        let pictures = [true, false].map(|title| {
            let png = page.driver.page_dialog_origin_picture(WINDOW, title);
            Image::from_png(&png.unwrap()).unwrap()
        });
        page.answer("Cancel", None);
        pictures
    };
    let clean = pictures("''");
    assert!(clean.iter().all(|picture| !picture.is_blank()));
    let marks = [
        r"'\u0300'.repeat(200)",
        r"'\u0316'.repeat(200)",
        r"'\u0300\u200d'.repeat(200)",
        r"'\u20dd'.repeat(200)",
        r"'\u0489'.repeat(200)",
        // On a letter that has two already.
        r"'\u01fa' + '\u0301'.repeat(200)",
        r"'X' + '\u0301'.repeat(200)",
    ];
    for marks in marks {
        let marked = pictures(marks);
        for (clean, marked) in clean.iter().zip(&marked) {
            assert_eq!((clean.width, clean.height), (marked.width, marked.height));
            let pairs = clean.pixels.iter().zip(&marked.pixels);
            // The glass around the text is not always the same.
            let other = pairs.filter(|(a, b)| a.abs_diff(**b) > 24).count();
            assert_eq!(other, 0, "{marks} drawn over who asks");
        }
    }
}

/// UIKit takes a dialog down with the menu below it, which is of another web
/// view, and tells nobody.
fn taken_down_by_uikit(end: End) {
    let (mut page, other) = Page::open_two(&site("127.0.0.1"), &site("127.0.0.1"));
    page.js(
        "(() => { const file = document.createElement('input'); file.type = 'file'; \
         document.body.append(file); file.click(); return 'ok'; })()",
    );
    assert!(
        page.driver.pump_until(WAIT, |d| d.is_covered(WINDOW)),
        "no file menu"
    );
    page.ask_in(other, "confirm('Over the menu')");
    // UIKit takes down none that is still arriving.
    page.settle();
    page.end(end);
    // After its process, the menu can stay up: WebKit dismissed only what was
    // over it.
    assert!(
        page.driver
            .pump_until(WAIT, |d| d.page_dialog(WINDOW).is_none()),
        "{end:?}"
    );
    assert_eq!(page.js_in(other, "window.said"), "false", "{end:?}");
    page.ask_in(other, "confirm('Next')");
    assert_eq!(page.answer_in(other, "OK", None), "true");
}

/// However long another one was up before it, a dialog is shown.
fn a_long_wait_for_its_turn() {
    let (mut page, other) = Page::open_two(&site("127.0.0.1"), &site("127.0.0.1"));
    page.ask("confirm('First')");
    page.request(other, "confirm('Second')");
    let waited = Instant::now() + Duration::from_secs(6);
    page.driver.pump_until(WAIT, |_| Instant::now() > waited);
    assert_eq!(page.driver.page_dialog(WINDOW).unwrap().message, "First");
    // Its alert is then still on its way out.
    page.end(End::Process);
    let second = |d: &IosTestDriver| d.page_dialog(WINDOW).is_some_and(|d| d.message == "Second");
    assert!(page.driver.pump_until(WAIT, second), "never shown");
    assert_eq!(page.answer_in(other, "OK", None), "true");
}

fn focus() {
    let mut page = Page::open(&site("127.0.0.1"));
    let press = page.button("Press");
    page.driver.perform(press, NativeAction::Focus);
    // At once, before the backend has heard that the page took it.
    page.focus_page();
    page.driver.perform(press, NativeAction::Focus);
    assert!(!page.driver.page_has_focus());

    page.focus_page();
    let hidden = page.hidden;
    page.change(move || hidden.set(true));
    assert!(
        page.driver.pump_until(WAIT, |d| !d.page_has_focus()),
        "a hidden page has the focus"
    );
}

/// A `Dyn` builds its rows again, in another order, with others around them: a
/// field keeps its composition and the focus, and a web view its page, the
/// page's focus and its dialog.
fn a_rebuild_moves_what_the_user_is_in() {
    let step = signal(0);
    let address = site("127.0.0.1");
    let url = address.clone();
    let app = App::new().window(Window::new("Moves", move || {
        let url = url.clone();
        Dyn::new(move || {
            let names: &[&str] = match step.get() {
                0 => &["field", "a", "page"],
                1 => &["page", "a", "field"],
                2 => &["new", "field", "page"],
                3 => &["page", "new", "field", "a"],
                _ => &["field", "page"],
            };
            let rows = names.iter().map(|&name| {
                let row: View = match name {
                    "field" => TextInput::new().into(),
                    "page" => WebView::new(url.clone()).grow().into(),
                    _ => Button::new(name).into(),
                };
                row.key(name)
            });
            rows.fold(Column::new(), Column::child).grow().into()
        })
        .into()
    }));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let only = |driver: &IosTestDriver, kind| {
        let mut ids = driver.widget_ids();
        ids.retain(|&id| driver.snapshot(id).unwrap().kind == kind);
        assert_eq!(ids.len(), 1);
        ids[0]
    };
    let field = only(&driver, WidgetKind::TextInput);
    let web = only(&driver, WidgetKind::WebView);
    let loaded = |d: &IosTestDriver| {
        let at = d.web_view_url(web);
        at.is_some_and(|url| url.starts_with(&address)) && d.web_view_loading(web) == Some(false)
    };
    assert!(driver.pump_until(WAIT, loaded));
    driver
        .evaluate_js(web, "window.kept = 'kept'", WAIT)
        .unwrap();
    let rebuild = |driver: &mut IosTestDriver, to| {
        let before = driver.view(web).unwrap();
        step.set(to);
        driver.pump(Duration::from_millis(300));
        assert_eq!(only(driver, WidgetKind::TextInput), field, "step {to}");
        assert_eq!(only(driver, WidgetKind::WebView), web, "step {to}");
        assert_eq!(driver.view(web).unwrap(), before, "step {to}");
        // What a screen reader goes by.
        let parent = before.superview().unwrap();
        let mut ids = driver.widget_ids();
        ids.retain(|&id| driver.view(id).unwrap().superview().as_ref() == Some(&parent));
        let place = |id: WidgetId| {
            let view = driver.view(id).unwrap();
            parent.subviews().iter().position(|v| v == view).unwrap()
        };
        ids.sort_by_key(|&id| place(id));
        let tops: Vec<_> = ids
            .iter()
            .map(|&id| driver.snapshot(id).unwrap().frame.y)
            .collect();
        assert!(tops.is_sorted(), "step {to}: {tops:?}");
    };

    driver.perform(field, NativeAction::Focus);
    driver.compose_text(field, "ni").unwrap();
    for to in [1, 2, 3, 0, 4, 1] {
        rebuild(&mut driver, to);
        assert!(driver.view(field).unwrap().isFirstResponder(), "step {to}");
        let text = driver.snapshot(field).unwrap().text;
        assert_eq!(text.as_deref(), Some("ni"), "step {to}");
    }
    // Fails if the text is not provisional any more.
    driver.cancel_composition(field).unwrap();
    let text = driver.snapshot(field).unwrap().text;
    assert_eq!(text.unwrap_or_default(), "");

    let view = driver.view(web).unwrap();
    // SAFETY: UIResponder's method, on the main thread.
    let _: bool = unsafe { msg_send![&view, becomeFirstResponder] };
    for to in [2, 3, 0, 4, 1] {
        rebuild(&mut driver, to);
        assert!(driver.page_has_focus(), "step {to}");
    }
    let ask = "setTimeout(() => window.said = String(confirm('Sure?')), 0), 'ok'";
    driver.evaluate_js(web, ask, WAIT).unwrap();
    let up = |d: &IosTestDriver| d.page_dialog(WINDOW).is_some();
    assert!(driver.pump_until(WAIT, up));
    for to in [2, 3, 0] {
        rebuild(&mut driver, to);
        assert!(up(&driver), "step {to}");
    }
    driver.answer_page_dialog(WINDOW, "OK", None).unwrap();
    let said = driver.evaluate_js(web, "window.said + window.kept", WAIT);
    assert_eq!(said.unwrap(), "truekept");
}

fn answers() {
    let site = site("127.0.0.1");
    let mut page = Page::open(&site);
    let shown = page.ask("alert('Notice')");
    assert_eq!(
        shown,
        PageDialogSnapshot {
            title: site.clone(),
            message: "Notice".into(),
            field: None,
            buttons: vec!["OK".into()],
        }
    );
    // The window's keys are the dialog's.
    page.driver.key_press(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(page.presses.get_untracked(), 0);
    assert_eq!(page.answer("OK", None), "undefined");
    page.wait_uncovered();
    page.driver.key_press(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(page.presses.get_untracked(), 1);

    let shown = page.ask(r"confirm('a\u202eb\ud800')");
    assert_eq!(shown.message, "ab\u{fffd}");
    assert_eq!(shown.buttons, ["OK", "Cancel"]);
    assert_eq!(page.answer("OK", None), "true");

    // The app loads the page again, which begins a new row.
    let again = format!("{site}/again");
    let (url, next) = (page.url, again.clone());
    page.change(move || url.set(next.clone()));
    page.wait_loaded(&again);
    page.ask("confirm('Sure?')");
    assert_eq!(page.answer("Cancel", None), "false");
    let shown = page.ask("prompt('Name', 'Ada')");
    assert_eq!(shown.field, Some(("Ada".into(), true)));
    assert_eq!(page.answer("Cancel", None), "null");
}

fn a_changed_or_long_default() {
    let mut page = Page::open(&site("127.0.0.1"));
    // Shown in one line and without half a character, given back whole.
    let shown = page.ask(r"prompt('Edit', 'a\nb\udc00') === 'a\nb\udc00'");
    assert_eq!(shown.field, Some(("a⏎b\u{fffd}".into(), true)));
    assert_eq!(page.answer("OK", None), "true");
    page.ask("prompt('Edit', 'before')");
    assert_eq!(page.answer("OK", Some("after")), "after");
    drop(page);

    let mut page = Page::open(&site("127.0.0.1"));
    let shown = page.ask(
        "(() => { const long = 'x'.repeat(100000); \
         return prompt('m'.repeat(3000), long) === long; })()",
    );
    let (text, editable) = shown.field.unwrap();
    assert_eq!((text.len(), editable), (2048, false));
    assert!(shown.message.starts_with(&"m".repeat(2048)));
    assert!(shown.message.contains(
        "\n… 952 more characters not shown\n\
         Default is read-only. 97952 more characters not shown.\n\nAsked by\nhttp://127.0.0.1:"
    ));

    assert_eq!(page.answer("OK", None), "true");
}

fn the_third_offers_to_stop() {
    let mut page = Page::open(&site("127.0.0.1"));
    for _ in 0..2 {
        assert_eq!(page.ask("alert('Again')").buttons, ["OK"]);
        page.answer("OK", None);
    }
    let shown = page.ask("confirm('Again')");
    assert_eq!(shown.buttons, ["OK", "Cancel", OFFER]);
    assert_eq!(page.answer(OFFER, None), "false");
    assert_eq!(
        page.js("JSON.stringify([alert('No'), confirm('No'), prompt('No')])"),
        "[null,false,null]"
    );
    // Not the page's own way out of it, but the app's.
    page.js("setTimeout(() => location.assign('/other'), 0), 'ok'");
    let id = page.id;
    assert!(page.driver.pump_until(WAIT, |d| {
        d.web_view_url(id)
            .is_some_and(|url| url.ends_with("/other"))
            && d.web_view_loading(id) == Some(false)
    }));
    assert_eq!(page.js("String(confirm('No'))"), "false");
    let (url, next) = (page.url, site("127.0.0.1"));
    let address = next.clone();
    page.change(move || url.set(next.clone()));
    page.wait_loaded(&address);
    assert_eq!(page.ask("confirm('New')").buttons, ["OK", "Cancel"]);
    assert_eq!(page.answer("OK", None), "true");
}

/// Whatever a dialog belongs to can go before the user answers it.
fn going_away() {
    // The page's own next one, asked for before the dialog came. Of another
    // site, so that it needs nothing of this one, which waits for the answer.
    let mut page = Page::open(&site("127.0.0.1"));
    let next = format!("{}/held", site("localhost"));
    page.js(&format!(
        "setTimeout(() => location.assign('{next}'), 0), 'ok'"
    ));
    let held = |_: &IosTestDriver| HELD.load(Ordering::SeqCst);
    assert!(page.driver.pump_until(WAIT, held));
    page.ask("prompt('Before', 'text')");
    HELD.store(false, Ordering::SeqCst);
    page.wait_uncovered();
    page.wait_loaded(&next);
    page.ask("confirm('After')");
    assert_eq!(page.answer("OK", None), "true");

    // The app's next page does not wait for the answer.
    page.ask("confirm('Stay?')");
    let (url, next) = (page.url, site("127.0.0.1"));
    let address = next.clone();
    page.change(move || url.set(next.clone()));
    page.wait_loaded(&address);
    page.wait_uncovered();
    page.ask("confirm('New')");
    assert_eq!(page.answer("OK", None), "true");

    // The view, while the dialog is still arriving.
    page.ask("confirm('Gone')");
    let there = page.there;
    page.change(move || there.set(false));
    page.wait_uncovered();
    drop(page);

    // The window, with its app.
    let mut page = Page::open(&site("127.0.0.1"));
    page.ask("alert('Gone')");
    drop(page);
}

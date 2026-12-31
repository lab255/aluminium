//! A page's `alert`, `confirm` and `prompt` on the UIKit backend, run after
//! the `web-view` and `web-view-failure` scenarios in the simulator. WebKit ends the process if a
//! dialog's completion block is dropped without a call or called twice, so
//! every case here checks that too.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{HeuristicMeasurer, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_mobile::{IosTestDriver, PageDialogPlaces, PageDialogSnapshot, PromptInput};
use aluminium_testkit::visual::Image;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, Message};
use objc2_foundation::{NSNotificationCenter, NSPoint, NSRange, NSString, NSURL};
use objc2_ui_kit::{
    UIContentSizeCategory, UIContentSizeCategoryAccessibilityExtraExtraExtraLarge,
    UIContentSizeCategoryAccessibilityLarge, UIContentSizeCategoryLarge,
    UISceneDidActivateNotification, UISceneWillDeactivateNotification, UITextField, UIView,
    UIViewController,
};
use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);
/// How often a dialog's place is looked at.
const LOOK: Duration = Duration::from_millis(50);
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

    /// Set the text size for the window.
    fn set_text_size(&mut self, size: &UIContentSizeCategory) {
        let window = self.driver.view(self.id).unwrap().window().unwrap();
        // SAFETY: UIKit's methods from iOS 17 on.
        unsafe {
            let traits: Retained<AnyObject> = msg_send![&window, traitOverrides];
            let _: () = msg_send![&traits, setPreferredContentSizeCategory: size];
        }
    }

    /// Until the dialog has arrived. UIKit takes none down before.
    #[track_caller]
    fn wait_arrived(&mut self) {
        assert!(
            self.driver
                .pump_until(WAIT, |d| d.page_dialog_arrived(WINDOW)),
            "still arriving: {:?}",
            self.driver.page_dialog(WINDOW)
        );
    }

    /// Until the dialog takes an answer.
    #[track_caller]
    fn wait_ready(&mut self) {
        assert!(
            self.driver
                .pump_until(WAIT, |d| d.page_dialog_ready(WINDOW)),
            "takes no answer: {:?}",
            self.driver.page_dialog(WINDOW)
        );
    }

    /// Until the `prompt` has arrived, the keyboard is up and the dialog has
    /// scrolled to its field, so that `seen` holds: however long that takes the
    /// machine. From then on it must hold all the time, for `stays`.
    #[track_caller]
    fn wait_seen(&mut self, what: &str, stays: Duration, seen: impl Fn(&IosTestDriver) -> bool) {
        let started = Instant::now();
        let mut trace: Vec<(Duration, Option<PageDialogPlaces>)> = Vec::new();
        let mut since: Option<Instant> = None;
        let mut lost = false;
        let mut looked: Option<Instant> = None;
        self.driver.pump_until(WAIT + stays + WAIT, |d| {
            // To look measures all of the message: leave UIKit time to move it.
            if looked.is_some_and(|at| at.elapsed() < LOOK) {
                return false;
            }
            let places = d.page_dialog_places(WINDOW);
            if trace.last().is_none_or(|(_, last)| *last != places) {
                trace.push((started.elapsed(), places));
            }
            let now = d.page_dialog_arrived(WINDOW) && d.keyboard_top(WINDOW).is_some() && seen(d);
            lost = since.is_some() && !now;
            if now {
                since.get_or_insert_with(Instant::now);
            }
            looked = Some(Instant::now());
            lost || match since {
                Some(since) => since.elapsed() >= stays,
                None => started.elapsed() >= WAIT,
            }
        });
        if since.is_some() && !lost {
            return;
        }
        let trace: String = trace
            .iter()
            .map(|(at, places)| {
                let places = places.as_ref().map(ToString::to_string);
                format!("\n{:5} ms {}", at.as_millis(), places.unwrap_or_default())
            })
            .collect();
        match since {
            Some(since) => panic!(
                "{what}: seen after {} ms, but it did not stay so:{trace}",
                (since - started).as_millis()
            ),
            None => panic!("{what}: not seen in {WAIT:?}:{trace}"),
        }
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
    run_each! {
        answers();
        a_changed_or_long_default();
        early_input_does_not_count();
        a_prompt_has_the_focus_and_gives_it_back();
        touches_go_nowhere_while_a_prompt_goes();
        what_covers_a_prompt_has_the_keyboard();
        coming_back_to_the_app_starts_the_delay_again();
        a_window_behind_leaves_the_keyboard();
        the_buttons_are_where_uikit_has_them();
        the_third_offers_to_stop();
        going_away();
        taken_down_by_uikit(End::Process);
        taken_down_by_uikit(End::View);
        a_long_wait_for_its_turn();
        focus();
        a_rebuild_moves_what_the_user_is_in();
    }
}

/// Who has the focus: after another scenario, for the time it takes.
pub fn run_focus() {
    run_each! {
        the_focus_is_where_it_belongs();
        a_prompt_in_a_window_behind_keeps_no_focus();
        fields_that_pass_the_focus_on_come_to_rest();
        a_key_goes_only_to_what_has_the_keyboard();
        the_focus_goes_back_after_two();
        an_app_may_act_when_a_prompt_takes_the_focus();
    }
}

/// Which window has the keyboard: after a scenario with two of them.
pub fn run_windows() {
    run_each! {
        a_key_for_a_window_behind_is_refused();
        nothing_is_typed_behind_a_notice();
    }
}

/// How a dialog says who asks: after another scenario, for the time it takes.
pub fn run_who_asks() {
    run_each! {
        who_asks_stays_in_sight();
        the_window_changes_size();
        hosts_are_shown_whole();
        the_end_of_the_host_stays_in_sight();
        marks_stay_off_who_asks();
    }
}

/// The user sees who asks, the message or how it begins, and the field, which
/// has the focus, and can press every button.
fn is_usable(driver: &IosTestDriver) -> bool {
    driver.page_dialog_origin_in_sight(WINDOW) == Some(true)
        && driver.page_dialog_message_in_sight(WINDOW) != Some(false)
        && driver.page_dialog_field_in_sight(WINDOW) == Some(true)
        && driver.page_dialog_buttons_in_reach(WINDOW) == Some(true)
        && driver
            .page_dialog_places(WINDOW)
            .is_some_and(|places| places.field.is_some_and(|field| field.1))
}

/// Give the window a size, with the keyboard, whose top is at `keyboard`, over
/// the lowest 200 points.
fn put(page: &mut Page, keyboard: f32, (width, height): (f32, f32)) {
    put_with_free(page, keyboard, (width, height), height - 200.0);
}

/// The same, with the uppermost `free` points not under the keyboard.
fn put_with_free(page: &mut Page, keyboard: f32, (width, height): (f32, f32), free: f32) {
    page.driver.resize_window(WINDOW, width, height).unwrap();
    page.driver.move_window(WINDOW, keyboard - free);
}

/// A page, and where the top of the keyboard is when it is up.
fn page_and_keyboard(site: &str) -> (Page, f32) {
    let mut page = Page::open(site);
    page.ask("prompt('Short')");
    let up = |d: &IosTestDriver| d.keyboard_top(WINDOW).is_some();
    assert!(page.driver.pump_until(WAIT, up), "no keyboard");
    let keyboard = page.driver.keyboard_top(WINDOW).unwrap();
    page.answer("Cancel", None);
    page.wait_uncovered();
    (page, keyboard)
}

/// A message of any length leaves who asks in sight, with the field, which has
/// the focus, in a small window half under the keyboard too.
fn who_asks_stays_in_sight() {
    let site = site("127.0.0.1");
    let (mut page, keyboard) = page_and_keyboard(&site);
    // The third of them has the offer to stop, and so the most buttons.
    for (width, height, text) in [
        (400.0, 500.0, "'word '.repeat(1000)"),
        (844.0, 390.0, r"'line\n'.repeat(1000)"),
        (400.0, 500.0, r"'line\n'.repeat(1000)"),
        (844.0, 390.0, "'word '.repeat(1000)"),
    ] {
        put(&mut page, keyboard, (width, height));
        let shown = page.ask(&format!("prompt({text}, 'text')"));
        assert_eq!(shown.title, site);
        if text.contains("line") {
            let all = "line\n".repeat(40) + "… 4801 more characters not shown";
            assert_eq!(shown.message, all);
        }
        let what = format!("{text} at {width} x {height}");
        page.wait_seen(&what, Duration::from_secs(1), is_usable);
        assert_eq!(page.answer("OK", None), "text");
        page.wait_uncovered();
    }
}

/// The window gets another size while a `prompt` is up, and just as it goes.
fn the_window_changes_size() {
    let (mut page, keyboard) = page_and_keyboard(&site("127.0.0.1"));
    let sizes = [(844.0, 390.0), (400.0, 500.0), (330.0, 420.0)];
    for round in 0..2 {
        put(&mut page, keyboard, sizes[round]);
        page.ask("prompt('Name', 'Ada')");
        page.wait_seen("a prompt", Duration::from_millis(300), is_usable);
        for (width, height) in sizes {
            put(&mut page, keyboard, (width, height));
            let what = format!("resized to {width} x {height}");
            page.wait_seen(&what, Duration::from_millis(300), is_usable);
        }
        // While it is still on its way out.
        assert_eq!(page.answer("OK", Some("Bob")), "Bob");
        for size in sizes {
            put(&mut page, keyboard, size);
            page.driver.pump(Duration::from_millis(50));
        }
        page.wait_uncovered();
    }
}

/// The dialog shows the whole host that asks, on several lines, and whole
/// labels of its end if even that is not enough. The buttons stay in reach.
fn hosts_are_shown_whole() {
    let (mut page, keyboard) = page_and_keyboard(&site("127.0.0.1"));
    let [a, b, c, d] = [("a", 63), ("b", 63), ("c", 63), ("d", 61)].map(|(x, n)| x.repeat(n));
    let long = format!("https://{a}.{b}.{c}.{d}");
    let many = format!("https://{}evil.test", "bank.example.".repeat(18));
    let mut heights = Vec::new();
    for large in [false, true] {
        // SAFETY: UIKit's constants.
        page.set_text_size(unsafe {
            match large {
                true => UIContentSizeCategoryAccessibilityLarge,
                false => UIContentSizeCategoryLarge,
            }
        });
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
                let short = address.contains("evil-firstbank");
                if height > 600.0 && !short && !(large && address.contains("evil")) {
                    continue;
                }
                put(&mut page, keyboard, (width, height));
                page.ask(r"prompt('line\n'.repeat(1000))");
                let what = format!("{address} at {width} x {height}, large: {large}");
                page.wait_seen(&what, Duration::from_millis(300), is_usable);
                let title = page.driver.page_dialog(WINDOW).unwrap().title;
                let text = title.replace('\n', "");
                match text.split_once('…') {
                    None => assert_eq!(text, address),
                    // Without the first of its lines, for one of the message.
                    Some(("", end)) => {
                        assert!(address == long && height < 600.0, "{what}: {title}");
                        assert!(address.ends_with(end) && end.len() > 60, "{what}: {title}");
                    }
                    Some((scheme, end)) => {
                        assert!(address.len() > 200, "{text}");
                        assert_eq!(scheme, "https://");
                        assert!(end.starts_with('.') && end.matches('.').count() >= 3);
                        assert!(address.ends_with(end), "{text}");
                    }
                }
                // Three labels can take more lines.
                assert!(title.lines().count() <= 4 || address == long, "{what}");
                if short && height > 600.0 {
                    let places = page.driver.page_dialog_places(WINDOW).unwrap();
                    heights.push(places.origin.unwrap().height);
                }
                assert_eq!(page.answer("Cancel", None), "null");
                page.wait_uncovered();
            }
        }
    }
    // Nothing gives way for a message that is not there.
    // SAFETY: UIKit's constant.
    page.set_text_size(unsafe { UIContentSizeCategoryLarge });
    let address = "https://signin.accounts.customers.example-bank.co.example";
    page.become_page_of(address);
    put(&mut page, keyboard, (400.0, 420.0));
    for _ in 0..3 {
        page.ask("prompt('')");
        page.wait_seen("no message", Duration::from_millis(300), is_usable);
        let title = page.driver.page_dialog(WINDOW).unwrap().title;
        assert_eq!(title.replace('\n', ""), address);
        page.answer("Cancel", None);
        page.wait_uncovered();
    }
    // The text is as large as the user has it only where there is space for it.
    assert!(heights[1] > heights[0], "{heights:?}");
}

/// The largest text, a very low window and the longest hosts, all at once:
/// something has to go, but neither the end of the host nor all of the message.
fn the_end_of_the_host_stays_in_sight() {
    let (mut page, keyboard) = page_and_keyboard(&site("127.0.0.1"));
    // SAFETY: a constant of UIKit's.
    page.set_text_size(unsafe { UIContentSizeCategoryAccessibilityExtraExtraExtraLarge });
    let [a, b, c, d] = [("a", 63), ("b", 63), ("c", 63), ("d", 61)].map(|(x, n)| x.repeat(n));
    let long = format!("https://{a}.{b}.{c}.{d}");
    let many = format!("https://{}evil.test", "bank.example.".repeat(18));
    for address in [
        "https://ads.example",
        "https://evil-firstbank.example",
        "https://[2001:db8:1234:5678:9abc:def0:1111:2222]:8443",
        &long,
        &many,
    ] {
        page.become_page_of(address);
        // From the third on there is the offer to stop too.
        for (size, free) in [
            ((390.0, 797.0), 440.0),
            ((320.0, 700.0), 400.0),
            ((320.0, 480.0), 200.0),
            ((844.0, 390.0), 140.0),
        ] {
            put_with_free(&mut page, keyboard, size, free);
            page.ask(r"prompt('line\n'.repeat(1000))");
            let what = format!("{address} at {size:?} with {free} free");
            page.wait_seen(&what, Duration::from_millis(300), |d| {
                d.page_dialog_origin_in_sight(WINDOW) == Some(true)
                    && d.page_dialog_message_in_sight(WINDOW) == Some(true)
                    && d.page_dialog_buttons_in_reach(WINDOW) == Some(true)
            });
            let title = page.driver.page_dialog(WINDOW).unwrap().title;
            let text = title.replace('\n', "");
            let end = text.rsplit('…').next().unwrap();
            assert!(address.ends_with(end) && end.len() >= 8, "{what}: {title}");
            if address.len() < 40 {
                assert_eq!(text, address, "{what}");
            }
            assert_eq!(page.answer("Cancel", None), "null");
            page.wait_uncovered();
        }
    }
}

/// However many marks a page stacks on a character, the title that says who
/// asks looks the same.
fn marks_stay_off_who_asks() {
    let picture = |marks: &str| {
        let mut page = Page::open(&site("127.0.0.1"));
        // The same address for all, without a port that differs.
        page.become_page_of("https://page.test");
        page.ask(&format!("prompt(('x' + {marks} + ' ').repeat(9))"));
        // It moves up for the keyboard; what is behind it shows through.
        page.wait_seen(marks, Duration::from_secs(1), |d| {
            d.page_dialog_origin_in_sight(WINDOW) == Some(true)
        });
        let png = page.driver.page_dialog_origin_picture(WINDOW);
        page.answer("Cancel", None);
        Image::from_png(&png.unwrap()).unwrap()
    };
    let clean = picture("''");
    assert!(!clean.is_blank());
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
        let marked = picture(marks);
        assert_eq!((clean.width, clean.height), (marked.width, marked.height));
        let pairs = clean.pixels.iter().zip(&marked.pixels);
        let other = pairs.filter(|(a, b)| a.abs_diff(**b) > 24).count();
        assert_eq!(other, 0, "{marks} drawn over who asks");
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
    page.wait_arrived();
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
        // Returns once the core gets no more events.
        driver.pump(WAIT);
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

/// Press `key`, which goes to `who`: the driver says so, and does nothing.
#[track_caller]
fn assert_not_ours(driver: &mut IosTestDriver, key: Key, who: &str) {
    let pressed = driver.key_press(WINDOW, key, Modifiers::NONE);
    let said = pressed.expect_err("the key went somewhere");
    assert!(said.starts_with(who), "{said}");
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
    assert_not_ours(&mut page.driver, Key::Enter, "a dialog");
    assert_eq!(page.presses.get_untracked(), 0);
    assert_eq!(page.answer("OK", None), "undefined");
    page.wait_uncovered();
    page.driver
        .key_press(WINDOW, Key::Enter, Modifiers::NONE)
        .unwrap();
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
    page.wait_uncovered();
    page.ask("prompt('Name', 'Ada')");
    page.wait_ready();
    page.driver
        .send_to_prompt(WINDOW, PromptInput::EscapeKey)
        .unwrap();
    assert_eq!(page.js("window.said"), "null");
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
    assert!(shown.message.ends_with(
        "\n… 952 more characters not shown\n\
         Default is read-only. 97952 more characters not shown."
    ));

    // Nothing can be typed, but the keys are the dialog's.
    page.wait_ready();
    page.driver
        .send_to_prompt(WINDOW, PromptInput::ReturnKey)
        .unwrap();
    assert_eq!(page.js("window.said"), "true");
}

/// Of a `prompt` as of a `confirm`: side by side in the same order, also from
/// right to left, and with the offer to stop one below the other.
fn the_buttons_are_where_uikit_has_them() {
    for rtl in [false, true] {
        let mut page = Page::open(&site("127.0.0.1"));
        let window = page.driver.view(page.id).unwrap().window().unwrap();
        // Enough for a stack above the keyboard.
        page.driver.resize_window(WINDOW, 600.0, 800.0).unwrap();
        // UITraitEnvironmentLayoutDirection.
        let direction: isize = if rtl { 1 } else { 0 };
        // SAFETY: UIKit's methods from iOS 17 on.
        unsafe {
            let traits: Retained<AnyObject> = msg_send![&window, traitOverrides];
            let _: () = msg_send![&traits, setLayoutDirection: direction];
        }
        // The titles from the left to the right, or else downwards.
        let mut order = |ask: &str| {
            page.ask(ask);
            page.wait_arrived();
            let mut buttons = page.driver.page_dialog_buttons(WINDOW).unwrap();
            let row = (buttons[0].1.y - buttons[1].1.y).abs() < 8.0;
            let middle = |r: &aluminium_core::Rect| match row {
                true => r.x + r.width / 2.0,
                false => r.y,
            };
            buttons.sort_by(|(_, a), (_, b)| middle(a).total_cmp(&middle(b)));
            page.answer("Cancel", None);
            page.wait_uncovered();
            let titles: Vec<_> = buttons.into_iter().map(|(title, _)| title).collect();
            (row, titles)
        };
        // Two without the offer, and two with it.
        for offers in [false, true] {
            let uikit = order("confirm('Sure?')");
            assert_eq!(uikit.0, !offers);
            assert_eq!(order("prompt('Name')"), uikit, "from right to left: {rtl}");
        }
    }
}

/// The focus is the `prompt`'s, whatever the app does meanwhile, and goes back
/// to where it was, as after UIKit's own dialogs.
fn a_prompt_has_the_focus_and_gives_it_back() {
    let mut page = Page::open(&site("127.0.0.1"));
    page.focus_page();
    page.js("(() => { const field = document.createElement('input'); \
         document.body.append(field); field.focus(); return 'ok'; })()");
    let typed = "document.activeElement.tagName + document.hasFocus()";
    assert_eq!(page.js(typed), "INPUTtrue");
    for ask in ["confirm('Sure?')", "prompt('Name')"] {
        page.ask(ask);
        page.wait_ready();
        if ask.starts_with("prompt") {
            assert!(!page.driver.page_has_focus(), "{ask}");
        }
        page.answer("OK", None);
        page.wait_uncovered();
        let back = |d: &IosTestDriver| d.page_has_focus();
        assert!(page.driver.pump_until(WAIT, back), "after {ask}");
        // The page hears of it later than UIKit.
        let until = Instant::now() + WAIT;
        while page.js(typed) != "INPUTtrue" {
            assert!(Instant::now() < until, "{} after {ask}", page.js(typed));
        }
    }

    page.ask("prompt('Name')");
    page.wait_ready();
    let has = |d: &IosTestDriver| d.page_dialog_places(WINDOW).unwrap().field.unwrap().1;
    assert!(has(&page.driver));
    let press = page.button("Press");
    page.driver.perform(press, NativeAction::Focus);
    assert!(has(&page.driver), "the app took the focus");
    // Not by way of the app.
    page.focus_page();
    assert!(page.driver.pump_until(WAIT, has), "the page took the focus");
    assert_not_ours(&mut page.driver, Key::Enter, "a page's prompt");
    assert_eq!(page.presses.get_untracked(), 0);
    page.answer("OK", None);
    page.wait_uncovered();
}

/// The first view of `class` in `view`.
fn find(view: &UIView, class: &str) -> Option<Retained<UIView>> {
    if view.class().name().to_string_lossy() == class {
        return Some(view.retain());
    }
    view.subviews().iter().find_map(|view| find(&view, class))
}

/// What a handler of the app can use.
struct Hands {
    /// The web views are there.
    pages: Signal<bool>,
    /// Another text field.
    other: FocusHandle,
    window: WindowHandle,
}

/// A number field with the focus and a number the user has just typed, another
/// field, and two web views. `on_number` hears of the number, which is when the
/// user, or something else, ends the editing.
fn field_and_pages(on_number: fn(&Hands)) -> (IosTestDriver, WidgetId, [WidgetId; 2]) {
    let pages = signal(true);
    let urls = [site("127.0.0.1"), site("127.0.0.1")];
    let app = App::new().window(Window::new("Page", move || {
        let urls = urls.clone();
        let other = FocusHandle::new();
        let second = TextInput::new().focus_handle(&other);
        let window = WindowHandle::current().unwrap();
        let hands = Hands {
            pages,
            other,
            window,
        };
        let first = NumberInput::new(0.0, 100.0).on_change(move |_| on_number(&hands));
        let webs = move || {
            let [a, b] = urls.clone().map(|url| WebView::new(url).grow());
            Column::new().child(a).child(b).grow().into()
        };
        let webs = show(move || pages.get(), webs);
        Column::new().child(first).child(second).child(webs).into()
    }));
    // The app goes on without its window.
    let app = app.window(Window::new("Other", || Text::new("Other").into()));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let mut ids = driver.widget_ids();
    let kind = |id: WidgetId| driver.snapshot(id).unwrap().kind;
    let field = *ids
        .iter()
        .find(|id| kind(**id) == WidgetKind::NumberInput)
        .unwrap();
    ids.retain(|&id| kind(id) == WidgetKind::WebView);
    let webs = [ids[0], ids[1]];
    let loaded = |d: &IosTestDriver| {
        webs.iter().all(|&id| {
            let url = d.web_view_url(id);
            url.is_some_and(|url| url.starts_with("http")) && d.web_view_loading(id) == Some(false)
        })
    };
    assert!(driver.pump_until(WAIT, loaded), "did not load");
    driver.perform(field, NativeAction::Focus);
    let native = driver.view(field).and_then(|view| first_responder(&view));
    let native = native.expect("the field takes no focus");
    // SAFETY: UIKeyInput's method, of a text field.
    let _: () = unsafe { msg_send![&native, insertText: &*NSString::from_str("5")] };
    (driver, field, webs)
}

fn first_responder(view: &UIView) -> Option<Retained<UIView>> {
    if view.isFirstResponder() {
        return Some(view.retain());
    }
    view.subviews()
        .iter()
        .find_map(|view| first_responder(&view))
}

fn field_has_focus(driver: &IosTestDriver, field: WidgetId) -> bool {
    let view = driver.view(field);
    view.is_some_and(|view| first_responder(&view).is_some())
}

/// Have the page of `id` ask, from a timer.
fn ask_later(driver: &mut IosTestDriver, id: WidgetId, ask: &str) {
    let script = format!("setTimeout(() => {ask}, 0), 'ok'");
    driver.evaluate_js(id, &script, WAIT).unwrap();
}

/// A key for a window without the keyboard is an error that says who has it,
/// and does nothing there: no typing, though its field was focused last, and
/// no Default button.
fn a_key_for_a_window_behind_is_refused() {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let window = |name: &'static str| {
        let clicks = clicks.clone();
        Window::new(name, move || {
            let clicks = clicks.clone();
            let button = Button::new("Go").role(ButtonRole::Default);
            let button = button.on_click(move || clicks.borrow_mut().push(name));
            let field = TextInput::new().placeholder(name);
            Column::new().child(field).child(button).into()
        })
    };
    let app = App::new().window(window("Behind")).window(window("Front"));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let [behind, front] = [WINDOW, WindowId(2)];
    let ids = driver.widget_ids().into_iter();
    let ids = ids.filter(|&id| driver.snapshot(id).unwrap().kind == WidgetKind::TextInput);
    let views = ids.map(|id| (id, driver.view(id).unwrap().window().unwrap()));
    let fields: Vec<_> = views.collect();
    let (_, front_view) = fields.iter().find(|(_, w)| w.isKeyWindow()).unwrap();
    let (field, _) = fields.iter().find(|(_, w)| w != front_view).unwrap();
    driver.perform(*field, NativeAction::Focus);
    let typed = |d: &IosTestDriver| d.snapshot(*field).unwrap().text.unwrap_or_default();
    let x = Key::Character('x');
    driver.key_press(behind, x, Modifiers::NONE).unwrap();
    assert_eq!(typed(&driver), "x");

    // As a touch does it.
    front_view.makeKeyWindow();
    for key in [x, Key::Enter, Key::Tab, Key::Backspace] {
        let said = driver.key_press(behind, key, Modifiers::NONE);
        let expected = "window 2 has the keyboard, not window 1";
        assert_eq!(said, Err(expected.to_string()), "{key:?}");
    }
    assert_eq!(typed(&driver), "x");
    assert!(clicks.borrow().is_empty());
    let none = driver.key_press(WindowId(9), x, Modifiers::NONE);
    assert_eq!(none, Err("there is no window 9".to_string()));
    driver
        .key_press(front, Key::Enter, Modifiers::NONE)
        .unwrap();
    assert_eq!(*clicks.borrow(), ["Front"]);
}

/// A dialog with nothing that takes the focus leaves it, for the app, where
/// it was: but what the user types, on whatever keyboard, does not go there
/// until the dialog closes.
fn nothing_is_typed_behind_a_notice() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    type Shown = Rc<RefCell<Option<OverlayHandle>>>;
    let shown: Shown = Rc::default();
    let heard = signal(Vec::<bool>::new());
    let open = shown.clone();
    let app = App::new().window(Window::new("Notice", move || {
        let open = open.clone();
        let button = Button::new("Open").on_click(move || {
            // Escape closes it. A surface with a role takes no focus.
            let shown = open.clone();
            let notice = move || {
                let shown = shown.clone();
                let close = move || {
                    let notice = shown.borrow_mut().take();
                    notice.unwrap().close();
                };
                let notice = Surface::new().child(Text::new("Notice"));
                notice
                    .on_click(close)
                    .button_role(ButtonRole::Cancel)
                    .into()
            };
            let notice = show_modal_overlay(OverlayPlacement::Center, notice);
            *open.borrow_mut() = Some(notice);
        });
        let hears = move |focused| heard.update(|all| all.push(focused));
        let field = TextInput::new().on_focus(hears);
        let button = button.shortcut(Shortcut::primary('o'));
        let page = WebView::new("data:text/html,<input id=i>").height(100.0);
        Column::new().child(field).child(page).child(button).into()
    }));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let find = |kind| {
        let mut ids = driver.widget_ids().into_iter();
        ids.find(|&id| driver.snapshot(id).unwrap().kind == kind)
            .unwrap()
    };
    let (field, page) = (find(WidgetKind::TextInput), find(WidgetKind::WebView));
    let loaded = |d: &IosTestDriver| d.web_view_loading(page) == Some(false);
    assert!(driver.pump_until(WAIT, loaded), "the page never loads");
    driver.perform(field, NativeAction::Focus);
    let press = |driver: &mut IosTestDriver, c, modifiers| {
        let _ = driver.key_press(WINDOW, Key::Character(c), modifiers);
    };
    let typed = |d: &IosTestDriver| d.snapshot(field).unwrap().text.unwrap_or_default();
    press(&mut driver, 'a', Modifiers::NONE);
    press(&mut driver, 'o', Modifiers::PRIMARY);
    assert!(shown.borrow().is_some(), "no dialog");
    press(&mut driver, 'x', Modifiers::NONE);
    assert_eq!(typed(&driver), "a", "behind the dialog");
    // The on-screen keyboard and the edit menu go by the first responder.
    assert!(
        !field_has_focus(&driver, field),
        "the field has the keyboard"
    );
    assert!(driver.snapshot(field).unwrap().focused);
    let escape = driver.key_press(WINDOW, Key::Escape, Modifiers::NONE);
    assert_eq!(escape, Ok(()));
    assert!(shown.borrow().is_none(), "the dialog stays");
    assert!(field_has_focus(&driver, field), "the focus stays away");
    press(&mut driver, 'b', Modifiers::NONE);
    assert_eq!(typed(&driver), "ab");
    assert_eq!(heard.get_untracked(), [true], "the app heard of it");

    // A page has the keyboard for itself: not behind a dialog.
    let native = driver.view(page).unwrap();
    driver.evaluate_js(page, "i.focus()", WAIT).unwrap();
    let inner = |view: &UIView| {
        let all = view.subviews();
        let mut all: Vec<_> = all.iter().collect();
        while let Some(view) = all.pop() {
            if view.class().name().to_bytes() == b"WKContentView" {
                return Some(view);
            }
            all.extend(view.subviews().iter());
        }
        None
    };
    assert!(inner(&native).unwrap().becomeFirstResponder());
    press(&mut driver, 'o', Modifiers::PRIMARY);
    assert!(shown.borrow().is_some(), "no dialog over the page");
    assert!(
        first_responder(&native).is_none(),
        "the page has the keyboard"
    );
    let escape = driver.key_press(WINDOW, Key::Escape, Modifiers::NONE);
    assert_eq!(escape, Ok(()));
    assert!(shown.borrow().is_none(), "the dialog stays");
    assert!(
        first_responder(&native).is_some(),
        "the page lost the keyboard"
    );
}

/// A key the app has no use for is typed where the keyboard is: not in the
/// field behind a dialog or beside a page, though it is the app's focused one.
fn a_key_goes_only_to_what_has_the_keyboard() {
    let (mut driver, field, webs) = field_and_pages(|_| ());
    let native = driver.view(field).and_then(|view| first_responder(&view));
    let native = native.unwrap().downcast::<UITextField>().unwrap();
    let typed = |_: &IosTestDriver| native.text().unwrap().to_string();
    let seven = Key::Character('7');
    driver.key_press(WINDOW, seven, Modifiers::NONE).unwrap();
    assert!(typed(&driver).contains('7'), "{}", typed(&driver));
    ask_later(&mut driver, webs[0], "prompt('Name', 'Ada')");
    let ready = |d: &IosTestDriver| d.page_dialog_ready(WINDOW) && prompt_has_focus(d);
    assert!(driver.pump_until(WAIT, ready), "never ready");
    // Read now: the field shows its number afresh once its editing ends.
    let before = typed(&driver);
    assert_not_ours(&mut driver, seven, "a page's prompt");
    let shown = driver.page_dialog(WINDOW).unwrap().field.unwrap();
    assert_eq!((shown.0.as_str(), typed(&driver)), ("Ada", before.clone()));
    driver.answer_page_dialog(WINDOW, "OK", None).unwrap();
    let back = |d: &IosTestDriver| field_has_focus(d, field);
    assert!(driver.pump_until(WAIT, back), "the focus stays away");
    driver.key_press(WINDOW, seven, Modifiers::NONE).unwrap();
    assert_ne!(typed(&driver), before);
}

/// Two pages ask, one after the other: the second dialog takes the focus from
/// what had it before the first.
fn the_focus_goes_back_after_two() {
    for second in ["prompt('Second')", "confirm('Second')"] {
        let (mut driver, field, webs) = field_and_pages(|_| ());
        ask_later(&mut driver, webs[0], "prompt('First')");
        ask_later(&mut driver, webs[1], second);
        for message in ["First", "Second"] {
            let ready = |d: &IosTestDriver| {
                let shown = d.page_dialog(WINDOW);
                shown.is_some_and(|shown| shown.message == message) && d.page_dialog_ready(WINDOW)
            };
            assert!(driver.pump_until(WAIT, ready), "no {message}, {second}");
            assert!(!field_has_focus(&driver, field) || message == "Second");
            driver.answer_page_dialog(WINDOW, "OK", None).unwrap();
        }
        let back =
            |d: &IosTestDriver| field_has_focus(d, field) && d.keyboard_top(WINDOW).is_some();
        let back = driver.pump_until(WAIT, back);
        let has = field_has_focus(&driver, field);
        let keyboard = driver.keyboard_top(WINDOW);
        assert!(
            back,
            "after {second}: focus {has}, keyboard at {keyboard:?}"
        );
    }
}

/// A `prompt` that takes the focus ends the editing of a field, so the app
/// hears what the user typed there, and can do anything then: no dialog stays
/// without its page, and none keeps the window from the user.
fn an_app_may_act_when_a_prompt_takes_the_focus() {
    let gone = |driver: &IosTestDriver, window: &UIView, what: &str| {
        assert_eq!(driver.page_dialog(WINDOW), None, "{what}");
        assert!(!driver.is_covered(WINDOW), "{what}");
        assert!(find(window, "AluminiumPromptView").is_none(), "{what}");
    };
    let rest = |driver: &mut IosTestDriver| {
        let until = Instant::now() + Duration::from_secs(1);
        driver.pump_until(WAIT, |_| Instant::now() > until);
    };

    let (mut driver, field, webs) = field_and_pages(|hands| hands.pages.set(false));
    let window = driver.view(field).unwrap().window().unwrap();
    ask_later(&mut driver, webs[0], "prompt('Name')");
    let ended = |d: &IosTestDriver| webs.iter().all(|&web| d.view(web).is_none());
    assert!(driver.pump_until(WAIT, ended), "the pages remain");
    rest(&mut driver);
    gone(&driver, &window, "the page went");
    assert!(field_has_focus(&driver, field));
    drop(driver);

    // The focus goes to another field: the dialog has it first.
    let (mut driver, field, webs) = field_and_pages(|hands| hands.other.focus());
    let window = driver.view(field).unwrap().window().unwrap();
    ask_later(&mut driver, webs[0], "prompt('Name', 'Ada')");
    let ready = |d: &IosTestDriver| d.page_dialog_ready(WINDOW);
    assert!(driver.pump_until(WAIT, ready), "never ready");
    assert!(prompt_has_focus(&driver), "the app has the focus");
    driver.answer_page_dialog(WINDOW, "OK", None).unwrap();
    rest(&mut driver);
    gone(&driver, &window, "the focus went");
    assert!(first_responder(&window).is_some() && !field_has_focus(&driver, field));
    drop(driver);

    let (mut driver, field, webs) = field_and_pages(|hands| hands.window.close());
    ask_later(&mut driver, webs[0], "prompt('Name')");
    let closed = |d: &IosTestDriver| d.view(field).is_none() && d.page_dialog(WINDOW).is_none();
    assert!(driver.pump_until(WAIT, closed), "the window remains");
    rest(&mut driver);
}

fn prompt_has_focus(driver: &IosTestDriver) -> bool {
    let places = driver.page_dialog_places(WINDOW);
    places
        .and_then(|places| places.field)
        .is_some_and(|(_, has)| has)
}

/// What has the focus of the window before a page asks.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Before {
    Field,
    Button,
    /// The page beside the one that asks.
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// The first page asks with a `prompt`.
    Ask,
    /// The second does.
    AskToo,
    Answer,
    /// The first page goes.
    End,
    /// Something with a field of its own is presented.
    Cover,
    Uncover,
    /// The app is no longer the one in use.
    Leave,
    Return,
    /// The app gives the focus to another field.
    Move,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Has {
    Prompt,
    Cover,
    Before,
    /// The other field.
    Moved,
}

/// The table in the backend's `kept_focus.rs`, by every step between its rows.
fn the_focus_is_where_it_belongs() {
    use Step::*;
    let shown = [(Ask, Has::Prompt)];
    let covered = [(Ask, Has::Prompt), (Cover, Has::Cover)];
    let away = [(Ask, Has::Prompt), (Leave, Has::Prompt)];
    let walks: [(&[_], &[_]); 12] = [
        (&shown, &[(Answer, Has::Before)]),
        (&shown, &[(End, Has::Before)]),
        (&shown, &[(Move, Has::Prompt), (Answer, Has::Moved)]),
        (&covered, &[(Uncover, Has::Prompt), (Answer, Has::Before)]),
        (&covered, &[(End, Has::Cover), (Uncover, Has::Before)]),
        (
            &covered,
            &[(Move, Has::Cover), (End, Has::Cover), (Uncover, Has::Moved)],
        ),
        (
            &covered,
            &[(End, Has::Cover), (Move, Has::Cover), (Uncover, Has::Moved)],
        ),
        (
            &covered,
            &[
                (Leave, Has::Cover),
                (End, Has::Cover),
                (Return, Has::Cover),
                (Uncover, Has::Before),
            ],
        ),
        (&away, &[(Return, Has::Prompt), (Answer, Has::Before)]),
        (&away, &[(End, Has::Before), (Return, Has::Before)]),
        // The next dialog comes over what covered the first.
        (
            &covered,
            &[
                (AskToo, Has::Cover),
                (End, Has::Prompt),
                (Answer, Has::Cover),
                (Uncover, Has::Before),
            ],
        ),
        (
            &shown,
            &[
                (AskToo, Has::Prompt),
                (Answer, Has::Prompt),
                (Cover, Has::Cover),
                (Uncover, Has::Prompt),
                (Answer, Has::Before),
            ],
        ),
    ];
    for (number, (start, rest)) in walks.into_iter().enumerate() {
        walk(Before::Field, &[start, rest].concat());
        // What else can have it takes the same way, but for these.
        if matches!(number, 0 | 3 | 4) {
            walk(Before::Button, &[start, rest].concat());
            walk(Before::Page, &[start, rest].concat());
        }
    }
}

fn walk(before: Before, steps: &[(Step, Has)]) {
    let mtm = MainThreadMarker::new().unwrap();
    let there = signal(true);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let hears = heard.clone();
    let urls = [site("127.0.0.1"), site("127.0.0.1")];
    let app = App::new().window(Window::new("Page", move || {
        let hears = [hears.clone(), hears.clone()];
        let [first, second] =
            hears.map(|hears| TextInput::new().on_focus(move |has| hears.borrow_mut().push(has)));
        let [a, b] = urls.clone();
        let asks = show(
            move || there.get(),
            move || WebView::new(a.clone()).grow().into(),
        );
        Column::new()
            .child(first)
            .child(second)
            .child(Button::new("End").on_click(move || there.set(false)))
            .child(asks)
            .child(WebView::new(b).grow())
            .into()
    }));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let of = |driver: &IosTestDriver, kind| {
        let mut ids = driver.widget_ids();
        ids.retain(|&id| driver.snapshot(id).unwrap().kind == kind);
        let top = |id: &WidgetId| driver.snapshot(*id).unwrap().frame.y;
        ids.sort_by(|a, b| top(a).total_cmp(&top(b)));
        ids
    };
    let fields = of(&driver, WidgetKind::TextInput);
    let button = of(&driver, WidgetKind::Button)[0];
    let webs = of(&driver, WidgetKind::WebView);
    let loaded = |d: &IosTestDriver| {
        webs.iter().all(|&id| {
            let url = d.web_view_url(id);
            url.is_some_and(|url| url.starts_with("http")) && d.web_view_loading(id) == Some(false)
        })
    };
    assert!(driver.pump_until(WAIT, loaded), "did not load");
    let views = [fields[0], fields[1], webs[1]].map(|id| driver.view(id).unwrap());
    let [first, second, page] = &views;
    let window = first.window().unwrap();
    let root = window.rootViewController().unwrap();
    let scene = window.windowScene().unwrap();
    match before {
        Before::Field => driver.perform(fields[0], NativeAction::Focus),
        Before::Button => driver.perform(button, NativeAction::Focus),
        Before::Page => assert!(page.becomeFirstResponder()),
    }
    let cover = UIViewController::new(mtm);
    let cover_field = UITextField::new(mtm);
    cover.view().unwrap().addSubview(&cover_field);
    let has = |driver: &IosTestDriver, who: Has| match (who, before) {
        (Has::Prompt, _) => prompt_has_focus(driver),
        (Has::Cover, _) => cover_field.isFirstResponder(),
        (Has::Moved, _) => second.isFirstResponder(),
        (Has::Before, Before::Field) => first.isFirstResponder(),
        (Has::Before, Before::Button) => window.isFirstResponder(),
        (Has::Before, Before::Page) => driver.page_has_focus(),
    };
    assert!(has(&driver, Has::Before), "{before:?} takes no focus");
    heard.borrow_mut().clear();
    // SAFETY: UIKit's constants, and a scene as with its own notifications.
    let post = |leaves: bool| unsafe {
        let name = match leaves {
            true => UISceneWillDeactivateNotification,
            false => UISceneDidActivateNotification,
        };
        NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(&scene));
    };
    for (number, &(step, who)) in steps.iter().enumerate() {
        let what = format!("{before:?}: {:?}, {who:?}", &steps[..=number]);
        match step {
            Step::Ask | Step::AskToo => {
                let web = webs[usize::from(step == Step::AskToo)];
                ask_later(&mut driver, web, "prompt('Name', 'Ada')");
                let up = |d: &IosTestDriver| d.page_dialog_arrived(WINDOW);
                assert!(driver.pump_until(WAIT, up), "{what}");
            }
            Step::Answer => driver.answer_page_dialog(WINDOW, "OK", None).unwrap(),
            Step::End => {
                driver.perform(button, NativeAction::Click);
                let gone = |d: &IosTestDriver| d.view(webs[0]).is_none();
                assert!(driver.pump_until(WAIT, gone), "{what}");
            }
            Step::Cover => {
                root.presentViewController_animated_completion(&cover, false, None);
                let up = |_: &IosTestDriver| {
                    cover.view().unwrap().window().is_some() && !cover.isBeingPresented()
                };
                assert!(driver.pump_until(WAIT, up), "{what}");
                assert!(cover_field.becomeFirstResponder(), "{what}");
            }
            Step::Uncover => {
                root.dismissViewControllerAnimated_completion(false, None);
            }
            Step::Leave => post(true),
            Step::Return => post(false),
            Step::Move => driver.perform(fields[1], NativeAction::Focus),
        }
        assert!(driver.pump_until(WAIT, |d| has(d, who)), "never: {what}");
        // And it stays so.
        let until = Instant::now() + Duration::from_millis(300);
        let lost = |d: &IosTestDriver| !has(d, who) || Instant::now() > until;
        driver.pump_until(WAIT, lost);
        assert!(has(&driver, who), "not for long: {what}");
    }
    // To the app, the field has had it all the time, but for its own change.
    let moves = steps.iter().any(|(step, _)| *step == Step::Move);
    let expected: &[bool] = if moves { &[false, true] } else { &[] };
    assert_eq!(*heard.borrow(), expected, "{before:?}: {steps:?}");
    assert!(find(&window, "AluminiumPromptView").is_none(), "{steps:?}");
}

/// The page goes while the user types in another window: the keyboard stays
/// there, and the field has the focus again when the user comes back. The app
/// hears where the focus is, and no more.
fn a_prompt_in_a_window_behind_keeps_no_focus() {
    for ends_first in [true, false] {
        the_front_window_keeps_the_focus(ends_first);
    }
}

/// `ends_first`: the user is done with the field in front before they go to the
/// other window.
fn the_front_window_keeps_the_focus(ends_first: bool) {
    const FRONT: WindowId = WindowId(2);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let hears = heard.clone();
    let field = move |name: &'static str| {
        let (moves, submits) = (hears.clone(), hears.clone());
        TextInput::new()
            .on_focus(move |has| {
                let what = if has { "has it" } else { "lost it" };
                moves.borrow_mut().push(format!("{name} {what}"));
            })
            .on_submit(move || submits.borrow_mut().push(format!("{name} submits")))
    };
    let in_front = field.clone();
    let there = signal(true);
    let url = site("127.0.0.1");
    let app = App::new()
        .window(Window::new("Behind", move || {
            let url = url.clone();
            let web = show(
                move || there.get(),
                move || WebView::new(url.clone()).grow().into(),
            );
            let end = Button::new("End").on_click(move || there.set(false));
            Column::new()
                .child(field("mine"))
                .child(end)
                .child(web)
                .into()
        }))
        .window(Window::new("Front", move || in_front("front").into()));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let ids = driver.widget_ids();
    let kind = |id: &WidgetId| driver.snapshot(*id).unwrap().kind;
    let web = *ids
        .iter()
        .find(|id| kind(id) == WidgetKind::WebView)
        .unwrap();
    let hears = |events: &[&str], when: &str| {
        assert_eq!(heard.take(), events, "{when}, ends first: {ends_first}");
    };
    let end = *ids
        .iter()
        .find(|id| kind(id) == WidgetKind::Button)
        .unwrap();
    let fields = ids.iter().filter(|id| kind(id) == WidgetKind::TextInput);
    let fields: Vec<_> = fields.map(|&id| (id, driver.view(id).unwrap())).collect();
    let behind = driver.view(web).unwrap().window().unwrap();
    let (mine, front): (Vec<_>, Vec<_>) = fields
        .into_iter()
        .partition(|(_, view)| view.window().unwrap() == behind);
    let ((mine, my_view), (_, front_view)) = (mine[0].clone(), front[0].clone());
    let loaded = |d: &IosTestDriver| {
        let url = d.web_view_url(web);
        url.is_some_and(|url| url.starts_with("http")) && d.web_view_loading(web) == Some(false)
    };
    assert!(driver.pump_until(WAIT, loaded), "did not load");
    driver.perform(mine, NativeAction::Focus);
    ask_later(&mut driver, web, "prompt('Name', 'Ada')");
    let ready = |d: &IosTestDriver| d.page_dialog_ready(WINDOW);
    assert!(driver.pump_until(WAIT, ready), "never ready");
    hears(&["mine has it"], "a prompt");
    // As a touch does it.
    let other = front_view.window().unwrap();
    other.makeKeyWindow();
    front_view.becomeFirstResponder();
    let has = |d: &IosTestDriver| {
        front_view.isFirstResponder() && other.isKeyWindow() && d.keyboard_top(FRONT).is_some()
    };
    assert!(driver.pump_until(WAIT, has), "no keyboard");
    hears(&["mine lost it", "front has it"], "to the front");
    driver.perform(end, NativeAction::Click);
    let gone = |d: &IosTestDriver| d.view(web).is_none();
    assert!(driver.pump_until(WAIT, gone), "the page remains");
    let until = Instant::now() + Duration::from_secs(1);
    driver.pump_until(WAIT, |d| !has(d) || Instant::now() > until);
    assert!(has(&driver), "the keyboard left");
    hears(&[], "the page has gone");
    // Its keys are the field's for the app, too.
    driver
        .key_press(FRONT, Key::Enter, Modifiers::NONE)
        .unwrap();
    hears(&["front submits"], "Return");
    if ends_first {
        front_view.resignFirstResponder();
        driver.pump_until(Duration::from_millis(300), |_| false);
        hears(&["front lost it"], "done in front");
    }
    behind.makeKeyWindow();
    let back = |_: &IosTestDriver| my_view.isFirstResponder();
    assert!(
        driver.pump_until(WAIT, back),
        "the field has lost the focus"
    );
    let lost: &[_] = if ends_first { &[] } else { &["front lost it"] };
    hears(&[lost, &["mine has it"]].concat(), "back");
}

/// Two fields that each give the focus to the other when they lose it, as an
/// app may have them: a `prompt` starts nothing between them, and neither does
/// the app that moves the focus while it is up.
fn fields_that_pass_the_focus_on_come_to_rest() {
    let heard = Rc::new(Cell::new(0));
    let hears = heard.clone();
    let begun = Rc::new(Cell::new(false));
    let begins = begun.clone();
    let url = site("127.0.0.1");
    let app = App::new().window(Window::new("Page", move || {
        let handles = [FocusHandle::new(), FocusHandle::new()];
        let field = |mine: usize| {
            let (other, hears) = (handles[1 - mine].clone(), hears.clone());
            let begun = begun.clone();
            let field = TextInput::new().focus_handle(&handles[mine]);
            field.on_focus(move |has| {
                hears.set(hears.get() + 1);
                // Without an end the test would hang.
                if !has && begun.get() && hears.get() < 100 {
                    other.focus();
                }
            })
        };
        let web = WebView::new(url.clone()).grow();
        Column::new()
            .child(field(0))
            .child(field(1))
            .child(web)
            .into()
    }));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let mut fields = driver.widget_ids();
    let web = *fields
        .iter()
        .find(|id| driver.snapshot(**id).unwrap().kind == WidgetKind::WebView)
        .unwrap();
    fields.retain(|&id| driver.snapshot(id).unwrap().kind == WidgetKind::TextInput);
    let loaded = |d: &IosTestDriver| {
        let url = d.web_view_url(web);
        url.is_some_and(|url| url.starts_with("http")) && d.web_view_loading(web) == Some(false)
    };
    assert!(driver.pump_until(WAIT, loaded), "did not load");
    // Before the dialog there is, or once it has the focus.
    for before in [true, false] {
        heard.set(0);
        begins.set(before);
        driver.perform(fields[0], NativeAction::Focus);
        ask_later(&mut driver, web, "prompt('Name', 'Ada')");
        let ready = |d: &IosTestDriver| d.page_dialog_ready(WINDOW);
        assert!(driver.pump_until(WAIT, ready), "never ready");
        begins.set(true);
        for field in [fields[1], fields[0], fields[1]] {
            // It may be with the other one at once.
            let _ = driver.try_perform(field, NativeAction::Focus);
            let until = Instant::now() + Duration::from_millis(300);
            driver.pump_until(WAIT, |_| Instant::now() > until);
            assert!(prompt_has_focus(&driver));
        }
        // Not by way of the app.
        driver.view(fields[0]).unwrap().becomeFirstResponder();
        let until = Instant::now() + Duration::from_millis(500);
        driver.pump_until(WAIT, |_| Instant::now() > until);
        assert!(prompt_has_focus(&driver));
        driver.answer_page_dialog(WINDOW, "OK", None).unwrap();
        let back = |d: &IosTestDriver| fields.iter().any(|&field| field_has_focus(d, field));
        assert!(driver.pump_until(WAIT, back), "no field has the focus");
        let heard = heard.get();
        assert!(heard < 100, "to and fro, begun before: {before}");
    }
}

/// A second touch on a button is not for the page behind it.
fn touches_go_nowhere_while_a_prompt_goes() {
    let mut page = Page::open(&site("127.0.0.1"));
    let web = page.driver.view(page.id).unwrap();
    let window = web.window().unwrap();
    let on_page = |at: NSPoint| {
        let none: Option<&AnyObject> = None;
        // SAFETY: UIView's method, with no event.
        let hit: Option<Retained<UIView>> =
            unsafe { msg_send![&window, hitTest: at, withEvent: none] };
        hit.is_some_and(|hit| hit.isDescendantOfView(&web))
    };
    page.ask("prompt('Name')");
    page.wait_ready();
    let buttons = page.driver.page_dialog_buttons(WINDOW).unwrap();
    let ok = buttons.iter().find(|(title, _)| title == "OK").unwrap().1;
    let origin = window.frame().origin;
    let at = NSPoint::new(
        f64::from(ok.x + ok.width / 2.0) - origin.x,
        f64::from(ok.y + ok.height / 2.0) - origin.y,
    );
    page.driver.answer_page_dialog(WINDOW, "OK", None).unwrap();
    let there = |_: &IosTestDriver| find(&window, "AluminiumPromptView").is_some();
    assert!(there(&page.driver), "gone at once");
    let mut through = false;
    page.driver.pump_until(WAIT, |d| {
        let there = there(d);
        through |= there && on_page(at);
        !there
    });
    assert!(!through, "the page gets touches");
    assert!(on_page(at), "the page gets none now");
}

/// What does not need the focus.
const TOUCHES: [PromptInput; 4] = [
    PromptInput::Return,
    PromptInput::Button("OK"),
    PromptInput::Button("Cancel"),
    PromptInput::Leave,
];

/// Whether the `prompt` with "Ada" is as it was.
#[track_caller]
fn assert_still_asks(page: &Page, when: &str) {
    let shown = page.driver.page_dialog(WINDOW);
    let field = shown.and_then(|shown| shown.field);
    assert_eq!(field, Some(("Ada".into(), true)), "{when}");
}

/// A picker, or anything else, that comes over a `prompt`: the `prompt` leaves
/// it the keyboard and takes nothing, until the user has seen it again.
fn what_covers_a_prompt_has_the_keyboard() {
    let mtm = MainThreadMarker::new().unwrap();
    let (mut page, other) = Page::open_two(&site("127.0.0.1"), &site("127.0.0.1"));
    let window = page.driver.view(page.id).unwrap().window().unwrap();
    let root = window.rootViewController().unwrap();
    let has_focus = |d: &IosTestDriver| d.page_dialog_places(WINDOW).unwrap().field.unwrap().1;
    let press = page.button("Press");
    page.driver.perform(press, NativeAction::Focus);
    // One of WebKit's, for a page beside the one that asks, and one with a
    // field of its own.
    for webkit in [true, false] {
        page.ask_in(other, "prompt('Name', 'Ada')");
        page.wait_ready();
        let field = UITextField::new(mtm);
        if webkit {
            page.js(
                "(() => { const file = document.createElement('input'); file.type = 'file'; \
                 file.webkitdirectory = true; document.body.append(file); file.click(); \
                 return 'ok'; })()",
            );
            let there = |_: &IosTestDriver| root.presentedViewController().is_some();
            assert!(page.driver.pump_until(WAIT, there), "no picker");
        } else {
            let over = UIViewController::new(mtm);
            let view = over.view().unwrap();
            view.addSubview(&field);
            root.presentViewController_animated_completion(&over, true, None);
        }
        let what = format!("covered by WebKit: {webkit}");
        // At once, and once the backend has looked.
        assert!(!page.driver.page_dialog_ready(WINDOW), "{what}");
        for input in TOUCHES {
            page.driver.send_to_prompt(WINDOW, input).unwrap();
            assert_still_asks(&page, &what);
        }
        let arrived = |_: &IosTestDriver| {
            let over = root.presentedViewController();
            over.is_some_and(|over| !over.isBeingPresented())
        };
        assert!(page.driver.pump_until(WAIT, arrived), "{what}");
        let left = page.driver.pump_until(WAIT, |d| !has_focus(d));
        assert!(left, "the prompt keeps the keyboard, {what}");
        if !webkit {
            assert!(field.becomeFirstResponder());
        }
        let until = Instant::now() + Duration::from_millis(1200);
        let taken = |d: &IosTestDriver| has_focus(d) || d.page_dialog_ready(WINDOW);
        page.driver
            .pump_until(WAIT, |d| taken(d) || Instant::now() > until);
        assert!(!taken(&page.driver), "{what}");
        assert_eq!(field.isFirstResponder(), !webkit);
        for input in TOUCHES {
            page.driver.send_to_prompt(WINDOW, input).unwrap();
            assert_still_asks(&page, &what);
        }

        root.dismissViewControllerAnimated_completion(true, None);
        let gone = |_: &IosTestDriver| root.presentedViewController().is_none();
        assert!(page.driver.pump_until(WAIT, gone), "{what}");
        let since = Instant::now();
        assert!(!page.driver.page_dialog_ready(WINDOW), "{what}");
        page.wait_ready();
        assert!(since.elapsed() >= Duration::from_millis(400), "{what}");
        assert!(has_focus(&page.driver), "{what}");
        assert_eq!(page.answer_in(other, "OK", None), "Ada");
        page.wait_uncovered();
        // The button's, which has it by way of the window.
        let focused = page.driver.snapshot(press).unwrap().focused;
        assert!(focused && window.isFirstResponder(), "{what}");
    }
}

/// No time counts while another app is in front.
fn coming_back_to_the_app_starts_the_delay_again() {
    let mut page = Page::open(&site("127.0.0.1"));
    let window = page.driver.view(page.id).unwrap().window().unwrap();
    let scene = window.windowScene().unwrap();
    // What UIKit posts; a test cannot leave its own app.
    let post = |name: &NSString| {
        // SAFETY: the object is a scene, as UIKit's own.
        unsafe {
            NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(&scene));
        }
    };
    // SAFETY: constants of UIKit's.
    let (leaves, is_back) = unsafe {
        (
            UISceneWillDeactivateNotification,
            UISceneDidActivateNotification,
        )
    };
    for ready in [false, true] {
        page.ask("prompt('Name', 'Ada')");
        if ready {
            page.wait_ready();
        }
        post(leaves);
        let until = Instant::now() + Duration::from_millis(1500);
        page.driver.pump_until(WAIT, |d| {
            d.page_dialog_ready(WINDOW) || Instant::now() > until
        });
        for back in [false, true] {
            if back {
                post(is_back);
            }
            let what = format!("ready before: {ready}, back: {back}");
            assert!(!page.driver.page_dialog_ready(WINDOW), "{what}");
            for input in TOUCHES {
                page.driver.send_to_prompt(WINDOW, input).unwrap();
                assert_still_asks(&page, &what);
            }
        }
        let since = Instant::now();
        page.wait_ready();
        assert!(since.elapsed() >= Duration::from_millis(400));
        assert_eq!(page.answer("OK", None), "Ada");
        page.wait_uncovered();
    }

    // What the user has typed already stays, also with an input method, whose
    // text no delegate hears of first.
    page.ask("prompt('Name', 'Ada')");
    page.wait_ready();
    let typed = PromptInput::Text("A long answer");
    page.driver.send_to_prompt(WINDOW, typed).unwrap();
    post(leaves);
    post(is_back);
    let field = find(&window, "AluminiumPromptField").unwrap();
    // SAFETY: UITextInput's method.
    unsafe {
        let _: () = msg_send![&field, setMarkedText: &*NSString::from_str("n"),
            selectedRange: NSRange::new(1, 0)];
    }
    page.wait_ready();
    assert_eq!(page.answer("OK", None), "A long answer");
    page.wait_uncovered();
}

/// A page in a window behind asks while the user types in the front one: the
/// keyboard stays with what they type in, until they come to the other window.
fn a_window_behind_leaves_the_keyboard() {
    const FRONT: WindowId = WindowId(2);
    let address = site("127.0.0.1");
    let url = address.clone();
    let app = App::new()
        .window(Window::new("Behind", move || {
            WebView::new(url.clone()).grow().into()
        }))
        .window(Window::new("Front", || TextInput::new().into()));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    let only = |driver: &IosTestDriver, kind| {
        let mut ids = driver.widget_ids();
        ids.retain(|&id| driver.snapshot(id).unwrap().kind == kind);
        ids[0]
    };
    let (web, field) = (
        only(&driver, WidgetKind::WebView),
        only(&driver, WidgetKind::TextInput),
    );
    assert!(driver.pump_until(WAIT, |d| {
        d.web_view_url(web)
            .is_some_and(|url| url.starts_with(&address))
            && d.web_view_loading(web) == Some(false)
    }));
    driver.perform(field, NativeAction::Focus);
    let up = |d: &IosTestDriver| d.keyboard_top(FRONT).is_some();
    assert!(driver.pump_until(WAIT, up), "no keyboard");
    let native = driver.view(field).unwrap();
    // Whether the keyboard is there, and the field's, all the time.
    let stays = |driver: &mut IosTestDriver, when: &str| {
        let end = Instant::now() + Duration::from_millis(1500);
        let lost = driver.pump_until(WAIT, |d| {
            let has = up(d) && native.isFirstResponder() && native.window().unwrap().isKeyWindow();
            !has || Instant::now() > end
        }) && Instant::now() <= end;
        assert!(!lost, "the keyboard left {when}");
    };
    for script in ["confirm('Behind')", "prompt('Behind', 'text')"] {
        let ask = format!("setTimeout(() => window.said = String({script}), 0), 'ok'");
        driver.evaluate_js(web, &ask, WAIT).unwrap();
        let asks = |d: &IosTestDriver| d.page_dialog_arrived(WINDOW);
        assert!(driver.pump_until(WAIT, asks), "{script}");
        stays(&mut driver, &format!("for {script}"));
        driver.answer_page_dialog(WINDOW, "OK", None).unwrap();
        stays(&mut driver, &format!("after {script}"));
        let said = driver.evaluate_js(web, "window.said", WAIT).unwrap();
        assert!(said == "true" || said == "text", "{said}");
    }

    // The user comes to it: then its keys are the dialog's, after a while.
    let ask = "setTimeout(() => window.said = String(prompt('Behind')), 0), 'ok'";
    driver.evaluate_js(web, ask, WAIT).unwrap();
    assert!(driver.pump_until(WAIT, |d| d.page_dialog_ready(WINDOW)));
    let has = |d: &IosTestDriver| d.page_dialog_places(WINDOW).unwrap().field.unwrap().1;
    assert!(!has(&driver));
    driver.view(web).unwrap().window().unwrap().makeKeyWindow();
    assert!(has(&driver) && !driver.page_dialog_ready(WINDOW));
    driver
        .answer_page_dialog(WINDOW, "OK", Some("Ada"))
        .unwrap();
    let said = driver.evaluate_js(web, "window.said", WAIT).unwrap();
    assert_eq!(said, "Ada");
}

/// A page asks while the user types elsewhere: what was meant for that neither
/// answers the `prompt` nor gets into its field.
fn early_input_does_not_count() {
    let mut page = Page::open(&site("127.0.0.1"));
    let inputs = [
        PromptInput::Text("typed"),
        PromptInput::Return,
        PromptInput::ReturnKey,
        PromptInput::EscapeKey,
        PromptInput::Button("OK"),
        PromptInput::Button("Cancel"),
        PromptInput::Leave,
    ];
    // Each alone: an early one must not keep the next from counting.
    for input in inputs {
        page.ask("prompt('Name', 'Ada')");
        for when in ["arriving", "arrived"] {
            let what = format!("{input:?}, {when}");
            assert!(!page.driver.page_dialog_ready(WINDOW), "{what}");
            page.driver.send_to_prompt(WINDOW, input).unwrap();
            assert_still_asks(&page, &what);
            page.wait_arrived();
        }
        page.answer("Cancel", None);
        page.wait_uncovered();
        // Without the offer to stop.
        page.become_page_of("https://page.test");
    }

    page.ask("prompt('Name', 'Ada')");
    assert_eq!(page.driver.page_dialog_field_is_plain(WINDOW), Some(true));
    page.wait_arrived();
    let arrived = Instant::now();
    // Someone who goes on typing, for longer than the delay.
    while arrived.elapsed() < Duration::from_millis(1200) {
        let next = Instant::now() + Duration::from_millis(100);
        for input in [PromptInput::Text("typed"), PromptInput::Return] {
            page.driver.send_to_prompt(WINDOW, input).unwrap();
        }
        page.driver.pump_until(WAIT, |_| Instant::now() >= next);
    }
    assert_still_asks(&page, "typed on");
    let last = Instant::now();
    page.wait_ready();
    assert!(last.elapsed() >= Duration::from_millis(350));
    for input in [PromptInput::Text("Bob"), PromptInput::Return] {
        page.driver.send_to_prompt(WINDOW, input).unwrap();
    }
    assert_eq!(page.js("window.said"), "Bob");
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

    drop(page);

    for ask in ["confirm('Gone')", "prompt('Gone', 'text')"] {
        // The app's next page does not wait for the answer.
        let mut page = Page::open(&site("127.0.0.1"));
        page.ask(ask);
        let (url, next) = (page.url, site("127.0.0.1"));
        let address = next.clone();
        page.change(move || url.set(next.clone()));
        page.wait_loaded(&address);
        page.wait_uncovered();
        page.ask("confirm('New')");
        assert_eq!(page.answer("OK", None), "true");
        drop(page);

        // The page's process or the view, while the dialog is still arriving
        // and once it is there.
        for end in [End::Process, End::View] {
            for there in [false, true] {
                let mut page = Page::open(&site("127.0.0.1"));
                page.ask(ask);
                if there {
                    page.wait_ready();
                }
                page.end(end);
                page.wait_uncovered();
            }
        }

        // The window, with its app.
        let mut page = Page::open(&site("127.0.0.1"));
        page.ask(ask);
        page.wait_arrived();
        drop(page);
    }

    // And while one of UIKit's is still arriving.
    let mut page = Page::open(&site("127.0.0.1"));
    page.ask("alert('Gone')");
    drop(page);
}

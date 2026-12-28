//! Phase 5b-5's typed overrides on GTK: window controls, "Don't ask
//! again" in libadwaita's alert, web view failures, restarts and reload,
//! the standard bar's Ctrl+Q and Ctrl+W, and a slider's steps.

use crate::harness::{self, Case};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertBehavior, Event, Key, Modifiers, WebViewFailure, WebViewFailureReason, WidgetKind,
};
use aluminium_core::view::{WebView, WebViewHandle};
use aluminium_core::{
    show_alert_with_answer, AlertAnswer, AlertButton, AlertOptions, AlertSuppression, ButtonRole,
    StandardMenuBar, WidgetId, WindowId,
};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const CASES: &[Case] = &[
    (
        "overrides_window_controls_reach_the_window_and_its_title_bar",
        window_controls_reach_the_window_and_its_title_bar,
    ),
    (
        "overrides_zoom_and_minimise_off_are_off_by_every_route",
        zoom_and_minimise_off_are_off_by_every_route,
    ),
    (
        "overrides_dont_ask_again_is_a_check_button_in_libadwaitas_alert",
        dont_ask_again_is_a_check_button_in_libadwaitas_alert,
    ),
    (
        "overrides_dont_ask_again_is_shown_wherever_the_alert_is",
        dont_ask_again_is_shown_wherever_the_alert_is,
    ),
    (
        "overrides_a_failed_load_is_reported_once_with_its_reason",
        a_failed_load_is_reported_once_with_its_reason,
    ),
    (
        "overrides_a_reload_after_a_failure_tries_the_address_again",
        a_reload_after_a_failure_tries_the_address_again,
    ),
    (
        "overrides_a_page_whose_process_ends_loads_again_as_often_as_allowed",
        a_page_whose_process_ends_loads_again_as_often_as_allowed,
    ),
    (
        "overrides_a_reload_and_a_restart_are_never_put_to_the_apps_policy",
        a_reload_and_a_restart_are_never_put_to_the_apps_policy,
    ),
    (
        "overrides_a_restart_that_never_loads_does_not_renew_the_allowance",
        a_restart_that_never_loads_does_not_renew_the_allowance,
    ),
    (
        "overrides_without_the_standard_bar_ctrl_q_and_ctrl_w_are_the_apps",
        without_the_standard_bar_ctrl_q_and_ctrl_w_are_the_apps,
    ),
    (
        "overrides_a_panel_goes_only_by_the_ways_its_dismissal_names",
        a_panel_goes_only_by_the_ways_its_dismissal_names,
    ),
    (
        "overrides_a_stepped_slider_keeps_to_its_steps",
        a_stepped_slider_keeps_to_its_steps,
    ),
];

const W: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
/// How long a page may take to load or fail.
const WEB: Duration = Duration::from_secs(20);

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn pump_until(
    driver: &mut GtkTestDriver,
    max: Duration,
    mut done: impl FnMut(&GtkTestDriver) -> bool,
) -> bool {
    let start = Instant::now();
    loop {
        if done(driver) {
            return true;
        }
        if start.elapsed() > max {
            return false;
        }
        driver.pump(Duration::from_millis(20));
    }
}

fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let found: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(found.len(), 1, "one {kind:?}: {found:?}");
    found[0]
}

/// The first descendant of `widget` of type `T`.
fn find<T: IsA<gtk4::Widget>>(widget: &gtk4::Widget) -> Option<T> {
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Ok(found) = c.clone().downcast::<T>() {
            return Some(found);
        }
        if let Some(found) = find::<T>(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

// ---- window controls ----------------------------------------------------

fn window_controls_reach_the_window_and_its_title_bar() {
    let driver = boot(
        App::new()
            .window(Window::new("All", || Text::new("all").into()).size(320.0, 200.0))
            .window(
                Window::new("Fixed", || Text::new("fixed").into())
                    .size(320.0, 200.0)
                    .resizable(false)
                    .minimizable(false)
                    .closable(false),
            ),
    );
    assert!(driver.capabilities().window_controls);
    let all = driver.window(WindowId(1)).expect("window 1");
    assert!(all.is_resizable() && all.is_deletable(), "the default");
    let fixed = driver.window(WindowId(2)).expect("window 2");
    assert!(!fixed.is_resizable(), "not resizable");
    assert!(!fixed.is_deletable(), "no close button");
    let header = driver.header_bar(WindowId(2)).expect("a header bar");
    let layout = header
        .property::<Option<String>>("decoration-layout")
        .expect("a layout of its own");
    for gone in ["minimize", "maximize", "close"] {
        assert!(!layout.contains(gone), "{gone} is left out: {layout:?}");
    }
    assert!(
        driver
            .header_bar(WindowId(1))
            .expect("a header bar")
            .property::<Option<String>>("decoration-layout")
            .is_none(),
        "the desktop's own layout by default"
    );
}

/// A resizable window with zoom and minimise off refuses a real
/// title-bar double-click and the app's own Zoom and Minimize role items'
/// shortcuts; a window with every control takes the same input (so the
/// input is real).
fn zoom_and_minimise_off_are_off_by_every_route() {
    use aluminium_core::{MenuRole, Shortcut};
    use aluminium_gtk::WmRequest;
    let mut driver = boot(
        App::new()
            .menu_bar(|| {
                MenuBar::new().menu(
                    Menu::new("Window")
                        .item(
                            MenuItem::role(MenuRole::Zoom)
                                .shortcut(Shortcut::new(Key::Character('j'), Modifiers::PRIMARY)),
                        )
                        .item(
                            MenuItem::role(MenuRole::Minimize)
                                .shortcut(Shortcut::new(Key::Character('k'), Modifiers::PRIMARY)),
                        ),
                )
            })
            .window(Window::new("All", || Text::new("all").into()).size(320.0, 200.0))
            .window(
                Window::new("Off", || Text::new("off").into())
                    .size(320.0, 200.0)
                    .zoomable(false)
                    .minimizable(false),
            ),
    );
    let double_click = |driver: &mut GtkTestDriver, window: WindowId| -> Result<(), String> {
        let header = driver.header_bar(window).ok_or("a header bar")?;
        let (w, h) = (header.width() as f32, header.height() as f32);
        // Left of the centre's title, clear of the buttons at the ends.
        driver.pointer_move_over(&header, w * 0.3, h / 2.0)?;
        for _ in 0..2 {
            driver.pointer_button(1, true)?;
            driver.pointer_button(1, false)?;
        }
        driver.pump(SETTLE);
        Ok(())
    };
    let asked =
        |driver: &mut GtkTestDriver, window: WindowId, input: &dyn Fn(&mut GtkTestDriver)| {
            driver.window(window).expect("the window").present();
            driver.pump(SETTLE);
            driver.window_manager_requests(window, |d| input(d))
        };
    let title_bar = |d: &mut GtkTestDriver, w: WindowId| {
        if let Err(e) = double_click(d, w) {
            panic!("no title-bar double-click: {e}");
        }
    };
    let all = WindowId(1);
    let off = WindowId(2);
    // The window with every control: each route asks.
    let got = match asked(&mut driver, all, &|d| title_bar(d, all)) {
        Ok(got) => got,
        Err(e) => {
            eprintln!("  (no X11 here: {e}; title-bar routes not checked)");
            return;
        }
    };
    assert_eq!(
        got,
        [WmRequest::Maximize],
        "a double-click maximises a window that may"
    );
    let got = asked(&mut driver, all, &|d| {
        d.key_press(all, Key::Character('j'), Modifiers::PRIMARY);
        d.pump(SETTLE);
    })
    .expect("X11");
    assert_eq!(got, [WmRequest::Maximize], "the Zoom role's shortcut");
    let got = asked(&mut driver, all, &|d| {
        d.key_press(all, Key::Character('k'), Modifiers::PRIMARY);
        d.pump(SETTLE);
    })
    .expect("X11");
    assert_eq!(got, [WmRequest::Minimize], "the Minimize role's shortcut");

    // The window with zoom and minimise off: none does.
    let off_window = driver.window(off).expect("window 2");
    assert!(off_window.is_resizable(), "still resizable");
    let got = asked(&mut driver, off, &|d| title_bar(d, off)).expect("X11");
    assert_eq!(got, [], "a double-click on the title bar");
    let got = asked(&mut driver, off, &|d| {
        d.key_press(off, Key::Character('j'), Modifiers::PRIMARY);
        d.key_press(off, Key::Character('k'), Modifiers::PRIMARY);
        d.pump(SETTLE);
    })
    .expect("X11");
    assert_eq!(got, [], "the Zoom and Minimize roles' shortcuts");
    assert!(!off_window.is_maximized());
}

// ---- "Don't ask again" ----------------------------------------------------

type Answers = Rc<RefCell<Vec<AlertAnswer>>>;

fn alert_app(answers: Answers, behavior: AlertBehavior, checked: bool) -> App {
    App::new().window(
        Window::new("Suppression", move || {
            let answers = answers.clone();
            Column::new()
                .child(Button::new("Ask").on_click(move || {
                    let answers = answers.clone();
                    show_alert_with_answer(
                        AlertOptions::new("Delete the note?")
                            .behavior(behavior)
                            .suppression(AlertSuppression::new("Don't ask again").checked(checked))
                            .button(AlertButton::new("Delete").role(ButtonRole::Default))
                            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                        move |answer| answers.borrow_mut().push(answer),
                    );
                }))
                .into()
        })
        .size(420.0, 460.0),
    )
}

/// Ask, and return the alert's id.
fn ask(driver: &mut GtkTestDriver) -> u64 {
    let button = only(driver, WidgetKind::Button);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    driver.alerts().first().expect("the alert is up").0
}

fn dont_ask_again_is_a_check_button_in_libadwaitas_alert() {
    let answers = Answers::default();
    let mut driver = boot(alert_app(answers.clone(), AlertBehavior::Block, false));
    let caps = driver.capabilities();
    if !GtkTestDriver::uses_libadwaita() {
        assert!(!caps.alert_suppression, "only libadwaita's alert has room");
        return;
    }
    assert!(caps.alert_suppression);
    let id = ask(&mut driver);
    let dialog = driver.alert_widget(id).expect("its widget");
    let check = find::<gtk4::CheckButton>(&dialog).expect("a check button");
    assert_eq!(check.label().as_deref(), Some("Don't ask again"));
    assert!(!check.is_active(), "unchecked as asked");
    // As the user presses it.
    check.activate();
    driver.pump(SETTLE);
    driver.respond_to_alert(id, Some(1)).expect("Cancel");
    driver.pump(SETTLE);
    let got: Vec<AlertAnswer> = answers.borrow_mut().drain(..).collect();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((got[0].button, got[0].suppressed), (Some(1), true));

    // Return over the check button chooses the default button and leaves
    // the box as it is.
    let id = ask(&mut driver);
    let dialog = driver.alert_widget(id).expect("its widget");
    let check = find::<gtk4::CheckButton>(&dialog).expect("a check button");
    check.grab_focus();
    driver.pump(SETTLE);
    if driver.press_alert_key(id, Key::Enter).is_ok() {
        assert!(
            pump_until(&mut driver, Duration::from_secs(3), |_| !answers
                .borrow()
                .is_empty()),
            "Return answered"
        );
        let got: Vec<AlertAnswer> = answers.borrow_mut().drain(..).collect();
        assert_eq!((got[0].button, got[0].suppressed), (Some(0), false));
    } else {
        eprintln!("  (no injected input here: Return over the check button not checked)");
        driver.respond_to_alert(id, Some(0)).expect("Delete");
        driver.pump(SETTLE);
    }
}

/// Where libadwaita's alert cannot be drawn inside its window (a notice,
/// a window too small for it, no window at all), "Don't ask again" is
/// still a box the user sees, and what is reported is the box's state: the
/// user unticks it, and the answer says so. Without libadwaita the core
/// sends no box, and the answer never says one was ticked.
fn dont_ask_again_is_shown_wherever_the_alert_is() {
    #[derive(Debug, Clone, Copy)]
    enum Case {
        Notice,
        SmallWindow,
        NoWindow,
    }
    for case in [Case::Notice, Case::SmallWindow, Case::NoWindow] {
        let answers = Answers::default();
        let options = || {
            AlertOptions::new("Delete the note?")
                .suppression(AlertSuppression::new("Don't ask again").checked(true))
                .button(AlertButton::new("Delete").role(ButtonRole::Default))
                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
        };
        let app = match case {
            Case::Notice => alert_app(answers.clone(), AlertBehavior::NonBlocking, true),
            Case::SmallWindow => {
                let answers = answers.clone();
                App::new().window(
                    Window::new("Small", move || {
                        let answers = answers.clone();
                        Button::new("Ask")
                            .on_click(move || {
                                let answers = answers.clone();
                                show_alert_with_answer(options(), move |answer| {
                                    answers.borrow_mut().push(answer)
                                });
                            })
                            .into()
                    })
                    .size(220.0, 160.0),
                )
            }
            Case::NoWindow => {
                let answers = answers.clone();
                App::new()
                    .window(Window::new("Main", || Text::new("main").into()).size(420.0, 460.0))
                    .on_start(move |_| {
                        show_alert_with_answer(options(), move |answer| {
                            answers.borrow_mut().push(answer)
                        });
                    })
            }
        };
        let mut driver = boot(app);
        if !matches!(case, Case::NoWindow) {
            let button = only(&driver, WidgetKind::Button);
            driver.perform(button, NativeAction::Click);
            driver.pump(SETTLE);
        }
        if !GtkTestDriver::uses_libadwaita() {
            // No box to show (the core sends none): never reported ticked,
            // though it would have opened ticked.
            assert!(!driver.capabilities().alert_suppression);
            let id = driver
                .alerts()
                .first()
                .unwrap_or_else(|| panic!("{case:?}: the alert is up"))
                .0;
            driver.respond_to_alert(id, Some(0)).expect("Delete");
            assert!(
                pump_until(&mut driver, Duration::from_secs(3), |_| !answers
                    .borrow()
                    .is_empty()),
                "{case:?}: answered"
            );
            let got = answers.borrow();
            assert_eq!(
                (got[0].button, got[0].suppressed),
                (Some(0), false),
                "{case:?}"
            );
            continue;
        }
        let id = driver
            .alerts()
            .first()
            .unwrap_or_else(|| panic!("{case:?}: the alert is up"))
            .0;
        let dialog = driver.alert_widget(id).expect("its widget");
        let check = find::<gtk4::CheckButton>(&dialog)
            .unwrap_or_else(|| panic!("{case:?}: a check button"));
        assert!(check.is_mapped(), "{case:?}: the box is on screen");
        assert!(check.is_active(), "{case:?}: ticked as asked");
        let own = driver.alert_window(id).expect("a window of its own");
        assert!(own.is_visible(), "{case:?}");
        // As the user unticks it.
        check.activate();
        driver.pump(SETTLE);
        assert!(!check.is_active());
        driver.respond_to_alert(id, Some(0)).expect("Delete");
        assert!(
            pump_until(&mut driver, Duration::from_secs(3), |_| !answers
                .borrow()
                .is_empty()),
            "{case:?}: answered"
        );
        let got = answers.borrow();
        assert_eq!(
            (got[0].button, got[0].suppressed),
            (Some(0), false),
            "{case:?}: the box's state"
        );
    }
}

// ---- web views ------------------------------------------------------------

/// Where [`pages`] are: `main` removes it when the tests have run.
pub(super) fn pages_dir() -> PathBuf {
    std::env::temp_dir().join(format!("alu-gtk-overrides-{}", std::process::id()))
}

fn pages() -> PathBuf {
    let dir = pages_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir).expect("page dir");
        for name in ["a", "b"] {
            std::fs::write(
                dir.join(format!("{name}.html")),
                format!("<!doctype html><title>Page {name}</title><p>{name}</p>"),
            )
            .expect("page");
        }
    }
    dir
}

/// An address nothing listens on: a port just let go. (Not a well-known
/// one: WebKit refuses restricted ports, such as the discard port, before
/// trying them.)
fn closed() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
    let port = listener.local_addr().expect("its address").port();
    drop(listener);
    format!("http://127.0.0.1:{port}/")
}

fn page(name: &str) -> String {
    format!("file://{}/{name}.html", pages().display())
}

struct Web {
    driver: GtkTestDriver,
    web: WidgetId,
    url: Signal<String>,
    handle: WebViewHandle,
    failures: Rc<RefCell<Vec<WebViewFailure>>>,
    /// Each `WebViewNavigated` URL, in order.
    navigated: Rc<RefCell<Vec<String>>>,
}

impl Web {
    fn open(max_restarts: Option<u32>) -> Option<Web> {
        let w = Web::open_with(&page("a"), max_restarts, |_| true)?;
        let mut w = w;
        w.wait_for(&page("a"));
        Some(w)
    }

    /// A web view showing `start`, its navigations put to `policy`; not
    /// waited for.
    fn open_with(
        start: &str,
        max_restarts: Option<u32>,
        policy: impl Fn(&aluminium_core::protocol::NavigationRequest) -> bool + Clone + 'static,
    ) -> Option<Web> {
        let url = Rc::new(RefCell::new(None::<Signal<String>>));
        let handle = WebViewHandle::new();
        let failures: Rc<RefCell<Vec<WebViewFailure>>> = Rc::default();
        let navigated: Rc<RefCell<Vec<String>>> = Rc::default();
        let (u, h, f, n) = (
            url.clone(),
            handle.clone(),
            failures.clone(),
            navigated.clone(),
        );
        let start = start.to_string();
        let app = App::new().window(
            Window::new("Web", move || {
                let sig = signal(start.clone());
                *u.borrow_mut() = Some(sig);
                let (f, n, policy) = (f.clone(), n.clone(), policy.clone());
                let mut view = WebView::new(sig)
                    .on_navigation(move |r| policy(r))
                    .on_navigated(move |u| n.borrow_mut().push(u))
                    .on_load_failed(move |failure| f.borrow_mut().push(failure))
                    .handle(&h);
                if let Some(max) = max_restarts {
                    view = view.max_restarts(max);
                }
                view.height(300.0).into()
            })
            .size(520.0, 400.0),
        );
        let driver = boot(app);
        if !driver.capabilities().web_view {
            return None;
        }
        assert!(driver.capabilities().web_view_failures);
        let web = only(&driver, WidgetKind::WebView);
        let url = url.borrow().expect("the url signal");
        Some(Web {
            driver,
            web,
            url,
            handle,
            failures,
            navigated,
        })
    }

    /// Wait for `n` `WebViewNavigated`s in all.
    fn navigations(&mut self, n: usize) -> usize {
        let navigated = self.navigated.clone();
        pump_until(&mut self.driver, WEB, |_| navigated.borrow().len() >= n);
        self.driver.pump(SETTLE);
        self.navigated.borrow().len()
    }

    /// Wait for the view to show `url`, loaded.
    fn wait_for(&mut self, url: &str) {
        let web = self.web;
        assert!(
            pump_until(&mut self.driver, WEB, |d| d.web_view_url(web).as_deref()
                == Some(url)
                && d.web_view_loading(web) == Some(false)),
            "{url} loads"
        );
    }

    fn go(&mut self, url: &str) {
        self.url.set(url.to_string());
        self.driver.flush();
    }

    /// Wait for `n` failures in all, and return them.
    fn failures(&mut self, n: usize) -> Vec<WebViewFailure> {
        let failures = self.failures.clone();
        pump_until(&mut self.driver, WEB, |_| failures.borrow().len() >= n);
        self.driver.pump(SETTLE);
        self.failures.borrow().clone()
    }
}

fn a_failed_load_is_reported_once_with_its_reason() {
    let Some(mut w) = Web::open(None) else {
        return;
    };
    let closed = closed();
    w.go(&closed);
    let got = w.failures(1);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].url, closed);
    assert!(
        matches!(
            got[0].reason,
            WebViewFailureReason::Unreachable | WebViewFailureReason::Other
        ),
        "{got:?}"
    );
    // `.invalid` never resolves (RFC 2606).
    w.go("https://aluminium.invalid/");
    let got = w.failures(2);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(
        matches!(
            got[1].reason,
            WebViewFailureReason::HostNotFound
                | WebViewFailureReason::Unreachable
                | WebViewFailureReason::Other
        ),
        "{got:?}"
    );
    // A page that loads is no failure.
    w.go(&page("b"));
    w.wait_for(&page("b"));
    w.driver.pump(SETTLE);
    assert_eq!(
        w.failures.borrow().len(),
        2,
        "no failure for a page that loads"
    );
    assert_eq!(w.driver.web_view_failures_reported(w.web), 2);
}

fn a_reload_after_a_failure_tries_the_address_again() {
    let Some(mut w) = Web::open(None) else {
        return;
    };
    let closed = closed();
    w.go(&closed);
    assert_eq!(w.failures(1).len(), 1);
    w.handle.reload();
    w.driver.flush();
    let got = w.failures(2);
    assert_eq!(got.len(), 2, "the reload failed again: {got:?}");
    assert_eq!(got[1].url, closed);
}

fn a_page_whose_process_ends_loads_again_as_often_as_allowed() {
    for allowed in [0u32, 1] {
        let Some(mut w) = Web::open(Some(allowed)) else {
            return;
        };
        let web = w.web;
        for _ in 0..allowed {
            assert!(w.driver.end_web_process(web));
            w.driver.pump(SETTLE);
            w.wait_for(&page("a"));
            assert!(
                w.failures.borrow().is_empty(),
                "allowed {allowed}: loaded again, no failure"
            );
        }
        assert!(w.driver.end_web_process(web));
        let got = w.failures(1);
        assert_eq!(got.len(), 1, "allowed {allowed}: {got:?}");
        assert_eq!(got[0].reason, WebViewFailureReason::ProcessEnded);
        assert_eq!(got[0].url, page("a"));
        // A reload starts it again, with the allowance new.
        w.handle.reload();
        w.driver.flush();
        w.wait_for(&page("a"));
    }
}

/// A reload and an automatic restart are the app's and the toolkit's own
/// loads: a policy that refuses everything is never asked about them, and
/// both load.
fn a_reload_and_a_restart_are_never_put_to_the_apps_policy() {
    let asked = Rc::new(std::cell::Cell::new(0));
    let counted = asked.clone();
    let Some(mut w) = Web::open_with(&page("a"), Some(1), move |_| {
        counted.set(counted.get() + 1);
        false
    }) else {
        return;
    };
    w.wait_for(&page("a"));
    assert_eq!(w.navigations(1), 1, "the app's URL loads");
    w.handle.reload();
    w.driver.flush();
    assert_eq!(w.navigations(2), 2, "the reload loads");
    assert!(w.driver.end_web_process(w.web));
    assert_eq!(w.navigations(3), 3, "the restart loads");
    assert_eq!(asked.get(), 0, "the policy was asked");
    assert!(w.failures.borrow().is_empty(), "{:?}", w.failures.borrow());
    assert_eq!(w.driver.web_view_navigations_refused(w.web), 0);
}

/// A local server whose first answer to `/held` is a page and which then
/// holds every request open, unanswered; how many it had.
fn holding_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/held", listener.local_addr().expect("address"));
    let count = std::sync::Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0u8; 2048];
            let n = stream.read(&mut request).unwrap_or(0);
            if !String::from_utf8_lossy(&request[..n]).starts_with("GET /held ") {
                continue; // a favicon, say: not counted, closed
            }
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                let body = "<title>held</title>held";
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            } else {
                held.push(stream); // never answered
            }
        }
    });
    (url, count)
}

/// The reviewer's case: one restart allowed, the page loaded and up past
/// the calm while, its process ends; the restart's request hangs past the
/// while and its process ends again. The allowance begins again only for
/// a page that loaded and stayed up, so the second end is the
/// `ProcessEnded` failure, not a third request.
fn a_restart_that_never_loads_does_not_renew_the_allowance() {
    use std::sync::atomic::Ordering;
    let calm = Duration::from_millis(1500);
    let (url, requests) = holding_server();
    let Some(mut w) = Web::open_with(&url, Some(1), |_| true) else {
        return;
    };
    w.driver.set_web_view_calm(Some(calm));
    w.wait_for(&url);
    // Up and loaded for the while: the first end is a first again.
    pump_until(&mut w.driver, calm + Duration::from_millis(300), |_| false);
    assert!(w.driver.end_web_process(w.web));
    let asked = requests.clone();
    assert!(
        pump_until(&mut w.driver, WEB, |_| asked.load(Ordering::SeqCst) >= 2),
        "the restart's request"
    );
    // The restart hangs past the while; its process ends again.
    pump_until(&mut w.driver, calm + Duration::from_millis(300), |_| false);
    assert!(w.driver.end_web_process(w.web));
    let got = w.failures(1);
    w.driver.set_web_view_calm(None);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].reason, WebViewFailureReason::ProcessEnded);
    pump_until(&mut w.driver, Duration::from_millis(800), |_| false);
    assert_eq!(requests.load(Ordering::SeqCst), 2, "no third request");
}

// ---- the standard bar -----------------------------------------------------

fn without_the_standard_bar_ctrl_q_and_ctrl_w_are_the_apps() {
    let mut driver = boot(
        App::new()
            .standard_menu_bar(StandardMenuBar::None)
            .window(Window::new("One", || Text::new("one").into()).size(240.0, 160.0))
            .window(Window::new("Two", || Text::new("two").into()).size(240.0, 160.0)),
    );
    assert!(driver.capabilities().standard_menu_bar);
    driver.clear_events();
    driver.key_press(WindowId(2), Key::Character('w'), Modifiers::CONTROL);
    driver.key_press(W, Key::Character('q'), Modifiers::CONTROL);
    driver.pump(SETTLE);
    assert!(!driver.is_quit(), "Ctrl+Q is not the standard Quit");
    assert!(
        driver.window(WindowId(2)).is_some(),
        "Ctrl+W closed nothing"
    );
    let events = driver.events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::WindowCloseRequested { .. } | Event::QuitRequested)),
        "{events:?}"
    );
}

// ---- dismissal --------------------------------------------------------------

/// A window with a Cancel button of its own and, once opened, a popover or
/// a dialog with a field; the driver and what was called.
fn panel_app(dialog: bool, dismissal: Dismissal) -> (GtkTestDriver, Rc<RefCell<Vec<String>>>) {
    use aluminium_core::components::shell::{AlertAction, Dialog};
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let shared = log.clone();
    let app = App::new().window(
        Window::new("Panels", move || {
            let (panel, beneath) = (shared.clone(), shared.clone());
            Column::new()
                .child(Button::new("Open").on_click(move || {
                    let log = panel.clone();
                    if dialog {
                        Dialog::new("Edit", TextInput::new)
                            .action(AlertAction::default("Save"))
                            .action(AlertAction::cancel())
                            .dismissal(dismissal)
                            .on_action(move |i| log.borrow_mut().push(format!("{i:?}")))
                            .show();
                    } else {
                        Popover::new(|| TextInput::new().into())
                            .dismissal(dismissal)
                            .on_dismiss(move || log.borrow_mut().push("dismissed".into()))
                            .show();
                    }
                }))
                .child(
                    Button::new("Beneath")
                        .role(ButtonRole::Cancel)
                        .on_click(move || beneath.borrow_mut().push("beneath".into())),
                )
                .into()
        })
        .size(500.0, 400.0),
    );
    let mut driver = boot(app);
    let open = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == WidgetKind::Button)
        .map(|(id, _)| id)
        .find(|&id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some("Open"))
        .expect("the Open button");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(panel_field(&driver).is_some(), "the panel did not open");
    (driver, log)
}

fn panel_field(driver: &GtkTestDriver) -> Option<WidgetId> {
    driver
        .widgets()
        .into_iter()
        .find(|(_, k)| *k == WidgetKind::TextInput)
        .map(|(id, _)| id)
}

/// The brief's matrix, with real input: a click outside (on the window's
/// empty corner) and Escape from the panel's field each close a popover
/// and a dialog exactly when its `Dismissal` says so, and never reach what
/// is beneath (the window's own Cancel button).
fn a_panel_goes_only_by_the_ways_its_dismissal_names() {
    for dialog in [false, true] {
        for (dismissal, outside, escape) in [
            (Dismissal::default(), true, true),
            (Dismissal::EscapeOnly, false, true),
            (Dismissal::Explicit, false, false),
        ] {
            let answer = if dialog { "Some(1)" } else { "dismissed" };
            for (how, goes) in [("outside", outside), ("Escape", escape)] {
                let name = format!("dialog: {dialog}, {dismissal:?}: {how}");
                let (mut driver, log) = panel_app(dialog, dismissal);
                if how == "outside" {
                    let window: gtk4::Widget = driver.window(W).expect("the window").upcast();
                    let (w, h) = (window.width() as f32, window.height() as f32);
                    if let Err(e) = driver.pointer_move_over(&window, w - 30.0, h - 20.0) {
                        eprintln!("  (no injected input here: {e}; dismissal not checked)");
                        return;
                    }
                    driver.pointer_button(1, true).expect("press");
                    driver.pointer_button(1, false).expect("release");
                    driver.pump(SETTLE);
                } else {
                    let field = panel_field(&driver).expect("the field");
                    driver.perform(field, NativeAction::Focus);
                    driver.pump(SETTLE);
                    driver.key_press(W, Key::Escape, Modifiers::NONE);
                    driver.pump(SETTLE);
                }
                assert_eq!(panel_field(&driver).is_none(), goes, "{name}");
                let want: &[&str] = if goes { &[answer] } else { &[] };
                assert_eq!(*log.borrow(), want, "{name}");
            }
        }
    }
}

// ---- slider steps ---------------------------------------------------------

fn a_stepped_slider_keeps_to_its_steps() {
    let reported: Rc<RefCell<Vec<f64>>> = Rc::default();
    let log = reported.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Steps", move || {
                let level = signal(0.0);
                let log = log.clone();
                Column::new()
                    .child(
                        Slider::new(0.0, 100.0)
                            .step(30.0)
                            .value(move || level.get())
                            .on_change(move |v| {
                                log.borrow_mut().push(v);
                                level.set(v);
                            }),
                    )
                    .child(Button::new("Between").on_click(move || level.set(45.0)))
                    .into()
            })
            .size(320.0, 160.0),
        ),
    );
    assert!(driver.capabilities().slider_step);
    let slider = only(&driver, WidgetKind::Slider);
    let value = |d: &GtkTestDriver| d.snapshot(slider).and_then(|s| s.value);
    let act = |d: &mut GtkTestDriver, action: NativeAction| {
        d.perform(slider, action);
        d.pump(SETTLE);
    };
    // A drag goes to the nearest step.
    act(&mut driver, NativeAction::SetValue(40.0));
    assert_eq!(value(&driver), Some(30.0));
    // A key goes one step, up to the end and no further.
    for expected in [60.0, 90.0, 100.0, 100.0] {
        act(&mut driver, NativeAction::Step(true));
        assert_eq!(value(&driver), Some(expected));
    }
    act(&mut driver, NativeAction::Step(false));
    assert_eq!(value(&driver), Some(90.0));
    assert_eq!(*reported.borrow(), [30.0, 60.0, 90.0, 100.0, 90.0]);
    reported.borrow_mut().clear();
    // The app's value is shown as it is; the next key goes to a step.
    let button = only(&driver, WidgetKind::Button);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(value(&driver), Some(45.0));
    act(&mut driver, NativeAction::Step(true));
    assert_eq!(value(&driver), Some(60.0));
    // Assistive technology's value goes to the nearest step too.
    if harness::accessibility_bus_available() {
        driver.a11y_set_value(slider, 20.0).expect("AT-SPI");
        driver.pump(SETTLE);
        assert_eq!(value(&driver), Some(30.0), "20 is nearest 30");
        driver.a11y_set_value(slider, 0.0).expect("AT-SPI");
        driver.pump(SETTLE);
        assert_eq!(value(&driver), Some(0.0));
        // A write near the value is no increment: 2 is nearest 0.
        driver.a11y_set_value(slider, 2.0).expect("AT-SPI");
        driver.pump(SETTLE);
        assert_eq!(value(&driver), Some(0.0), "2 is nearest 0");
    }
}

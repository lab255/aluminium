//! Overrides of behaviours that have a default: how a popover and a dialog
//! are dismissed, the steps of a slider, the standard menu bar, and what
//! becomes of a web page that cannot be loaded or whose process ends.
//!
//! Input is real: key and mouse events through AppKit's event queue,
//! accessibility actions on the control, and, for a page's process, a
//! signal to the one WebKit started for the test's web view.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WebViewFailure, WebViewFailureReason};
use aluminium_core::{Key, MenuRole, Modifiers, StandardMenuBar, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::{msg_send, MainThreadMarker, Message};
use objc2_app_kit::{NSAccessibility, NSApplication, NSMenu, NSSlider, NSTextView, NSView};
use objc2_foundation::NSRange;

use super::common::{driver, find_text, make_key, only, wait_for, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "typed_overrides::a_panel_goes_only_by_the_ways_its_dismissal_names",
        a_panel_goes_only_by_the_ways_its_dismissal_names,
    ),
    (
        "typed_overrides::the_pointer_puts_a_slider_on_its_steps",
        the_pointer_puts_a_slider_on_its_steps,
    ),
    (
        "typed_overrides::an_arrow_key_and_an_assistive_app_move_a_slider_one_step",
        an_arrow_key_and_an_assistive_app_move_a_slider_one_step,
    ),
    (
        "typed_overrides::a_slider_without_a_step_moves_freely",
        a_slider_without_a_step_moves_freely,
    ),
    (
        "typed_overrides::without_the_standard_bar_its_shortcuts_are_gone_but_editing_works",
        without_the_standard_bar_its_shortcuts_are_gone_but_editing_works,
    ),
    (
        "typed_overrides::without_the_standard_bar_a_page_keeps_its_editing_shortcuts",
        without_the_standard_bar_a_page_keeps_its_editing_shortcuts,
    ),
    (
        "typed_overrides::without_the_standard_bar_the_apps_own_gets_nothing_added",
        without_the_standard_bar_the_apps_own_gets_nothing_added,
    ),
    (
        "typed_overrides::a_page_that_cannot_be_loaded_is_reported_with_its_reason",
        a_page_that_cannot_be_loaded_is_reported_with_its_reason,
    ),
    (
        "typed_overrides::a_load_that_was_stopped_is_no_failure",
        a_load_that_was_stopped_is_no_failure,
    ),
    (
        "typed_overrides::a_page_whose_process_ends_is_loaded_again_as_often_as_allowed",
        a_page_whose_process_ends_is_loaded_again_as_often_as_allowed,
    ),
    (
        "typed_overrides::a_reload_of_an_address_that_is_no_url_fails_again",
        a_reload_of_an_address_that_is_no_url_fails_again,
    ),
    (
        "typed_overrides::a_reload_and_a_restart_are_never_put_to_the_apps_policy",
        a_reload_and_a_restart_are_never_put_to_the_apps_policy,
    ),
    (
        "typed_overrides::a_restart_that_never_loads_does_not_renew_the_allowance",
        a_restart_that_never_loads_does_not_renew_the_allowance,
    ),
];

const W: WindowId = WindowId(1);
const WAIT: Duration = Duration::from_secs(15);

// ---- dismissal --------------------------------------------------------------

fn click_at(driver: &mut MacosTestDriver, x: f32, y: f32) {
    driver
        .pointer_down(W, x, y, PointerButton::Primary)
        .expect("press");
    driver
        .pointer_up(W, x, y, PointerButton::Primary)
        .expect("release");
    driver.run_for(SETTLE);
}

/// A window with a Cancel button of its own and, once opened, a popover or
/// a dialog with a field; returns the driver and what was called.
fn panel_app(dialog: bool, dismissal: Dismissal) -> (MacosTestDriver, Rc<RefCell<Vec<String>>>) {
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
    let mut driver = driver(app);
    make_key(&mut driver, W);
    let open = find_text(&driver, "Open");
    driver.perform(open, NativeAction::Click);
    driver.run_for(SETTLE);
    assert!(field(&driver).is_some(), "the panel did not open");
    (driver, log)
}

fn field(driver: &MacosTestDriver) -> Option<WidgetId> {
    driver
        .widget_ids()
        .into_iter()
        .find(|&id| driver.snapshot(id).map(|s| s.kind) == Some(WidgetKind::TextInput))
}

/// A click outside and Escape, the latter from a field, each close a
/// popover and a dialog exactly when the app says so, and never reach what
/// is beneath.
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
                    click_at(&mut driver, 450.0, 370.0);
                } else {
                    let field = field(&driver).expect("the field");
                    driver.perform(field, NativeAction::Focus);
                    driver.run_for(SETTLE);
                    driver
                        .key_press(W, Key::Escape, Modifiers::NONE)
                        .expect("Escape");
                    driver.run_for(QUIET);
                }
                assert_eq!(field(&driver).is_none(), goes, "{name}");
                let want: &[&str] = if goes { &[answer] } else { &[] };
                assert_eq!(*log.borrow(), want, "{name}");
            }
        }
    }
}

// ---- sliders ----------------------------------------------------------------

fn slider_app(step: Option<f64>) -> (MacosTestDriver, WidgetId, Rc<RefCell<Vec<f64>>>) {
    let seen: Rc<RefCell<Vec<f64>>> = Rc::default();
    let log = seen.clone();
    let app = App::new().window(
        Window::new("Slider", move || {
            let log = log.clone();
            let mut slider = Slider::new(0.0, 100.0)
                .width(240.0)
                .on_change(move |v| log.borrow_mut().push(v));
            if let Some(step) = step {
                slider = slider.step(step);
            }
            Column::new().padding(20.0).child(slider).into()
        })
        .size(300.0, 120.0),
    );
    let mut driver = driver(app);
    make_key(&mut driver, W);
    let id = only(&driver, WidgetKind::Slider);
    (driver, id, seen)
}

fn native_slider(driver: &MacosTestDriver, id: WidgetId) -> Retained<NSSlider> {
    let view = driver.view(id).expect("a view");
    view.downcast::<NSSlider>().expect("an NSSlider")
}

/// Press at a fraction of the slider's width, drag to another and release.
fn drag(driver: &mut MacosTestDriver, id: WidgetId, stops: &[f32]) {
    let frame = driver.snapshot(id).expect("snapshot").frame;
    let y = frame.y + frame.height / 2.0;
    let at = |part: f32| frame.x + frame.width * part;
    // The slider tracks in a loop of its own: the events wait in the queue.
    driver
        .pointer_down(W, at(stops[0]), y, PointerButton::Primary)
        .expect("press");
    for &stop in &stops[1..] {
        driver.pointer_move(W, at(stop), y).expect("drag");
    }
    driver
        .pointer_up(W, at(stops[stops.len() - 1]), y, PointerButton::Primary)
        .expect("release");
    driver.run_for(SETTLE);
}

/// Wherever the pointer lets go, the thumb is on a step, each step is told
/// once, and the slider looks as it did: no tick marks.
fn the_pointer_puts_a_slider_on_its_steps() {
    let (mut driver, id, seen) = slider_app(Some(25.0));
    drag(&mut driver, id, &[0.3, 0.33, 0.55, 0.57, 0.8]);
    let slider = native_slider(&driver, id);
    assert_eq!(slider.doubleValue(), 75.0);
    let seen = seen.borrow();
    assert_eq!(seen.last(), Some(&75.0), "{seen:?}");
    assert!(seen.iter().all(|v| v % 25.0 == 0.0), "{seen:?}");
    assert!(seen.windows(2).all(|w| w[0] != w[1]), "{seen:?}");
    assert_eq!(slider.numberOfTickMarks(), 0);
}

fn an_arrow_key_and_an_assistive_app_move_a_slider_one_step() {
    let (mut driver, id, seen) = slider_app(Some(30.0));
    let slider = native_slider(&driver, id);
    // The arrow keys of a focused slider, whatever the system's "Keyboard
    // navigation" setting is.
    slider
        .window()
        .expect("window")
        .makeFirstResponder(Some(&slider));
    for (key, value) in [
        (Key::ArrowRight, 30.0),
        (Key::ArrowUp, 60.0),
        (Key::ArrowLeft, 30.0),
        (Key::ArrowDown, 0.0),
        (Key::ArrowLeft, 0.0),
    ] {
        driver.key_press(W, key, Modifiers::NONE).expect("a key");
        driver.run_for(QUIET);
        assert_eq!(slider.doubleValue(), value, "{key:?}");
    }
    assert_eq!(*seen.borrow(), [30.0, 60.0, 30.0, 0.0]);
    seen.borrow_mut().clear();
    for (up, value) in [(true, 30.0), (true, 60.0), (true, 90.0), (true, 100.0)] {
        if up {
            slider.accessibilityPerformIncrement();
        }
        driver.run_for(QUIET);
        // The last step is shorter: the range's end can be reached.
        assert_eq!(slider.doubleValue(), value);
    }
    slider.accessibilityPerformDecrement();
    driver.run_for(QUIET);
    assert_eq!(slider.doubleValue(), 90.0);
    assert_eq!(*seen.borrow(), [30.0, 60.0, 90.0, 100.0, 90.0]);
}

fn a_slider_without_a_step_moves_freely() {
    let (mut driver, id, seen) = slider_app(None);
    drag(&mut driver, id, &[0.3, 0.33, 0.37]);
    let value = native_slider(&driver, id).doubleValue();
    assert!(value > 30.0 && value < 45.0, "{value}");
    assert_eq!(seen.borrow().last(), Some(&value));
}

// ---- the standard menu bar --------------------------------------------------

fn bar() -> Retained<NSMenu> {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .mainMenu()
        .expect("a main menu")
}

/// The titles of `menu`'s visible items, `-` for a separator.
fn visible(menu: &NSMenu) -> Vec<String> {
    menu.itemArray()
        .iter()
        .filter(|item| !item.isHidden())
        .map(|item| match item.isSeparatorItem() {
            true => "-".to_string(),
            false => item.title().to_string(),
        })
        .collect()
}

fn app_menu() -> Retained<NSMenu> {
    let item = bar().itemAtIndex(0).expect("the app menu");
    item.submenu().expect("a submenu")
}

/// With the standard bar left out, Command-W and Command-Q do nothing, and
/// a text field's Command-A, -X and -V still do. With it they close.
fn without_the_standard_bar_its_shortcuts_are_gone_but_editing_works() {
    let app = |bar| {
        App::new().standard_menu_bar(bar).window(
            Window::new("Bare", || {
                Column::new().padding(16.0).child(TextInput::new()).into()
            })
            .size(300.0, 120.0),
        )
    };
    let mut with = driver(app(StandardMenuBar::Auto));
    make_key(&mut with, W);
    with.key_press(W, Key::Character('w'), Modifiers::PRIMARY)
        .expect("Command-W");
    wait_for(&mut with, "Command-W closed the window", |d| {
        d.window(W).is_none()
    });
    drop(with);

    let mut driver = driver(app(StandardMenuBar::None));
    assert_eq!(visible(&bar()).len(), 1, "{:?}", visible(&bar()));
    assert_eq!(visible(&app_menu()), Vec::<String>::new());
    let window = make_key(&mut driver, W);
    for key in ['w', 'q', 'm', 'h'] {
        driver
            .key_press(W, Key::Character(key), Modifiers::PRIMARY)
            .expect("a key");
        driver.run_for(QUIET);
        assert!(driver.window(W).is_some() && !driver.is_quit(), "{key}");
        assert!(window.isVisible() && !window.isMiniaturized(), "{key}");
    }
    let field = only(&driver, WidgetKind::TextInput);
    driver.perform(field, NativeAction::Focus);
    driver.perform(field, NativeAction::SetText("Ada".into()));
    driver.pump(SETTLE);
    let editor = window
        .firstResponder()
        .and_then(|r| r.downcast::<NSTextView>().ok())
        .expect("the field editor");
    editor.setSelectedRange(NSRange::new(0, 0));
    driver
        .key_press(W, Key::Character('a'), Modifiers::PRIMARY)
        .expect("Command-A");
    driver.run_for(QUIET);
    assert_eq!(editor.selectedRange().length, 3, "Command-A");
}

/// A web page (like a save panel's name field) has its editing shortcuts
/// from the Edit menu alone: they are kept without one being shown.
fn without_the_standard_bar_a_page_keeps_its_editing_shortcuts() {
    let (file, url) = temp_page("editing");
    std::fs::write(&file, "<input id='f' value='Ada'>").expect("a page");
    let mut p = web_in(
        App::new().standard_menu_bar(StandardMenuBar::None),
        &url,
        None,
    );
    p.wait_navigated(1);
    let window = make_key(&mut p.driver, W);
    let view = p.driver.view(p.id).expect("a view");
    window.makeFirstResponder(web_view_in(&view).as_deref().map(|v| &**v));
    let id = p.id;
    let js = "(function () { var f = document.getElementById('f'); f.focus(); \
              f.setSelectionRange(0, 0); return 1; })()";
    p.driver.evaluate_js(id, js, WAIT).expect("the field");
    p.driver
        .key_press(W, Key::Character('a'), Modifiers::PRIMARY)
        .expect("Command-A");
    let mut end = String::new();
    for _ in 0..40 {
        p.driver.run_for(Duration::from_millis(50));
        let js = "String(document.getElementById('f').selectionEnd)";
        end = p.driver.evaluate_js(id, js, WAIT).expect("the selection");
        if end == "3" {
            break;
        }
    }
    assert_eq!(end, "3", "Command-A selected nothing in the page");
}

/// The app's bar gets no Services, Hide or Quit of AppKit's, only what the
/// app gave it; and without its own Edit menu, the editing shortcuts.
fn without_the_standard_bar_the_apps_own_gets_nothing_added() {
    let chosen = Rc::new(Cell::new(0));
    let count = chosen.clone();
    let app = App::new()
        .standard_menu_bar(StandardMenuBar::None)
        .menu_bar(move || {
            let count = count.clone();
            MenuBar::new().menu(
                Menu::new("File")
                    .item(
                        MenuItem::new("New", move || count.set(count.get() + 1))
                            .shortcut(Shortcut::primary('n')),
                    )
                    .item(MenuItem::role(MenuRole::Settings).on_select(|| {})),
            )
        })
        .window(Window::new("Own", || TextInput::new().into()).size(300.0, 120.0));
    let mut driver = driver(app);
    assert_eq!(visible(&app_menu()), ["Settings…"]);
    assert_eq!(visible(&bar())[1..], ["File"]);
    let window = make_key(&mut driver, W);
    for key in ['q', 'w', 'n'] {
        driver
            .key_press(W, Key::Character(key), Modifiers::PRIMARY)
            .expect("a key");
        driver.run_for(QUIET);
        assert!(driver.window(W).is_some() && !driver.is_quit(), "{key}");
    }
    assert!(window.isVisible());
    assert_eq!(chosen.get(), 1);
}

// ---- web views --------------------------------------------------------------

struct Web {
    driver: MacosTestDriver,
    id: WidgetId,
    url: Signal<String>,
    handle: WebViewHandle,
    failures: Rc<RefCell<Vec<WebViewFailure>>>,
    navigated: Rc<RefCell<Vec<String>>>,
}

/// A web view at `url`, asked about nothing; `max_restarts` as given.
fn web(url: &str, max_restarts: Option<u32>) -> Web {
    web_in(App::new(), url, max_restarts)
}

/// [`web`], in a window of `app`.
fn web_in(app: App, url: &str, max_restarts: Option<u32>) -> Web {
    web_with(app, url, max_restarts, |r| !r.url.ends_with("refused.html"))
}

/// [`web_in`], with `policy` deciding the page's navigations.
fn web_with(
    app: App,
    url: &str,
    max_restarts: Option<u32>,
    policy: impl Fn(&aluminium_core::protocol::NavigationRequest) -> bool + Clone + 'static,
) -> Web {
    let url = signal(url.to_string());
    let handle = WebViewHandle::new();
    let failures: Rc<RefCell<Vec<WebViewFailure>>> = Rc::default();
    let navigated: Rc<RefCell<Vec<String>>> = Rc::default();
    let (h, f, n) = (handle.clone(), failures.clone(), navigated.clone());
    let app = app.window(
        Window::new("Web", move || {
            let (f, n, policy) = (f.clone(), n.clone(), policy.clone());
            let mut web = WebView::new(move || url.get())
                .handle(&h)
                .on_navigation(move |r| policy(r))
                .on_navigated(move |u| n.borrow_mut().push(u))
                .on_load_failed(move |failure| f.borrow_mut().push(failure));
            if let Some(max) = max_restarts {
                web = web.max_restarts(max);
            }
            web.into()
        })
        .size(400.0, 300.0),
    );
    let driver = driver(app);
    let id = only(&driver, WidgetKind::WebView);
    Web {
        driver,
        id,
        url,
        handle,
        failures,
        navigated,
    }
}

impl Web {
    fn go(&mut self, url: &str) {
        self.url.set(url.to_string());
        let batch = self.driver.core().flush();
        self.driver.apply(batch);
    }

    /// Wait for the `n`th navigation.
    fn wait_navigated(&mut self, n: usize) {
        let navigated = self.navigated.clone();
        let done = self
            .driver
            .pump_until(WAIT, |_| navigated.borrow().len() >= n);
        assert!(done, "{:?}, {:?}", self.navigated, self.failures);
        self.driver.run_for(SETTLE);
        assert_eq!(self.navigated.borrow().len(), n, "{:?}", self.navigated);
    }

    fn wait_failures(&mut self, n: usize) -> WebViewFailure {
        let failures = self.failures.clone();
        let done = self
            .driver
            .pump_until(WAIT, |_| failures.borrow().len() >= n);
        assert!(done, "{:?}", self.failures);
        self.driver.run_for(SETTLE);
        assert_eq!(self.failures.borrow().len(), n, "{:?}", self.failures);
        self.failures.borrow()[n - 1].clone()
    }

    /// Reload the page, as the app's `WebViewHandle::reload` does.
    fn reload(&mut self) {
        assert!(self.handle.reload());
        let batch = self.driver.core().flush();
        self.driver.apply(batch);
    }

    /// End the process WebKit runs this view's page in, as a crash does.
    fn end_process(&mut self) {
        let view = self.driver.view(self.id).expect("a view");
        end_web_process(&view);
    }
}

pub(super) fn end_web_process(view: &NSView) {
    let page = web_view_in(view).expect("a WKWebView");
    // SAFETY: WebKit's own test hook, a getter returning a `pid_t`.
    let pid: i32 = unsafe { msg_send![&*page, _webProcessIdentifier] };
    assert!(pid > 0, "no content process");
    let killed = std::process::Command::new("/bin/kill")
        .args(["-KILL", &pid.to_string()])
        .status()
        .expect("kill");
    assert!(killed.success());
}

fn web_view_in(view: &NSView) -> Option<Retained<NSView>> {
    let class = objc2::runtime::AnyClass::get(c"WKWebView")?;
    // SAFETY: `isKindOfClass:` on a live object.
    let found: bool = unsafe { msg_send![view, isKindOfClass: class] };
    if found {
        return view.retain().into();
    }
    view.subviews().iter().find_map(|v| web_view_in(&v))
}

/// A file that goes with this, also when the test fails.
struct TempPage(std::path::PathBuf);

impl AsRef<std::path::Path> for TempPage {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempPage {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn temp_page(name: &str) -> (TempPage, String) {
    let file = std::env::temp_dir().join(format!("alu-{}-{name}.html", std::process::id()));
    std::fs::write(&file, format!("<title>{name}</title>{name}")).expect("a page");
    let url = format!("file://{}", file.display());
    (TempPage(file), url)
}

fn a_page_that_cannot_be_loaded_is_reported_with_its_reason() {
    use WebViewFailureReason as R;
    // A port nothing listens on: bound, and let go of.
    let port = {
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        server.local_addr().expect("address").port()
    };
    let closed = format!("http://127.0.0.1:{port}/");
    let mut p = web(&closed, None);
    let failure = p.wait_failures(1);
    assert_eq!((failure.reason, &failure.url), (R::Unreachable, &closed));
    assert!(!failure.detail.is_empty());

    p.go("https://nowhere.invalid/page");
    let failure = p.wait_failures(2);
    // Without a network, that is what WebKit says first.
    assert!(
        matches!(failure.reason, R::HostNotFound | R::Unreachable),
        "{failure:?}"
    );
    assert_eq!(failure.url, "https://nowhere.invalid/page");

    p.go("file:///nowhere/at-all.html");
    let failure = p.wait_failures(3);
    assert_eq!(
        (failure.reason, failure.url.as_str()),
        (R::Other, "file:///nowhere/at-all.html")
    );

    // A reload tries the page that failed again.
    let (file, url) = temp_page("late");
    std::fs::remove_file(&file).expect("remove");
    p.go(&url);
    assert_eq!(p.wait_failures(4).url, url);
    std::fs::write(&file, "<title>late</title>").expect("a page");
    assert!(p.handle.reload());
    let batch = p.driver.core().flush();
    p.driver.apply(batch);
    p.wait_navigated(1);
    assert_eq!(p.failures.borrow().len(), 4);
}

/// A navigation the app refuses, and a load a newer one replaces, stop
/// without having failed.
fn a_load_that_was_stopped_is_no_failure() {
    let (_a, first) = temp_page("first");
    let (_b, second) = temp_page("second");
    let mut p = web(&first, None);
    p.wait_navigated(1);
    let id = p.id;
    let _ = p
        .driver
        .evaluate_js(id, "location.href = 'refused.html'; 1", WAIT);
    p.driver.run_for(Duration::from_millis(500));
    p.go("http://10.255.255.1/never-answers");
    p.go(&second);
    p.wait_navigated(2);
    p.driver.run_for(Duration::from_millis(500));
    assert!(p.failures.borrow().is_empty(), "{:?}", p.failures);
}

/// Three times by default, otherwise as often as the app says; then the
/// failure, and nothing more until the app reloads, which starts the count
/// again.
fn a_page_whose_process_ends_is_loaded_again_as_often_as_allowed() {
    let (_file, url) = temp_page("restarts");
    for (asked, allowed) in [(None, 3), (Some(1), 1), (Some(0), 0)] {
        let mut p = web(&url, asked);
        p.wait_navigated(1);
        for n in 0..allowed {
            p.end_process();
            p.wait_navigated(n + 2);
            assert!(p.failures.borrow().is_empty(), "{asked:?}");
        }
        p.end_process();
        let failure = p.wait_failures(1);
        assert_eq!(failure.reason, WebViewFailureReason::ProcessEnded);
        assert!(failure.url.ends_with("restarts.html"), "{failure:?}");
        assert_eq!(p.navigated.borrow().len(), allowed + 1, "{asked:?}");
        assert!(p.handle.reload());
        let batch = p.driver.core().flush();
        p.driver.apply(batch);
        p.wait_navigated(allowed + 2);
        let shown = p.driver.evaluate_js(p.id, "document.title", WAIT);
        assert_eq!(shown.as_deref(), Ok("restarts"));
    }
}

/// The app's address is no URL at all: its failure is reported, and a
/// reload, which tries it again, fails again (it used to panic, the state
/// being borrowed twice).
fn a_reload_of_an_address_that_is_no_url_fails_again() {
    let mut p = web("http://[", None);
    let failure = p.wait_failures(1);
    assert_eq!(failure.reason, WebViewFailureReason::Other, "{failure:?}");
    p.reload();
    let failure = p.wait_failures(2);
    assert_eq!(
        (failure.reason, failure.url.as_str()),
        (WebViewFailureReason::Other, "http://[")
    );
}

/// A policy that refuses every navigation of the page's: the app's reload
/// and the toolkit's restart after the page's process ends are neither
/// asked about nor refused.
fn a_reload_and_a_restart_are_never_put_to_the_apps_policy() {
    let (_file, url) = temp_page("policed");
    let asked = Rc::new(Cell::new(0));
    let counted = asked.clone();
    let mut p = web_with(App::new(), &url, Some(1), move |_| {
        counted.set(counted.get() + 1);
        false
    });
    p.wait_navigated(1);
    p.reload();
    p.wait_navigated(2);
    p.end_process();
    p.wait_navigated(3);
    assert_eq!(asked.get(), 0, "the policy was asked");
    assert!(p.failures.borrow().is_empty(), "{:?}", p.failures);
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

/// The allowance of restarts begins again only once a page has loaded and
/// stayed up a while (a minute; a moment here). A restart that never
/// loads, its process ending again after that while, is still in the same
/// row: with one restart allowed the second end is the failure, not a
/// third request.
fn a_restart_that_never_loads_does_not_renew_the_allowance() {
    use std::sync::atomic::Ordering;
    let calm = Duration::from_millis(1500);
    let (url, requests) = holding_server();
    let mut p = web(&url, Some(1));
    p.driver.set_web_view_calm(Some(calm));
    p.wait_navigated(1);
    // Up and loaded for the while: the first end is a first again.
    p.driver.run_for(calm + Duration::from_millis(300));
    p.end_process();
    let asked = requests.clone();
    assert!(
        p.driver
            .pump_until(WAIT, |_| asked.load(Ordering::SeqCst) >= 2),
        "the restart's request"
    );
    // The restart hangs past the while; its process ends again.
    p.driver.run_for(calm + Duration::from_millis(300));
    p.end_process();
    let failure = p.wait_failures(1);
    assert_eq!(
        failure.reason,
        WebViewFailureReason::ProcessEnded,
        "{failure:?}"
    );
    p.driver.run_for(Duration::from_millis(500));
    assert_eq!(requests.load(Ordering::SeqCst), 2, "no third request");
    p.driver.set_web_view_calm(None);
}

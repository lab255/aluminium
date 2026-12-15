//! Wave 5 B3: alerts that block nothing (`AlertBehavior::NonBlocking`) and
//! whether a new window asks for the focus (`WindowActivation`), through
//! real X input. What the blocking behaviours block is in `review_c`.

use crate::harness::Case;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{AlertBehavior, WindowActivation};
use aluminium_core::{AlertOptions, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::time::Duration;

pub const CASES: &[Case] = &[
    (
        "a_non_blocking_alert_leaves_every_window_usable",
        a_non_blocking_alert_leaves_every_window_usable,
    ),
    (
        "a_non_blocking_alert_with_no_window_follows_the_active_one",
        a_non_blocking_alert_with_no_window_follows_the_active_one,
    ),
    (
        "an_app_wide_alert_blocks_a_non_blocking_one",
        an_app_wide_alert_blocks_a_non_blocking_one,
    ),
    (
        "a_non_blocking_alert_waits_for_earlier_ones_and_blocks",
        a_non_blocking_alert_waits_for_earlier_ones_and_blocks,
    ),
    (
        "a_non_blocking_alert_goes_with_its_window",
        a_non_blocking_alert_goes_with_its_window,
    ),
    (
        "window_activation_tells_the_window_manager",
        window_activation_tells_the_window_manager,
    ),
    (
        "window_activation_always_takes_the_focus_after_an_older_click",
        window_activation_always_takes_the_focus_after_an_older_click,
    ),
];

const SETTLE: Duration = Duration::from_millis(400);
const ONE: WindowId = WindowId(1);
const TWO: WindowId = WindowId(2);

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The alert the next "Ask" shows.
    static NEXT: RefCell<Option<AlertOptions>> = const { RefCell::new(None) };
}

fn log(entry: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(entry.into()));
}

/// What was logged since the last call.
fn logged() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn show(options: AlertOptions) {
    let title = options.title.clone();
    show_alert(options, move |choice| log(format!("{title}: {choice:?}")));
}

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

/// Windows "One" and "Two", each with a button that logs its
/// press and one that asks. Large enough for libadwaita's in-window alert.
fn two_windows() -> GtkTestDriver {
    logged();
    let window = |name: &'static str| {
        Window::new(name, move || {
            Column::new()
                .child(Button::new(format!("Press {name}")).on_click(move || log(name)))
                .child(Button::new(format!("Ask {name}")).on_click(|| {
                    show(NEXT.with(|n| n.borrow_mut().take()).expect("an alert"));
                }))
                .into()
        })
        .size(400.0, 440.0)
    };
    boot(App::new().window(window("One")).window(window("Two")))
}

/// Put `target` at the screen's origin, where the driver's clicks expect a
/// window, and every other window clear of it, as no window manager does.
fn clear(driver: &mut GtkTestDriver, target: &gtk4::Window) {
    for window in gtk4::Window::list_toplevels() {
        let window = window.downcast::<gtk4::Window>().expect("a window");
        if window.is_visible() {
            let (x, y) = if &window == target {
                (0, 0)
            } else {
                (700, 560)
            };
            driver.place_native_window(&window, x, y).expect("placed");
        }
    }
}

fn find_text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(text))
        .unwrap_or_else(|| panic!("no widget with text {text:?}"))
}

fn ask(driver: &mut GtkTestDriver, name: &str, title: &str, behavior: AlertBehavior) {
    NEXT.with(|n| *n.borrow_mut() = Some(AlertOptions::new(title).behavior(behavior)));
    let button = find_text(driver, &format!("Ask {name}"));
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
}

/// The alert on screen titled `title`.
fn alert(driver: &GtkTestDriver, title: &str) -> Option<u64> {
    driver
        .alerts()
        .into_iter()
        .map(|(id, ..)| id)
        .find(|id| driver.alert_title(*id).as_deref() == Some(title))
}

fn notice(driver: &GtkTestDriver, title: &str) -> (u64, gtk4::Window) {
    let id = alert(driver, title).unwrap_or_else(|| panic!("{title} is up"));
    (id, driver.alert_window(id).expect("a window of its own"))
}

/// A real click on "Press `name`".
fn click(driver: &mut GtkTestDriver, name: &str) {
    let button = find_text(driver, &format!("Press {name}"));
    let window = driver.native_widget(button).and_then(|w| w.root());
    let window = window.and_then(|r| r.downcast::<gtk4::Window>().ok());
    clear(driver, &window.expect("its window"));
    driver.pointer_move(button, 8.0, 8.0).expect("the pointer");
    for pressed in [true, false] {
        driver.pointer_button(1, pressed).expect("the button");
    }
    driver.pump(SETTLE);
}

/// Click the only button of the alert titled `title`.
fn answer(driver: &mut GtkTestDriver, title: &str) {
    let id = alert(driver, title).unwrap_or_else(|| panic!("{title} is up"));
    let widget = driver.alert_widget(id).expect("its widget");
    let window = widget.root().and_downcast::<gtk4::Window>();
    clear(driver, &window.expect("its window"));
    driver.respond_to_alert(id, Some(0)).expect("the button");
    driver.pump(SETTLE);
}

fn a_non_blocking_alert_leaves_every_window_usable() {
    let mut driver = two_windows();
    ask(&mut driver, "One", "Notice", AlertBehavior::NonBlocking);
    let (_, dialog) = notice(&driver, "Notice");
    assert!(dialog.is_visible() && !dialog.is_modal());
    let one = driver.window(ONE).expect("One");
    assert_eq!(dialog.transient_for().as_ref(), Some(one.upcast_ref()));
    click(&mut driver, "One");
    click(&mut driver, "Two");
    assert_eq!(logged(), ["One", "Two"]);
    assert!(dialog.is_visible(), "still up");
    answer(&mut driver, "Notice");
    assert_eq!(logged(), ["Notice: Some(0)"]);
    assert!(driver.alerts().is_empty());
}

/// With no window, it is transient for the active window, so it stays above
/// whichever the user goes to; and outlives any of them.
fn a_non_blocking_alert_with_no_window_follows_the_active_one() {
    let mut driver = two_windows();
    driver.activate_window(ONE);
    driver.pump(SETTLE);
    let ui = driver.core().handle();
    ui.run_on_ui(|| show(AlertOptions::new("Notice").behavior(AlertBehavior::NonBlocking)))
        .unwrap();
    driver.pump(SETTLE);
    let (_, dialog) = notice(&driver, "Notice");
    assert!(!dialog.is_modal());
    for id in [TWO, ONE] {
        driver.activate_window(id);
        driver.pump(SETTLE);
        let window = driver.window(id).expect("the window");
        assert!(window.is_active());
        assert_eq!(dialog.transient_for().as_ref(), Some(window.upcast_ref()));
    }
    click(&mut driver, "One");
    click(&mut driver, "Two");
    assert_eq!(logged(), ["One", "Two"]);
    let over = dialog.transient_for();
    let closing = [ONE, TWO]
        .into_iter()
        .find(|id| driver.window(*id).map(|w| w.upcast()) == over)
        .expect("over one of them");
    driver.window(closing).expect("the window").close();
    driver.pump(SETTLE);
    assert!(driver.window(closing).is_none());
    assert!(dialog.is_visible(), "it went with a window not its own");
    let left = [ONE, TWO].into_iter().find_map(|id| driver.window(id));
    let left = left.expect("the other window").upcast::<gtk4::Window>();
    assert_eq!(dialog.transient_for(), Some(left), "over the one left");
    answer(&mut driver, "Notice");
    assert_eq!(logged(), ["Notice: Some(0)"]);
}

fn an_app_wide_alert_blocks_a_non_blocking_one() {
    let mut driver = two_windows();
    ask(&mut driver, "One", "Notice", AlertBehavior::NonBlocking);
    let (_, dialog) = notice(&driver, "Notice");
    ask(&mut driver, "Two", "App", AlertBehavior::BlockApp);
    assert!(alert(&driver, "App").is_some(), "it did not wait");
    answer(&mut driver, "Notice");
    assert!(dialog.is_visible(), "the blocked notice took a click");
    assert_eq!(logged(), [""; 0]);
    answer(&mut driver, "App");
    answer(&mut driver, "Notice");
    assert_eq!(logged(), ["App: Some(0)", "Notice: Some(0)"]);
}

fn a_non_blocking_alert_waits_for_earlier_ones_and_blocks() {
    let mut driver = two_windows();
    let quiet = AlertBehavior::NonBlocking;
    ask(&mut driver, "One", "First", quiet);
    notice(&driver, "First");
    ask(&mut driver, "One", "Second", quiet);
    assert!(alert(&driver, "Second").is_none(), "one at a time");
    ask(&mut driver, "One", "Sheet", AlertBehavior::Block);
    assert!(alert(&driver, "Sheet").is_some(), "a block does not wait");
    answer(&mut driver, "First");
    assert!(alert(&driver, "Second").is_none(), "waits for the sheet");
    answer(&mut driver, "Sheet");
    notice(&driver, "Second");
    // Under what blocks the whole app, another window's waits too.
    ask(&mut driver, "One", "App", AlertBehavior::BlockApp);
    driver
        .core()
        .handle()
        .run_on_ui(|| show(AlertOptions::new("Third").behavior(AlertBehavior::NonBlocking)))
        .unwrap();
    driver.pump(SETTLE);
    assert!(alert(&driver, "Third").is_none(), "waits for the app's");
    answer(&mut driver, "App");
    assert!(alert(&driver, "Third").is_some());
    answer(&mut driver, "Second");
    notice(&driver, "Third");
    answer(&mut driver, "Third");
    assert_eq!(
        logged(),
        [
            "First: Some(0)",
            "Sheet: Some(0)",
            "App: Some(0)",
            "Second: Some(0)",
            "Third: Some(0)"
        ]
    );
}

fn a_non_blocking_alert_goes_with_its_window() {
    let mut driver = two_windows();
    ask(&mut driver, "One", "Notice", AlertBehavior::NonBlocking);
    let (_, dialog) = notice(&driver, "Notice");
    driver.window(ONE).expect("One").close();
    driver.pump(SETTLE);
    assert!(driver.window(ONE).is_none());
    assert!(!dialog.is_visible());
    assert!(driver.alerts().is_empty());
    assert_eq!(logged(), [""; 0]);
    click(&mut driver, "Two");
    assert_eq!(logged(), ["Two"]);
}

/// `Always` takes the focus from another window. `Never`, opened while the
/// app is not the active one, leaves the time 0, which tells the window
/// manager not to focus it; when the app is, it opens like any window.
fn window_activation_tells_the_window_manager() {
    let window = |title: &str, activation| {
        Window::new(title, || Text::new("hi").into())
            .size(300.0, 200.0)
            .activation(activation)
    };
    // The app's first window: no other is active.
    let mut driver = boot(App::new().window(window("Quiet", WindowActivation::Never)));
    assert!(driver.window(ONE).expect("Quiet").is_visible());
    assert_eq!(driver.window_user_time(ONE), Some(0));

    driver.activate_window(ONE);
    driver.pump(SETTLE);
    for (id, activation) in [
        (2, WindowActivation::Never),
        (3, WindowActivation::Auto),
        (4, WindowActivation::Always),
    ] {
        driver
            .core()
            .handle()
            .run_on_ui(move || {
                open_window(window("Later", activation));
            })
            .unwrap();
        driver.pump(SETTLE);
        assert_ne!(
            driver.window_user_time(WindowId(id)),
            Some(0),
            "{activation:?} in the active app"
        );
    }
    assert!(driver.window(WindowId(4)).expect("the last").is_active());
}

/// The user's last click is older than their last change of window, so a
/// window dated with it, as GTK does, would not get the focus.
fn window_activation_always_takes_the_focus_after_an_older_click() {
    let mut driver = two_windows();
    click(&mut driver, "One");
    driver.activate_window(TWO);
    driver.pump(SETTLE);
    assert!(driver.window(TWO).expect("Two").is_active());
    driver
        .core()
        .handle()
        .run_on_ui(|| {
            let later = Window::new("Later", || Text::new("hi").into());
            open_window(later.activation(WindowActivation::Always));
        })
        .unwrap();
    driver.pump(SETTLE);
    assert!(driver.window(WindowId(3)).expect("Later").is_active());
}

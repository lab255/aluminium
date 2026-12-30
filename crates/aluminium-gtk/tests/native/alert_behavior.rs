//! Wave 5 B3: alerts that block nothing (`AlertBehavior::NonBlocking`) and
//! whether a new window asks for the focus (`WindowActivation`), through
//! real X input. What the blocking behaviours block is in `review_c`.

use crate::harness::{self, Case};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{ActivationPolicy, AlertBehavior, WidgetKind, WindowActivation};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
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
        "a_prohibited_app_never_asks_for_the_foreground",
        a_prohibited_app_never_asks_for_the_foreground,
    ),
    (
        "a_blocked_window_refuses_assistive_input",
        a_blocked_window_refuses_assistive_input,
    ),
    (
        "a_dialog_refuses_assistive_input_behind_it",
        a_dialog_refuses_assistive_input_behind_it,
    ),
    (
        "an_app_wide_alert_refuses_assistive_answers_to_others",
        an_app_wide_alert_refuses_assistive_answers_to_others,
    ),
    ("app_wide_alerts_take_turns", app_wide_alerts_take_turns),
    (
        "an_alert_opens_above_an_open_popover",
        an_alert_opens_above_an_open_popover,
    ),
];

const SETTLE: Duration = Duration::from_millis(400);
const ONE: WindowId = WindowId(1);
const TWO: WindowId = WindowId(2);

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The alert the next "Ask" shows.
    static NEXT: RefCell<Option<AlertOptions>> = const { RefCell::new(None) };
    /// The dialog "Cover" shows.
    static COVER: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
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
        let asked = u32::from(activation == WindowActivation::Always);
        assert_eq!(driver.activations(), asked, "{activation:?}");
    }
    assert!(driver.window(WindowId(4)).expect("the last").is_active());
}

/// Nothing overrides `Prohibited`: no window asks for the foreground, not
/// by `Always` and not by `focus()`.
fn a_prohibited_app_never_asks_for_the_foreground() {
    fn window(title: &str) -> Window {
        Window::new(title, || Text::new("hi").into())
            .size(300.0, 200.0)
            .activation(WindowActivation::Always)
    }
    let app = App::new().activation_policy(ActivationPolicy::Prohibited);
    let mut driver = boot(app.window(window("First")));
    assert_eq!(driver.window_user_time(ONE), Some(0));
    let ui = driver.core().handle();
    ui.run_on_ui(|| open_window(window("Later")).focus())
        .unwrap();
    driver.pump(SETTLE);
    assert!(driver.window(TWO).expect("Later").is_visible());
    assert_eq!(driver.activations(), 0);
}

/// One control of each kind, each logging what the user does to it, with
/// the button that asks; and window "Two", which asks too.
fn form() -> GtkTestDriver {
    logged();
    let ask = |name: &str| {
        Button::new(format!("Ask {name}")).on_click(|| {
            show(NEXT.with(|n| n.borrow_mut().take()).expect("an alert"));
        })
    };
    let one = Window::new("One", move || {
        Column::new()
            .child(Button::new("Press").on_click(|| log("press")))
            .child(ask("One"))
            .child(Button::new("Cover").on_click(|| {
                let notice = || Text::new("Notice").into();
                let notice = show_modal_overlay(OverlayPlacement::Center, notice);
                COVER.with(|c| c.replace(Some(notice)));
            }))
            .child(Checkbox::new("Check").on_toggle(|on| log(format!("check {on}"))))
            .child(Switch::new().on_toggle(|on| log(format!("switch {on}"))))
            .child(Slider::new(0.0, 10.0).on_change(|v| log(format!("slider {v}"))))
            .child(NumberInput::new(0.0, 10.0).on_change(|v| log(format!("number {v}"))))
            .child(
                TextInput::new()
                    .text(|| "field".into())
                    .on_input(|t| log(format!("field {t}"))),
            )
            .child(
                TextArea::new()
                    .text(|| "area".into())
                    .on_input(|t| log(format!("area {t}"))),
            )
            .child(Select::new(["Pear", "Plum"]).on_select(|i| log(format!("select {i}"))))
            .child(RadioGroup::new(["Small", "Large"]).on_select(|i| log(format!("radio {i}"))))
            .child(
                Surface::new()
                    .a11y_label("Card")
                    .on_click(|| log("card"))
                    .child(Text::new("card")),
            )
            .into()
    })
    .size(460.0, 720.0)
    .toolbar(|| {
        Toolbar::new()
            .item(
                ToolbarItem::button("Pin")
                    .checked(|| false)
                    .on_action(|| log("pin")),
            )
            .item(
                ToolbarItem::search("Find")
                    .placement(ToolbarPlacement::Search)
                    .on_change(|t| log(format!("find {t}"))),
            )
    });
    let two = Window::new("Two", move || ask("Two").into()).size(400.0, 440.0);
    let menu = || Menu::new("Do").item(MenuItem::new("Act", || log("menu")));
    let app = App::new().menu_bar(move || MenuBar::new().menu(menu()));
    boot(app.window(one).window(two))
}

/// The only widget of `kind`.
fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let mut found = driver.widgets().into_iter().filter(|(_, k)| *k == kind);
    found.next().expect("one of them").0
}

/// What the form logs of [`assistive_input`], sorted.
const ALL_OF_IT: [&str; 15] = [
    // GTK deletes the old text, then inserts the new.
    "area ",
    "area dictated",
    "card",
    "check true",
    "field ",
    "field spoken",
    "find x",
    "menu",
    "number 3",
    "pin",
    "press",
    "radio 1",
    "select 1",
    "slider 7",
    "switch true",
];

/// Everything assistive technology can do to window One.
fn assistive_input(driver: &mut GtkTestDriver) {
    use WidgetKind as K;
    let act = |driver: &mut GtkTestDriver, id| {
        // An insensitive window's controls offer none: refused already.
        let _ = driver.a11y_do_action(id, 0);
    };
    let press = find_text(driver, "Press");
    act(driver, press);
    for kind in [K::Switch, K::Surface] {
        let id = only(driver, kind);
        act(driver, id);
    }
    for (kind, value) in [(K::Slider, 7.0), (K::NumberInput, 3.0)] {
        let id = only(driver, kind);
        driver.a11y_set_value(id, value).expect("AT-SPI");
    }
    for (kind, text) in [(K::TextInput, "spoken"), (K::TextArea, "dictated")] {
        let id = only(driver, kind);
        driver.a11y_set_text(id, text).expect("AT-SPI");
    }
    driver.a11y_press_named("Pin").expect("a toolbar button");
    // GTK offers no action on these yet: what one would do.
    let check = driver.native_widget(only(driver, K::Checkbox));
    let check = check.and_downcast::<gtk4::CheckButton>();
    check.expect("a check button").activate();
    let rows = driver.native_widget(only(driver, K::RadioGroup));
    let large = rows.and_then(|rows| rows.last_child());
    large.expect("its second row").activate();
    drop_down(driver).set_selected(1);
    in_window::<gtk4::SearchEntry>(driver).insert_text("x", &mut 0);
    let window = driver.window(ONE).expect("One");
    let act = (1..50).any(|id| {
        let action = format!("alu.item-{id}");
        gtk4::prelude::WidgetExt::activate_action(&window, &action, None).is_ok()
    });
    assert!(act, "the menu item");
    wait_out(driver);
}

/// Run the loop for longer than the quarter of a second GTK takes to report
/// a button it was told to press. `pump` returns once the loop is idle.
fn wait_out(driver: &mut GtkTestDriver) {
    let end = std::time::Instant::now() + Duration::from_millis(500);
    while std::time::Instant::now() < end {
        driver.pump(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The only control of type `T` in window One, its toolbar included.
fn in_window<T: IsA<gtk4::Widget>>(driver: &GtkTestDriver) -> T {
    let window = driver.window(ONE).expect("One");
    let mut widgets: Vec<gtk4::Widget> = vec![window.upcast()];
    while let Some(widget) = widgets.pop() {
        let mut child = widget.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            widgets.push(next);
        }
        if let Ok(found) = widget.downcast::<T>() {
            // A drop-down's button is a toggle too.
            if found.ancestor(gtk4::DropDown::static_type()).is_none() {
                return found;
            }
        }
    }
    panic!("no {}", T::static_type());
}

fn drop_down(driver: &GtkTestDriver) -> gtk4::DropDown {
    let native = driver.native_widget(only(driver, WidgetKind::Select));
    native.and_downcast().expect("a drop-down")
}

/// What window One's controls hold.
fn values(driver: &GtkTestDriver) -> Vec<String> {
    use WidgetKind as K;
    let kinds = [
        K::Checkbox,
        K::Switch,
        K::Slider,
        K::NumberInput,
        K::TextInput,
        K::TextArea,
        K::Select,
        K::RadioGroup,
    ];
    let pin = in_window::<gtk4::ToggleButton>(driver).is_active();
    let find = in_window::<gtk4::SearchEntry>(driver).text();
    kinds
        .iter()
        .map(|kind| {
            let s = driver.snapshot(only(driver, *kind)).expect("a snapshot");
            let text = s.text.filter(|_| *kind != K::Checkbox);
            format!("{:?} {:?} {:?} {text:?}", s.checked, s.value, s.selected)
        })
        .chain([format!("pin {pin} find {find}")])
        .collect()
}

/// The same behind an in-window dialog, for what is under its scrim and the
/// search field. The toolbar's button and the menu work, as they do for a
/// click.
fn a_dialog_refuses_assistive_input_behind_it() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut driver = form();
    // The toolbar's toggle comes last: it shows its own press.
    let held = |driver: &GtkTestDriver| {
        let mut values = values(driver);
        values.pop();
        values
    };
    let before = held(&driver);
    let cover = find_text(&driver, "Cover");
    driver.perform(cover, NativeAction::Click);
    driver.pump(SETTLE);
    assistive_input(&mut driver);
    let find = in_window::<gtk4::SearchEntry>(&driver).text();
    assert_eq!(find, "");
    assert_eq!(held(&driver), before);
    drop_down(&driver).activate();
    driver.pump(SETTLE);
    let list = drop_down(&driver).last_child().expect("its list");
    assert!(!list.is_visible(), "the list");
    // The button reports its press a while after it.
    let mut log = logged();
    log.sort();
    assert_eq!(log, ["menu", "pin"]);

    COVER.with(|c| c.take()).expect("the notice").close();
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(held(&driver), before);
    assistive_input(&mut driver);
    let mut now = logged();
    now.sort();
    assert_eq!(now, ALL_OF_IT);
}

/// AT-SPI acts on the widget itself, past the grab and libadwaita's
/// overlay: the backend refuses it in a window an alert blocks, whatever
/// blocks it. The control keeps its value, the app hears nothing, and the
/// window is not drawn disabled.
fn a_blocked_window_refuses_assistive_input() {
    if !harness::accessibility_bus_available() {
        return;
    }
    type Show = fn(&mut GtkTestDriver);
    let blocks: [(&str, Show); 3] = [
        ("the window's", |driver| {
            ask(driver, "One", "Alert", AlertBehavior::Block)
        }),
        ("another window's, app-wide", |driver| {
            ask(driver, "Two", "Alert", AlertBehavior::BlockApp)
        }),
        ("none's", |driver| {
            let ui = driver.core().handle();
            ui.run_on_ui(|| show(AlertOptions::new("Alert"))).unwrap();
            driver.pump(SETTLE);
        }),
    ];
    for (whose, show) in blocks {
        println!("    {whose}");
        let mut driver = form();
        let before = values(&driver);
        show(&mut driver);
        assert!(alert(&driver, "Alert").is_some(), "{whose}");
        let one = driver.window(ONE).expect("One");
        let looks_disabled = !one.is_sensitive();
        assistive_input(&mut driver);
        assert_eq!(values(&driver), before, "{whose}");
        // No list or menu stays open over the alert, nor does the window
        // close.
        drop_down(&driver).activate();
        let menu = in_window::<gtk4::PopoverMenu>(&driver);
        menu.popup();
        one.close();
        driver.pump(SETTLE);
        let list = drop_down(&driver).last_child().expect("its list");
        assert!(!list.is_visible(), "{whose}: the list");
        assert!(!menu.is_visible(), "{whose}: the menu");
        assert_eq!(logged(), [""; 0], "{whose}");
        // Only an alert inside another window makes this one insensitive.
        let inside_two = driver
            .alert_window(alert(&driver, "Alert").unwrap())
            .is_none()
            && whose.starts_with("another");
        assert_eq!(looks_disabled, inside_two, "{whose}");

        answer(&mut driver, "Alert");
        assert_eq!(logged(), ["Alert: Some(0)"], "{whose}");
        assert_eq!(values(&driver), before, "{whose}");
        assistive_input(&mut driver);
        let mut now = logged();
        now.sort();
        assert_eq!(now, ALL_OF_IT, "{whose}, answered");
    }
}

/// An alert that is up under one that blocks the whole app takes no
/// assistive press either, a notice and a window's own alert alike.
fn an_app_wide_alert_refuses_assistive_answers_to_others() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let named = |title: &str, button: &str, behavior| {
        let options = AlertOptions::new(title).behavior(behavior);
        options.button(AlertButton::new(button))
    };
    let mut driver = two_windows();
    for (from, title, button, behavior) in [
        ("One", "Notice", "Noted", AlertBehavior::NonBlocking),
        ("Two", "Sheet", "Agreed", AlertBehavior::Block),
    ] {
        NEXT.with(|n| *n.borrow_mut() = Some(named(title, button, behavior)));
        let from = find_text(&driver, &format!("Ask {from}"));
        driver.perform(from, NativeAction::Click);
        driver.pump(SETTLE);
    }
    let app = named("App", "Done", AlertBehavior::Block);
    let ui = driver.core().handle();
    ui.run_on_ui(move || show(app)).unwrap();
    driver.pump(SETTLE);
    for button in ["Noted", "Agreed"] {
        // Without libadwaita the sheet's dialog is insensitive, and offers no
        // action.
        let _ = driver.a11y_press_named(button);
    }
    wait_out(&mut driver);
    assert_eq!(logged(), [""; 0]);
    assert_eq!(driver.alerts().len(), 3);
    for (button, says) in [
        ("Done", "App: Some(0)"),
        ("Noted", "Notice: Some(0)"),
        ("Agreed", "Sheet: Some(0)"),
    ] {
        driver.a11y_press_named(button).expect("the button");
        wait_out(&mut driver);
        assert_eq!(logged(), [says]);
    }
}

/// Alerts that block the whole app show one at a time, from a window or
/// from none, and the one up takes its answer, also after a window opened
/// under it.
fn app_wide_alerts_take_turns() {
    thread_local! {
        static ASK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let app_wide = |title: &str| AlertOptions::new(title).behavior(AlertBehavior::BlockApp);
    for windowed_first in [true, false] {
        logged();
        // Asks from window One's own timer: its button is blocked.
        let one = Window::new("One", move || {
            let timer = interval(20, move || {
                if ASK.take() {
                    show(app_wide("Windowed"));
                }
            });
            std::mem::forget(timer);
            Text::new("one").into()
        });
        let mut driver = boot(App::new().window(one.size(400.0, 440.0)));
        let request = |driver: &mut GtkTestDriver, windowed: bool| {
            match windowed {
                true => ASK.set(true),
                false => {
                    let ui = driver.core().handle();
                    ui.run_on_ui(|| show(AlertOptions::new("None"))).unwrap();
                }
            }
            driver.pump(SETTLE);
        };
        request(&mut driver, windowed_first);
        request(&mut driver, !windowed_first);
        let (first, second) = match windowed_first {
            true => ("Windowed", "None"),
            false => ("None", "Windowed"),
        };
        for (title, waiting) in [(first, Some(second)), (second, None)] {
            assert_eq!(driver.alerts().len(), 1, "one at a time");
            let ui = driver.core().handle();
            ui.run_on_ui(|| {
                open_window(Window::new("Later", || Text::new("hi").into()).size(200.0, 160.0));
            })
            .unwrap();
            driver.pump(SETTLE);
            let id = alert(&driver, title).unwrap_or_else(|| panic!("{title} is up"));
            if let Some(waiting) = waiting {
                assert!(alert(&driver, waiting).is_none(), "{waiting} waits");
            }
            let widget = driver.alert_widget(id).expect("its widget");
            assert!(widget.is_sensitive(), "{title} takes input");
            answer(&mut driver, title);
            assert_eq!(logged(), [format!("{title}: Some(0)")]);
        }
        assert!(driver.alerts().is_empty());
    }
}

/// An alert asked for from an open popover is above it and takes a real
/// click where the two overlap; the popover stays, and goes once, with the
/// click outside it. (A `GtkPopover` cannot do this: it is a popup surface,
/// stacked above everything in its window, and libadwaita's alert is in
/// the window.)
fn an_alert_opens_above_an_open_popover() {
    logged();
    let mut driver = boot(
        App::new().window(
            Window::new("Popover", || {
                let open = || {
                    let content = || {
                        let ask = || show(AlertOptions::new("Above?"));
                        Surface::new()
                            .width(400.0)
                            .height(320.0)
                            .child(Button::new("Ask").on_click(ask))
                            .into()
                    };
                    Popover::new(content).on_dismiss(|| log("dismissed")).show();
                };
                Column::new()
                    .child(Button::new("Open").on_click(open))
                    .into()
            })
            .size(600.0, 480.0),
        ),
    );
    let open = find_text(&driver, "Open");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    let ask = find_text(&driver, "Ask");
    driver.perform(ask, NativeAction::Click);
    driver.pump(SETTLE);
    let id = alert(&driver, "Above?").expect("the alert");
    driver.respond_to_alert(id, Some(0)).expect("a click");
    driver.pump(SETTLE);
    assert_eq!(logged(), ["Above?: Some(0)"], "the alert took the click");
    assert!(driver.frame(ask).is_some(), "the popover is still open");
    let window = driver.window(WindowId(1)).expect("the window");
    clear(&mut driver, window.upcast_ref());
    driver.pointer_move(open, 4.0, 4.0).expect("the pointer");
    for pressed in [true, false] {
        driver.pointer_button(1, pressed).expect("the button");
    }
    driver.pump(SETTLE);
    assert_eq!(logged(), ["dismissed"], "once, by the click outside");
}
